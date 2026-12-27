//! Opt-in field inventory on the authenticated caller's own whoami response.
//! Do not collect raw requests, tool arguments, values or credential digests.
use crate::{auth::AuthCtx, model::RequestDiagnostics};
use rmcp::{RoleServer, service::RequestContext};

const LIMIT: usize = 64;

fn selected(selector: &str, team: &str, agent: &str) -> bool {
    selector == "all"
        || (!team.is_empty()
            && !agent.is_empty()
            && selector.split_once('/') == Some((team, agent)))
}

fn names<'a>(keys: impl Iterator<Item = &'a str>, omitted: &mut bool) -> Vec<String> {
    let mut result = Vec::new();
    for key in keys {
        // Metadata keys are caller-controlled. Return only short protocol-like
        // names and filter common credential and identifier formats.
        if result.len() == LIMIT {
            *omitted = true;
            break;
        }
        if key.is_empty()
            || key.len() > 96
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
            || key.split(['.', '/', '-']).any(|part| {
                let part = part.to_ascii_lowercase();
                ["acs_", "acsa_", "acss_", "acso_", "acsr_", "sk_"]
                    .iter()
                    .any(|prefix| part.starts_with(prefix))
                    || (part.len() >= 24 && part.bytes().all(|b| b.is_ascii_hexdigit()))
            })
            || uuid::Uuid::try_parse(key).is_ok()
        {
            *omitted = true;
            continue;
        }
        result.push(key.to_owned());
    }
    result.sort_unstable();
    result
}

#[derive(Clone)]
struct WireKeys(Vec<String>, bool);

// After authentication, before rmcp. Skip large or unbounded bodies.
pub(crate) async fn capture(
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::body::{Body, HttpBody, to_bytes};
    const MAX: usize = 64 * 1024;
    if req.method() == http::Method::POST
        && req
            .body()
            .size_hint()
            .upper()
            .is_some_and(|n| n <= MAX as u64)
        && let Some(auth) = req.extensions().get::<AuthCtx>()
        && let Ok(selector) = std::env::var("BUS_WHOAMI_DIAGNOSTICS")
        && selected(&selector, &auth.team_slug, &auth.agent_name)
    {
        let Ok(bytes) = to_bytes(std::mem::take(req.body_mut()), MAX).await else {
            return axum::response::IntoResponse::into_response(http::StatusCode::BAD_REQUEST);
        };
        if let Ok(call) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && call["method"] == "tools/call"
            && call["params"]["name"] == "whoami"
        {
            let mut omitted = false;
            let keys = call["params"]["_meta"]
                .as_object()
                .map(|meta| names(meta.keys().map(String::as_str), &mut omitted))
                .unwrap_or_default();
            req.extensions_mut().insert(WireKeys(keys, omitted));
        }
        *req.body_mut() = Body::from(bytes);
    }
    next.run(req).await
}

pub(super) fn inventory(
    ctx: &RequestContext<RoleServer>,
    auth: &AuthCtx,
) -> Option<RequestDiagnostics> {
    let selector = std::env::var("BUS_WHOAMI_DIAGNOSTICS").ok()?;
    if !selected(&selector, &auth.team_slug, &auth.agent_name) {
        return None;
    }
    let parts = ctx.extensions.get::<http::request::Parts>()?;
    let mut omitted = false;
    let meta_keys = names(ctx.meta.0.0.keys().map(String::as_str), &mut omitted);
    let header_names = names(parts.headers.keys().map(|key| key.as_str()), &mut omitted);
    let raw_meta_keys = parts.extensions.get::<WireKeys>().map(|wire| {
        omitted |= wire.1;
        let key = "gen_ai.conversation.id";
        tracing::info!(
            at_ingress = wire.0.iter().any(|k| k == key),
            at_handler = meta_keys.iter().any(|k| k == key),
            "whoami conversation field"
        );
        wire.0.clone()
    });
    Some(RequestDiagnostics {
        raw_meta_keys,
        meta_keys,
        header_names,
        omitted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_all_or_one_explicit_agent() {
        assert!(selected("all", "example", "one"));
        assert!(selected("all", "other", "two"));
        assert!(selected("example/one", "example", "one"));
        for bad in [
            "",
            "one",
            "example/*",
            "other/one",
            "example/two",
            "example/one/two",
        ] {
            assert!(!selected(bad, "example", "one"));
        }
    }

    #[test]
    fn bound_and_filter_untrusted_field_names() {
        let mut omitted = false;
        let fields = [
            "threadId",
            "openai/session",
            "anthropic.com/chat_id",
            "x-client",
            "bad\nname",
            "acs_example",
            "550e8400-e29b-41d4-a716-446655440000",
        ];
        assert_eq!(
            names(fields.into_iter(), &mut omitted),
            [
                "anthropic.com/chat_id",
                "openai/session",
                "threadId",
                "x-client"
            ]
        );
        assert!(omitted);
        omitted = false;
        assert_eq!(
            names(std::iter::repeat_n("key", LIMIT + 1), &mut omitted).len(),
            LIMIT
        );
        assert!(omitted);
    }
}
