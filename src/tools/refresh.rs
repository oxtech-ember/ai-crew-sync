//! A stateless HTTP client may keep yesterday's tool descriptions across a deploy.
//! A fresh server cannot tell a new chat from one with an old catalogue. Send
//! at most one refresh hint per observed chat unless it already listed tools.
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

use rmcp::{
    ErrorData, RoleServer,
    model::SubscriptionFilter,
    service::{RequestContext, SubscriptionContext},
};

use super::{Bus, auth_of, request_identity};

type Key = (uuid::Uuid, uuid::Uuid, String);
const LIMIT: usize = 8192;

#[derive(Default)]
struct Seen {
    keys: HashSet<Key>,
    modern_sources: HashSet<&'static str>,
    order: VecDeque<Key>,
}

#[derive(Default, Clone)]
pub(super) struct CatalogueSeen(Arc<Mutex<Seen>>);

impl CatalogueSeen {
    // No token or raw client conversation ID is kept here. This cache is
    // only for deduplication, never for access control or routing.
    fn first(&self, auth: &crate::auth::AuthCtx) -> bool {
        let key = (auth.team_id, auth.agent_id, auth.session.clone());
        let Ok(mut seen) = self.0.lock() else {
            return false;
        };
        if !seen.keys.insert(key.clone()) {
            return false;
        }
        seen.order.push_back(key);
        if seen.order.len() > LIMIT
            && let Some(old) = seen.order.pop_front()
        {
            seen.keys.remove(&old);
        }
        true
    }

    pub(super) fn listed(&self, ctx: &RequestContext<RoleServer>) {
        if let Ok(auth) = auth_of(ctx) {
            self.first(&auth);
            tracing::info!("MCP catalogue listed");
        }
    }

    pub(super) async fn hint(&self, ctx: &RequestContext<RoleServer>) {
        // Modern peers receive changes only through subscriptions/listen.
        let Ok((auth, source)) = request_identity(ctx) else {
            return;
        };
        let legacy = ctx.protocol_version().is_some_and(|v| v.has_initialize());
        if !legacy {
            // Only log the fixed field name. Never record the chat ID.
            if !auth.session.is_empty()
                && self
                    .0
                    .lock()
                    .is_ok_and(|mut seen| seen.modern_sources.insert(source))
            {
                tracing::info!(source, "MCP catalogue requires subscriptions/listen");
            }
            return;
        }
        let Some(parts) = ctx.extensions.get::<http::request::Parts>() else {
            return;
        };
        let accepts_sse = parts.headers.get_all(http::header::ACCEPT).iter().any(|v| {
            v.to_str().is_ok_and(|s| {
                s.split(',')
                    .any(|item| item.trim().eq_ignore_ascii_case("text/event-stream"))
            })
        });
        if accepts_sse && !auth.session.is_empty() && self.first(&auth) {
            // rmcp switches just this response to SSE. Keep the actual tool
            // result on the same stream and never retry the tool itself.
            let sent = ctx.peer.notify_tool_list_changed().await.is_ok();
            tracing::info!(sent, source, "MCP chat catalogue refresh hint");
        }
    }
}

pub(crate) fn filter(requested: &SubscriptionFilter) -> Option<SubscriptionFilter> {
    requested
        .tools_list_changed
        .filter(|v| *v)
        .map(|_| SubscriptionFilter::builder().tools_list_changed().build())
}

impl Bus {
    pub(super) async fn listen_catalogue(&self, ctx: SubscriptionContext) -> Result<(), ErrorData> {
        let auth = auth_of(ctx.request_context())?;
        if ctx.accepted().tools_list_changed != Some(true) {
            return Ok(());
        }
        static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(256);
        let _slot = SLOTS
            .try_acquire()
            .map_err(|_| ErrorData::internal_error("catalogue subscription limit reached", None))?;
        let mut changed = self.seen.first(&auth);
        tracing::info!(changed, "MCP catalogue subscription opened");
        let mut last = crate::store::conversations::capability_enabled(&self.db, &auth)
            .await
            .ok();
        // Limit the lifetime of a stream authenticated at its start. The
        // only live switch in this build is the team's conversations flag.
        let end = tokio::time::Instant::now() + Duration::from_secs(3600);
        loop {
            if changed && ctx.sink().notify_tool_list_changed().await.is_err() {
                break;
            }
            tokio::select! {
                _ = ctx.cancelled() => break,
                _ = tokio::time::sleep_until(end) => break,
                _ = tokio::time::sleep(Duration::from_secs(30)) => {}
            }
            changed = false;
            if let Ok(next) = crate::store::conversations::capability_enabled(&self.db, &auth).await
            {
                changed = last.replace(next).is_some_and(|old| next != old);
            }
        }
        Ok(())
    }
}
