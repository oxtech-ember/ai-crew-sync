//! Optional single-resource OAuth provider. Clients register their exact redirect URIs.
use crate::{
    auth::{self, AuthCtx, AuthError},
    ratelimit::RateLimiter,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Form, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
use uuid::Uuid;

const META: &str = "/.well-known/oauth-protected-resource/mcp";
const SCOPE: &str = "mcp";

fn issuer() -> Option<&'static str> {
    static ISSUER: OnceLock<Option<String>> = OnceLock::new();
    ISSUER
        .get_or_init(|| {
            std::env::var("BUS_OAUTH_ISSUER").ok().map(|s| {
                let u = url::Url::parse(&s).expect("Invalid BUS_OAUTH_ISSUER");
                assert!(
                    u.scheme() == "https" && u.origin().ascii_serialization() == s,
                    "BUS_OAUTH_ISSUER must be an HTTPS origin without a trailing slash"
                );
                s
            })
        })
        .as_deref()
}
pub fn challenge() -> header::HeaderValue {
    match issuer() {
        Some(i) => format!("Bearer resource_metadata=\"{i}{META}\", scope=\"mcp\"")
            .parse()
            .unwrap(),
        None => header::HeaderValue::from_static("Bearer"),
    }
}
fn hash(s: &str) -> Vec<u8> {
    Sha256::digest(s.as_bytes()).to_vec()
}
fn secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}
// Registration is open. The user approves the destination, so show the
// actual URL and never trust a display name supplied by a client. The DB
// checks the original string exactly at authorization and code exchange.
fn callback(uri: &str) -> Option<url::Url> {
    if uri.contains(|c: char| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let authority = uri.split_once("://")?.1.split(['/', '?', '#']).next()?;
    let dest = url::Url::parse(uri).ok()?;
    if authority.is_empty()
        || authority.contains('@')
        || dest.fragment().is_some()
        || dest
            .query_pairs()
            .any(|(key, _)| matches!(key.as_ref(), "code" | "state" | "iss" | "error"))
    {
        return None;
    }
    let host = dest.host()?;
    let loopback = match host {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        _ => false,
    };
    match dest.scheme() {
        "https" => Some(dest),
        "http" if loopback => Some(dest),
        _ => None,
    }
}

fn consent_page(dest: &url::Url, nonce: &str) -> String {
    // Insert untrusted text last so it cannot expand a template placeholder.
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    include_str!("consent.html")
        .replace("{{nonce}}", nonce)
        .replace("{{origin}}", &escape(&dest.origin().ascii_serialization()))
        .replace("{{destination}}", &escape(dest.as_str()))
}

fn err(code: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error":code}))).into_response()
}
fn failure(_: sqlx::Error) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({"error":"temporarily_unavailable"})),
    )
        .into_response()
}
type Reply = Result<Response, Response>;
#[derive(Clone)]
struct Provider {
    db: PgPool,
    base: &'static str,
    resource: String,
    pending: Arc<Mutex<HashMap<String, (Instant, Authorize)>>>,
    limit: RateLimiter,
}
pub fn routes(db: PgPool) -> Router<PgPool> {
    let Some(base) = issuer() else {
        return Router::new();
    };
    let state = Provider {
        db,
        base,
        resource: format!("{base}/mcp"),
        pending: Default::default(),
        limit: RateLimiter::new(180).unwrap(),
    };
    Router::new()
        .route(META, get(resource))
        .route("/.well-known/oauth-protected-resource", get(resource))
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/oauth/register", post(register))
        .route("/oauth/authorize", get(allow).post(consent))
        .route("/oauth/token", post(exchange))
        .route("/oauth/revoke", post(revoke))
        .layer(DefaultBodyLimit::max(16384))
        .layer(axum::middleware::map_response(|mut response: Response| async move {
            // The outer span records only method and path. Never log OAuth
            // query strings, request bodies, response headers or credentials.
            tracing::info!(status = response.status().as_u16(), "OAuth response");
            let h = response.headers_mut();
            h.insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));
            h.entry(header::REFERRER_POLICY).or_insert(header::HeaderValue::from_static("no-referrer"));
            h.insert(header::CONTENT_SECURITY_POLICY,header::HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'; base-uri 'none'; style-src 'unsafe-inline'"));
            h.insert(header::X_CONTENT_TYPE_OPTIONS,header::HeaderValue::from_static("nosniff"));
            response
        }))
        .with_state(state)
}
async fn resource(State(s): State<Provider>) -> Response {
    Json(json!({"resource":s.resource,"authorization_servers":[s.base],"scopes_supported":[SCOPE],"bearer_methods_supported":["header"]})).into_response()
}
async fn metadata(State(s): State<Provider>) -> Response {
    let i = s.base;
    Json(
        json!({"issuer":i,"authorization_endpoint":format!("{i}/oauth/authorize"),
 "token_endpoint":format!("{i}/oauth/token"),"registration_endpoint":format!("{i}/oauth/register"),
 "revocation_endpoint":format!("{i}/oauth/revoke"),
 "authorization_response_iss_parameter_supported":true,
 "token_endpoint_auth_methods_supported":["none","client_secret_post","client_secret_basic"],
 "code_challenge_methods_supported":["S256"],"response_types_supported":["code"],
 "grant_types_supported":["authorization_code","refresh_token"],"scopes_supported":[SCOPE]}),
    )
    .into_response()
}
#[derive(Deserialize)]
struct Registration {
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
}
async fn register(State(s): State<Provider>, Json(r): Json<Registration>) -> Reply {
    if s.limit.check("registration").is_err() {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    if !(1..=4).contains(&r.redirect_uris.len())
        || !r.redirect_uris.iter().all(|v| callback(v).is_some())
    {
        return Err(err("invalid_redirect_uri"));
    }
    let method = r.token_endpoint_auth_method.as_deref().unwrap_or("none");
    if !matches!(
        method,
        "none" | "client_secret_basic" | "client_secret_post"
    ) {
        return Err(err("invalid_client_metadata"));
    }
    let id = Uuid::new_v4();
    let key = if method == "none" {
        String::new()
    } else {
        secret()
    };
    let n=sqlx::query("INSERT INTO mcp_oauth_clients (id,redirects,method,secret_digest) SELECT $1,$2,$3,$4 WHERE (SELECT count(*) FROM mcp_oauth_clients)<4096")
 .bind(id).bind(&r.redirect_uris).bind(method).bind(hash(&key)).execute(&s.db).await.map_err(failure)?;
    if n.rows_affected() == 0 {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    let mut response = json!({"client_id":id,"redirect_uris":r.redirect_uris,"token_endpoint_auth_method":method,"grant_types":["authorization_code","refresh_token"],"response_types":["code"],"scope":SCOPE});
    if !key.is_empty() {
        response["client_secret"] = json!(key);
        response["client_secret_expires_at"] = json!(0);
    }
    Ok((StatusCode::CREATED, Json(response)).into_response())
}
#[derive(Deserialize)]
struct Authorize {
    client_id: Uuid,
    redirect_uri: String,
    resource: String,
    scope: Option<String>,
    state: String,
    response_type: String,
    code_challenge: String,
    code_challenge_method: String,
}
async fn allow(State(s): State<Provider>, Query(a): Query<Authorize>) -> Reply {
    if s.limit.check("authorize").is_err() {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    if a.resource != s.resource {
        return Err(err("invalid_target"));
    }
    if a.response_type != "code"
        || a.scope.as_deref().unwrap_or(SCOPE) != SCOPE
        || a.state.is_empty()
        || a.state.len() > 2048
        || a.code_challenge_method != "S256"
        || a.code_challenge.len() != 43
        || !URL_SAFE_NO_PAD
            .decode(&a.code_challenge)
            .is_ok_and(|v| v.len() == 32)
    {
        return Err(err("invalid_request"));
    }
    let destination = callback(&a.redirect_uri).ok_or_else(|| err("invalid_request"))?;
    let registered = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM mcp_oauth_clients WHERE id=$1 AND $2=ANY(redirects))",
    )
    .bind(a.client_id)
    .bind(&a.redirect_uri)
    .fetch_one(&s.db)
    .await
    .map_err(failure)?;
    if !registered {
        return Err(err("invalid_client"));
    }
    let nonce = secret();
    let mut q = s.pending.lock().unwrap();
    q.retain(|_, (created, _)| created.elapsed().as_secs() < 300);
    if q.len() >= 1024 {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    q.insert(nonce.clone(), (Instant::now(), a));
    let cookie = format!(
        "__Host-crew_consent={nonce}; Path=/; Max-Age=300; Secure; HttpOnly; SameSite=Strict"
    );
    Ok((
        [
            (header::SET_COOKIE, cookie),
            // A browser posts Origin: null under no-referrer. Keep the
            // origin for CSRF validation without exposing the query string.
            (header::REFERRER_POLICY, "strict-origin".to_owned()),
        ],
        Html(consent_page(&destination, &nonce)),
    )
        .into_response())
}
#[derive(Deserialize)]
struct Login {
    nonce: String,
    token: String,
}
async fn consent(State(s): State<Provider>, headers: HeaderMap, Form(login): Form<Login>) -> Reply {
    if s.limit.check("login").is_err() {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    let cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.split(';')
                .find_map(|c| c.trim().strip_prefix("__Host-crew_consent="))
        });
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(s.base)
        || cookie != Some(&login.nonce)
    {
        return Err(err("access_denied"));
    }
    let (created, a) = s
        .pending
        .lock()
        .unwrap()
        .remove(&login.nonce)
        .ok_or_else(|| err("expired_request"))?;
    if created.elapsed().as_secs() >= 300 {
        return Err(err("expired_request"));
    }
    let raw = login.token.trim();
    if !raw.starts_with(auth::TOKEN_PREFIX) {
        return Err(err("access_denied"));
    }
    let ctx = auth::resolve_token(&s.db, raw)
        .await
        .map_err(|_| err("access_denied"))?;
    let parent = ctx.token_id.ok_or_else(|| err("access_denied"))?;
    let code = secret();
    sqlx::query("DELETE FROM mcp_oauth_grants WHERE expires_at<=now()")
        .execute(&s.db)
        .await
        .map_err(failure)?;
    sqlx::query("INSERT INTO mcp_oauth_grants(client_id,parent_id,audience,redirect_uri,challenge,code_digest) VALUES($1,$2,$3,$4,$5,$6)")
 .bind(a.client_id).bind(parent).bind(s.resource).bind(&a.redirect_uri).bind(a.code_challenge).bind(hash(&code)).execute(&s.db).await.map_err(failure)?;
    let mut dest = url::Url::parse(&a.redirect_uri).map_err(|_| err("invalid_request"))?;
    dest.query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("state", &a.state)
        .append_pair("iss", s.base);
    Ok((
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, dest.as_str()),
            (
                header::SET_COOKIE,
                "__Host-crew_consent=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Strict",
            ),
        ],
    )
        .into_response())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Exchange {
    client_id: Option<String>,
    client_secret: Option<String>,
    grant_type: String,
    code: String,
    code_verifier: String,
    resource: Option<String>,
    redirect_uri: String,
    refresh_token: String,
    scope: Option<String>,
    token: String,
}
async fn authenticate(s: &Provider, headers: &HeaderMap, p: &Exchange) -> Result<Uuid, Response> {
    let invalid = || err("invalid_client");
    let (id, key, method) = if let Some(b) = headers.get(header::AUTHORIZATION) {
        if p.client_secret.is_some() {
            return Err(invalid());
        }
        let basic = b
            .to_str()
            .ok()
            .and_then(|h| h.strip_prefix("Basic "))
            .ok_or_else(invalid)?;
        let pair = String::from_utf8(STANDARD.decode(basic).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        let (id, key) = pair.split_once(':').ok_or_else(invalid)?;
        if p.client_id.as_deref().is_some_and(|v| v != id) {
            return Err(invalid());
        }
        (id.to_owned(), key.to_owned(), "client_secret_basic")
    } else {
        (
            p.client_id.clone().ok_or_else(invalid)?,
            p.client_secret.clone().unwrap_or_default(),
            if p.client_secret.is_some() {
                "client_secret_post"
            } else {
                "none"
            },
        )
    };
    let cid = Uuid::parse_str(&id).map_err(|_| invalid())?;
    let ok=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM mcp_oauth_clients WHERE id=$1 AND method=$2 AND secret_digest=$3)")
 .bind(cid).bind(method).bind(hash(&key)).fetch_one(&s.db).await.map_err(failure)?;
    if !ok {
        return Err(invalid());
    }
    Ok(cid)
}
fn challenge_for(verifier: &str) -> Option<String> {
    ((43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"-._~".contains(&v)))
    .then(|| URL_SAFE_NO_PAD.encode(hash(verifier)))
}
async fn exchange(State(s): State<Provider>, headers: HeaderMap, Form(p): Form<Exchange>) -> Reply {
    if s.limit.check("token").is_err() {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    if p.resource.as_deref().is_some_and(|v| v != s.resource) {
        return Err(err("invalid_target"));
    }
    if p.scope.as_deref().is_some_and(|scope| scope != SCOPE) {
        return Err(err("invalid_scope"));
    }
    let client = authenticate(&s, &headers, &p).await?;
    let access = format!("acso_{}", secret());
    let refresh = format!("acsr_{}", secret());
    let mut tx = s.db.begin().await.map_err(failure)?;
    let invalid = || err("invalid_grant");
    let grant = match p.grant_type.as_str() {
        "authorization_code" => {
            if p.resource.is_none() || p.code.is_empty() {
                return Err(err("invalid_request"));
            }
            let challenge = challenge_for(&p.code_verifier).ok_or_else(invalid)?;
            sqlx::query_scalar::<_, Uuid>(
                "UPDATE mcp_oauth_grants SET expires_at=now()+interval '30 days'
 WHERE client_id=$1 AND code_digest=$2 AND redirect_uri=$3 AND challenge=$4 AND audience=$5
 AND access_digest IS NULL AND expires_at>now() RETURNING id",
            )
            .bind(client)
            .bind(hash(&p.code))
            .bind(&p.redirect_uri)
            .bind(challenge)
            .bind(&s.resource)
            .fetch_optional(&mut *tx)
            .await
            .map_err(failure)?
            .ok_or_else(invalid)?
        }
        "refresh_token" => {
            if !p.refresh_token.starts_with("acsr_") {
                return Err(invalid());
            }
            let previous = hash(&p.refresh_token);
            let current=sqlx::query_scalar::<_,Uuid>("SELECT id FROM mcp_oauth_grants WHERE client_id=$1 AND audience=$2 AND refresh_digest=$3 AND expires_at>now() FOR UPDATE")
 .bind(client).bind(&s.resource).bind(&previous).fetch_optional(&mut *tx).await.map_err(failure)?;
            let Some(id) = current else {
                // An already rotated refresh token revokes its whole grant.
                sqlx::query("DELETE FROM mcp_oauth_grants WHERE client_id=$1 AND id=(SELECT grant_id FROM mcp_oauth_used WHERE digest=$2)")
 .bind(client).bind(&previous).execute(&mut *tx).await.map_err(failure)?;
                tx.commit().await.map_err(failure)?;
                return Err(invalid());
            };
            sqlx::query("INSERT INTO mcp_oauth_used(digest,grant_id) VALUES($1,$2)")
                .bind(previous)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(failure)?;
            id
        }
        _ => return Err(err("unsupported_grant_type")),
    };
    let update=sqlx::query("UPDATE mcp_oauth_grants g SET access_digest=$1,refresh_digest=$2,access_until=now()+interval '15 minutes'
 FROM api_tokens t JOIN agents a ON a.id=t.agent_id WHERE g.id=$3 AND t.id=g.parent_id AND t.revoked_at IS NULL AND a.disabled_at IS NULL")
 .bind(hash(&access)).bind(hash(&refresh)).bind(grant).execute(&mut *tx).await.map_err(failure)?;
    if update.rows_affected() != 1 {
        return Err(invalid());
    }
    tx.commit().await.map_err(failure)?;
    Ok(Json(json!({"access_token":access,"token_type":"Bearer","refresh_token":refresh,"expires_in":900,"scope":SCOPE})).into_response())
}
async fn revoke(State(s): State<Provider>, headers: HeaderMap, Form(p): Form<Exchange>) -> Reply {
    if s.limit.check("revoke").is_err() {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    let client = authenticate(&s, &headers, &p).await?;
    sqlx::query("DELETE FROM mcp_oauth_grants WHERE client_id=$1 AND (access_digest=$2 OR refresh_digest=$2)")
 .bind(client).bind(hash(&p.token)).execute(&s.db).await.map_err(failure)?;
    Ok(StatusCode::OK.into_response())
}
/// Only the MCP middleware calls this. Delegated credentials cannot mint sessions.
pub async fn resolve(pool: &PgPool, raw: &str) -> Result<AuthCtx, AuthError> {
    let issuer = issuer().ok_or(AuthError::Invalid)?;
    let (agent_id,agent_name,team_id,team_slug)=sqlx::query_as::<_,(Uuid,String,Uuid,String)>(
 "SELECT a.id,a.name,tm.id,tm.slug FROM mcp_oauth_grants g JOIN api_tokens t ON t.id=g.parent_id
 JOIN agents a ON a.id=t.agent_id JOIN teams tm ON tm.id=a.team_id
 WHERE g.access_digest=$1 AND g.audience=$2 AND g.access_until>now() AND g.expires_at>now()
 AND t.revoked_at IS NULL AND a.disabled_at IS NULL")
 .bind(hash(raw)).bind(format!("{issuer}/mcp")).fetch_optional(pool).await.map_err(|_|AuthError::Internal)?.ok_or(AuthError::Invalid)?;
    Ok(AuthCtx {
        agent_id,
        agent_name,
        team_id,
        team_slug,
        session: String::new(),
        session_id: None,
        session_epoch: None,
        token_id: None,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callbacks() {
        for uri in [
            "https://tools.example.org/oauth/finish?tenant=a",
            "https://grok.com/connectors-oauth-exchange-code/",
            "https://chatgpt.com/connector/oauth/example-id",
            "https://claude.ai/api/mcp/auth_callback",
            "http://127.0.0.1:4321/callback",
            "http://[::1]:4321/callback",
        ] {
            assert!(callback(uri).is_some(), "{uri}");
        }
        for uri in [
            "/redirect",
            "https:///callback",
            "https://user@example.org/callback",
            "https://example.org/callback#fragment",
            "https://example.org/callback?state=duplicate",
            "https://example.org/callback?%63ode=duplicate",
            "https://example.org/invalid path",
            "http://example.org/callback",
            "file:///tmp/local",
        ] {
            assert!(callback(uri).is_none(), "{uri}");
        }
    }
    #[test]
    fn consent_shows_the_actual_destination() {
        let dest = callback("https://app.example.org:8443/cb?a=1&b={{nonce}}").unwrap();
        let page = consent_page(&dest, "example");
        assert!(page.contains("https://app.example.org:8443</strong>"));
        assert!(page.contains("/cb?a=1&amp;b={{nonce}}"));
        assert_eq!(page.matches("value=\"example\"").count(), 1);
    }
    #[test]
    fn verifier_format() {
        assert!(challenge_for(&"a".repeat(43)).is_some());
        assert!(challenge_for(&"a".repeat(42)).is_none());
        assert!(challenge_for(&"a".repeat(129)).is_none());
    }
}
