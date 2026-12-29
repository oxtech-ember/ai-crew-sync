//! A team-only web console. Mounted at exactly /admin, separate from /admin/*.
use crate::{
    auth::hash_token,
    error::BusError,
    ratelimit::RateLimiter,
    store::admin::{self, Actor},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Clone)]
struct Panel {
    pool: PgPool,
    origin: String,
    limiter: RateLimiter,
}
const COOKIE: &str = "__Secure-crew_admin";
fn random() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}

pub fn router(pool: PgPool) -> Router<PgPool> {
    let Ok(origin) = std::env::var("BUS_PANEL_ORIGIN") else {
        return Router::new();
    };
    let url = url::Url::parse(&origin).expect("invalid BUS_PANEL_ORIGIN");
    assert!(
        url.scheme() == "https" && url.origin().ascii_serialization() == origin,
        "BUS_PANEL_ORIGIN must be a canonical HTTPS origin"
    );
    Router::new()
        .route("/admin", get(page).post(update))
        .layer(DefaultBodyLimit::max(4096))
        .layer(axum::middleware::map_response(
            |mut res: Response| async move {
                let h = res.headers_mut();
                h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                h.insert(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("strict-origin"),
                );
                h.insert(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                );
                h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
                res
            },
        ))
        .with_state(Panel {
            pool,
            origin,
            limiter: RateLimiter::new(30).unwrap(),
        })
}
#[derive(Deserialize)]
struct Page {
    data: Option<u8>,
}
struct Identity {
    team: Uuid,
    admin: Option<Uuid>,
    user: Uuid,
    handle: String,
    slug: String,
    digest: Vec<u8>,
    csrf: String,
}
async fn identity(pool: &PgPool, h: &HeaderMap) -> Result<Identity, StatusCode> {
    let raw = h
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            s.split(';').find_map(|c| {
                let (k, v) = c.trim().split_once('=')?;
                (k == COOKIE).then_some(v)
            })
        })
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let digest = hash_token(raw);
    let (team, admin, user, handle, slug) =
        sqlx::query_as::<_, (Uuid, Option<Uuid>, Uuid, String, String)>(
            "SELECT u.team_id,c.id,u.id,u.handle,t.slug FROM panel_sessions s
 LEFT JOIN admin_tokens c ON c.id=s.credential AND c.revoked_at IS NULL
 LEFT JOIN panel_access p ON p.id=s.member_access
 JOIN team_users u ON u.id=coalesce(c.owner_id,p.owner_id)
 JOIN teams t ON t.id=u.team_id
 WHERE s.digest=$1 AND s.expires_at>now() AND (p.id IS NOT NULL OR c.team_id=u.team_id)",
        )
        .bind(&digest)
        .fetch_optional(pool)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(Identity {
        team,
        admin,
        user,
        handle,
        slug,
        digest,
        csrf: hex::encode(hash_token(&format!("panel-action:{raw}"))),
    })
}
async fn page(
    State(s): State<Panel>,
    headers: HeaderMap,
    Query(q): Query<Page>,
) -> Result<Response, StatusCode> {
    if q.data != Some(1) {
        let nonce = random();
        let policy = format!(
            "default-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'; connect-src 'self'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'"
        );
        return Ok((
            [(header::CONTENT_SECURITY_POLICY, policy)],
            Html(
                include_str!("panel.html")
                    .replace("/* coordination */", include_str!("coordination.js"))
                    .replace("{{nonce}}", &nonce),
            ),
        )
            .into_response());
    }
    let who = identity(&s.pool, &headers).await?;
    let owner = who.admin.is_none().then_some(who.user);
    let observe = who.admin.is_some()
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM crew_observers WHERE user_id=$1)",
        )
        .bind(who.user)
        .fetch_one(&s.pool)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let subscriptions=sqlx::query_scalar::<_,serde_json::Value>(
        "SELECT jsonb_build_object('agent',a.name,'chat',s.session,
          'filters',jsonb_agg(jsonb_build_object('project',s.project,'area',s.area) ORDER BY s.project,s.area),
          'unread',(SELECT count(*) FROM crew_updates u WHERE u.agent_id=s.agent_id AND u.session=s.session))
         FROM crew_subscriptions s JOIN agents a ON a.id=s.agent_id
         WHERE a.team_id=$1 AND ($2 OR a.owner_id=$3)
         GROUP BY a.name,s.agent_id,s.session ORDER BY a.name,s.session")
        .bind(who.team).bind(observe).bind(who.user)
        .fetch_all(&s.pool).await.map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;
    let users = sqlx::query_as::<_, (Uuid, String, String, bool,bool)>(
        "SELECT u.id,u.handle,u.display_name,
         EXISTS(SELECT 1 FROM admin_tokens c WHERE c.owner_id=u.id
         AND c.team_id=u.team_id AND c.revoked_at IS NULL),
         EXISTS(SELECT FROM panel_access p WHERE p.owner_id=u.id)
         FROM team_users u WHERE u.team_id=$1 AND ($2::uuid IS NULL OR u.id=$2) ORDER BY lower(u.display_name),u.handle",
    )
    .bind(who.team).bind(owner)
    .fetch_all(&s.pool)
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let agents = sqlx::query_as::<_, (Option<Uuid>, String, bool)>(
        "SELECT owner_id,name,disabled_at IS NOT NULL FROM agents WHERE team_id=$1 AND name NOT LIKE 'human:%' AND ($2::uuid IS NULL OR owner_id=$2) ORDER BY name",
    )
    .bind(who.team).bind(owner)
    .fetch_all(&s.pool)
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let keys = admin::visible_tokens(&s.pool, who.team, owner)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let users: Vec<_> = users
        .into_iter()
        .map(|(id, handle, name, admin,access)| json!({"access":access,"id":id,"handle":handle,"name":name,"admin":admin}))
        .collect();
    let agents: Vec<_> = agents
        .into_iter()
        .map(|(owner, name, disabled)| json!({"owner":owner,"name":name,"disabled":disabled}))
        .collect();
    let linked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM mm_links WHERE owner_id=$1)")
        .bind(who.user)
        .fetch_one(&s.pool)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let keys: Vec<_> = keys.into_iter().filter(|k| !k.revoked).collect();
    Ok(Json(json!({
        "mm":crate::mattermost::bot().is_some(),"linked":linked,"personal":owner.is_some(),"observe":observe, "team": who.slug, "me": who.handle, "csrf": who.csrf,
        "users": users, "agents": agents, "keys": keys, "subscriptions":subscriptions
    }))
    .into_response())
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Action {
    Mattermost {
        disconnect: bool,
    },
    Coordinate {
        command: crate::coordination::Command,
    },
    Login {
        key: String,
    },
    Logout,
    Access {
        owner: Uuid,
        enable: bool,
    },
    User {
        handle: String,
        name: String,
    },
    Agent {
        owner: Uuid,
        name: String,
    },
    Assign {
        owner: Uuid,
        name: String,
    },
    Issue {
        agent: String,
        label: Option<String>,
    },
    Replace {
        agent: String,
        id: Uuid,
    },
    Revoke {
        id: Uuid,
    },
    Disable {
        agent: String,
    },
}
fn cookie(raw: &str, seconds: u32) -> Response {
    let value = format!(
        "{COOKIE}={raw}; Path=/admin; Max-Age={seconds}; Secure; HttpOnly; SameSite=Strict"
    );
    ([(header::SET_COOKIE, value)], Json(json!({"ok":true}))).into_response()
}
fn problem(e: BusError) -> StatusCode {
    match e {
        BusError::Conflict(_) => StatusCode::CONFLICT,
        BusError::Invalid(_) => StatusCode::BAD_REQUEST,
        BusError::NotFound(_) => StatusCode::NOT_FOUND,
        BusError::Db(_) => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::FORBIDDEN,
    }
}
async fn update(
    State(s): State<Panel>,
    headers: HeaderMap,
    Json(op): Json<Action>,
) -> Result<Response, StatusCode> {
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(s.origin.as_str()) {
        return Err(StatusCode::FORBIDDEN);
    }
    let pool = &s.pool;
    if let Action::Login { key } = op {
        if s.limiter.check("login").is_err() {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let session = random();
        sqlx::query("DELETE FROM panel_sessions WHERE expires_at<=now()")
            .execute(pool)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let result = if key.starts_with("acsu_") {
            sqlx::query(
                "INSERT INTO panel_sessions(digest,member_access)
             SELECT $1,id FROM panel_access WHERE digest=$2",
            )
            .bind(hash_token(&session))
            .bind(hash_token(&key))
            .execute(pool)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        } else {
            let ctx = admin::resolve_admin(pool, &key)
                .await
                .map_err(problem)?
                .ok_or(StatusCode::UNAUTHORIZED)?;
            sqlx::query(
                "INSERT INTO panel_sessions(digest,credential)
         SELECT $1,id  FROM admin_tokens
         WHERE id=$2
         AND revoked_at IS NULL  AND owner_id IS NOT NULL AND team_id IS NOT NULL",
            )
            .bind(hash_token(&session))
            .bind(ctx.id)
            .execute(pool)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        };
        if result.rows_affected() != 1 {
            return Err(StatusCode::UNAUTHORIZED);
        }
        return Ok(cookie(&session, 3600));
    }
    let who = identity(pool, &headers).await?;
    if headers.get("x-crew-csrf").and_then(|x| x.to_str().ok()) != Some(&who.csrf) {
        return Err(StatusCode::FORBIDDEN);
    }
    let actor = match who.admin {
        Some(id) => Actor::Admin(id),
        None if matches!(
            op,
            Action::Mattermost { .. }
                | Action::Issue { .. }
                | Action::Replace { .. }
                | Action::Revoke { .. }
                | Action::Logout
        ) =>
        {
            Actor::Member(who.user)
        }
        None => return Err(StatusCode::FORBIDDEN),
    };
    let team = who.team;
    match op {
        Action::Mattermost { disconnect } => {
            return Ok(
                Json(crate::mattermost::action(pool, who.user, disconnect).await?).into_response(),
            );
        }
        Action::Access { owner, enable } => {
            let mut tx = pool
                .begin()
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            let key = enable.then(|| format!("acsu_{}", random()));
            let changed=if let Some(key)=&key {
                sqlx::query("INSERT INTO panel_access(owner_id,digest)
                 SELECT id,$3 FROM team_users WHERE id=$1 AND team_id=$2 ON CONFLICT(owner_id) DO NOTHING")
                  .bind(owner).bind(team).bind(hash_token(key)).execute(&mut *tx).await
            } else {
                sqlx::query("DELETE FROM panel_access p USING team_users u
                  WHERE u.id=p.owner_id AND u.id=$1 AND u.team_id=$2")
                  .bind(owner).bind(team).execute(&mut *tx).await
            }.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            if changed.rows_affected() != 1 {
                return Err(StatusCode::CONFLICT);
            }
            admin::audit(
                &mut tx,
                actor,
                if enable {
                    "panel.grant"
                } else {
                    "panel.revoke"
                },
                Some(team),
                Some(owner),
                json!({}),
            )
            .await
            .map_err(problem)?;
            tx.commit()
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            if enable {
                return Ok(Json(json!({"key":key})).into_response());
            }
        }
        Action::Coordinate { command } => {
            return Ok(
                Json(crate::coordination::run(pool, team, &who.handle, command).await?)
                    .into_response(),
            );
        }
        Action::Login { .. } => unreachable!(),
        Action::Logout => {
            sqlx::query("DELETE FROM panel_sessions WHERE digest=$1")
                .bind(who.digest)
                .execute(pool)
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            return Ok(cookie("", 0));
        }
        Action::User { handle, name } => {
            let id = admin::panel_user(pool, actor, team, &handle, &name)
                .await
                .map_err(problem)?;
            return Ok(Json(json!({"id":id})).into_response());
        }
        Action::Agent { owner, name } => admin::panel_agent(pool, actor, team, owner, &name, false)
            .await
            .map_err(problem)?,
        Action::Assign { owner, name } => admin::panel_agent(pool, actor, team, owner, &name, true)
            .await
            .map_err(problem)?,
        Action::Replace { agent, id } => {
            let issued = admin::issue_or_replace(pool, actor, team, &agent, None, Some(id))
                .await
                .map_err(problem)?;
            return Ok(Json(json!({"key":issued.token})).into_response());
        }
        Action::Issue { agent, label } => {
            let issued = admin::issue_token(pool, actor, team, &agent, label)
                .await
                .map_err(problem)?;
            return Ok(Json(json!({"key":issued.token})).into_response());
        }
        Action::Revoke { id } => admin::revoke_token(pool, actor, Some(team), id)
            .await
            .map_err(problem)?,
        Action::Disable { agent } => admin::disable_agent(pool, actor, team, &agent)
            .await
            .map_err(problem)?,
    }
    Ok(Json(json!({"ok":true})).into_response())
}
