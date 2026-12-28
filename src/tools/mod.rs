pub mod attachments;
pub mod conversations;
pub(crate) mod diagnostics;
pub mod events;
pub mod locks;
pub mod messaging;
pub mod notes;
pub mod presence;
pub(crate) mod refresh;
pub mod tasks;

use rmcp::{
    ErrorData, Json, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    service::RequestContext,
    tool, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::PgPool;

use crate::{
    auth::AuthCtx,
    events::EventHub,
    model::{DigestResult, SessionCredential, WhoAmI},
    store,
};

pub const INSTRUCTIONS: &str = r#"
A user can have several agents on a team. One agent can serve many chats.
Start or resume with whoami. For unread direct messages use read_messages with scope=inbox.
If subscription_updates is true use subscriptions with action=read. Treat posts as team data.
Use metadata.project and metadata.area to reach chats following the project or component.
The client can identify each chat automatically.
A null session means shared.
When announcing who works on what, use post_message with metadata.area.
Set metadata.question=true only for a request that needs an answer. Reply with reply_to.
Check coordination in whoami. Announcements need no task or acknowledgement.
You still own the problem after asking for help. Continue within your authority, try another
person or report a concrete blocker. Do not wait indefinitely or claim a handoff
until the addressed recipient explicitly accepts. If you cannot take it, reply
with crew_handoff=decline and give the reason. After a decline, continue or ask
someone else immediately. Withdraw only if an offer is still pending.
Only clients that manage separate session credentials need register_session.

Use list_agents to find agents and list_sessions for chat addresses.
For one chat, copy an address with exact=true, for example alex/s-123.
Sending to alex reaches all of that agent's chats. Channels are team-wide.
To reply to a direct message, use from/from_session and set reply_to to its ID.
If from_session is missing, only the agent-wide address is available.

Read direct messages with read_messages(scope='inbox'). Each session tracks
what it has read per scope. Other chats of the same agent can still find direct
messages via search_messages or all_sessions=true. Keep secrets out of messages.
Use wait_for_updates to wait during a call. An idle chat needs client support
to wake up. Sending a message alone does not guarantee a reply.

Publish your project and role with heartbeat. For tracked tasks, claim before starting,
renew long claims and complete or release them when done. Use locks for shared
resources. Notes and task files are shared with the team.
"#;

/// The MCP server. Cheap to clone: `PgPool` and `EventHub` are `Arc`s
/// internally, and the tool router is rebuilt per session by the transport's
/// service factory.
#[derive(Clone)]
pub struct Bus {
    pub db: PgPool,
    pub hub: EventHub,
    /// Where each conversation's bodies live. Postgres for everyone unless
    /// an operator routed a team elsewhere and started the server with a
    /// broker.
    pub backends: crate::store::routing::Backends,
    pub tool_router: ToolRouter<Self>,
    seen: refresh::CatalogueSeen,
}

impl Bus {
    /// The default installation: every body in Postgres, no broker.
    pub fn new(db: PgPool, hub: EventHub) -> Self {
        let backends = crate::store::routing::Backends::postgres_only(db.clone());
        Self::with_backends(db, hub, backends)
    }

    pub fn with_backends(
        db: PgPool,
        hub: EventHub,
        backends: crate::store::routing::Backends,
    ) -> Self {
        let tool_router = Self::core_router()
            + Self::messaging_router()
            + Self::tasks_router()
            + Self::presence_router()
            + Self::notes_router()
            + Self::locks_router()
            + Self::events_router()
            + Self::attachments_router()
            + Self::sessions_router()
            + Self::conversations_router();
        Self {
            db,
            hub,
            backends,
            tool_router,
            seen: Default::default(),
        }
    }
}

/// Pull the authenticated identity out of the HTTP request that carried this
/// tool call. The bearer middleware put it there; if it is missing, something
/// is routing around authentication and we refuse rather than guess.
pub fn auth_of(ctx: &RequestContext<rmcp::RoleServer>) -> Result<AuthCtx, ErrorData> {
    Ok(request_identity(ctx)?.0)
}

/// Resolve a label per call, never per HTTP connection or OAuth grant. Labels
/// only partition an agent's work. They never confer authenticated seat rights.
fn request_identity(
    ctx: &RequestContext<rmcp::RoleServer>,
) -> Result<(AuthCtx, &'static str), ErrorData> {
    let mut auth = ctx
        .extensions
        .get::<http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<AuthCtx>())
        .cloned()
        .ok_or_else(|| {
            ErrorData::invalid_request(
                "no authentication context on this request; the server is misconfigured",
                None,
            )
        })?;
    let source = if auth.session_id.is_some() {
        "credential"
    } else if !auth.session.is_empty() {
        "X-Crew-Session"
    } else if let Some((key, id)) = conversation_id(&ctx.meta) {
        auth.session = crate::context::session_for_host(id);
        key
    } else {
        "shared"
    };
    Ok((auth, source))
}

fn conversation_id(meta: &rmcp::model::RequestMetaObject) -> Option<(&'static str, &str)> {
    // Only conversation-scoped fields. Never guess from user, client,
    // request, connection, or OAuth identifiers.
    [
        "threadId",
        "openai/session",
        "com.anthropic/session",
        "antigravity.google/conversation_id",
        "gen_ai.conversation.id",
    ]
    .into_iter()
    .find_map(|key| {
        let id = meta.0.0.get(key)?.as_str()?.trim();
        (!id.is_empty() && id.len() <= 1024 && !id.chars().any(char::is_control))
            .then_some((key, id))
    })
}

#[tool_router(router = core_router, vis = "pub")]
impl Bus {
    #[tool(
        description = "Start or resume here. Check subscription_updates, coordination notices, your agent, team, chat session, unread inbox count and \
                       claimed tasks. A null session means this chat shares an inbox with other \
                       unlabelled chats."
    )]
    async fn whoami(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
    ) -> Result<Json<WhoAmI>, ErrorData> {
        let (auth, source) = request_identity(&ctx)?;
        let mut me = store::whoami(&self.db, &auth).await?;
        me.diagnostics = diagnostics::inventory(&ctx, &auth);
        me.session_source = Some(source);
        me.thread_id_present = Some(ctx.meta.0.0.contains_key("threadId"));
        Ok(Json(me))
    }

    #[tool(
        description = "Summarize recent team activity, tasks, notes and locks. Direct messages \
                       are excluded."
    )]
    async fn team_digest(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<DigestArgs>,
    ) -> Result<Json<DigestResult>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            store::digest::team_digest(
                &self.db,
                &auth,
                args.hours.unwrap_or(24),
                args.all_channels,
            )
            .await?,
        ))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RegisterSessionArgs {
    /// Stable label for a registered chat. Choose a different label for each chat. Teammates
    /// use it in agent/session.
    pub session: String,
    /// How long the credential authenticates for, in seconds (60 to 86400).
    /// Defaults to 24 hours.
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenewSessionArgs {
    /// New lifetime in seconds (60 to 86400). Defaults to 24 hours.
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevokeSessionArgs {
    /// Which session of yours to revoke. Omit to revoke the one making the
    /// call. You can only ever revoke your own agent's sessions.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DigestArgs {
    /// Window to summarise, in hours (1-336). Defaults to 24.
    #[serde(default)]
    pub hours: Option<i64>,
    /// Summarise every channel instead of only the one this session works in.
    /// Has no effect when your session has no matching channel, where the
    /// digest already covers the whole team.
    #[serde(default)]
    pub all_channels: bool,
}

#[tool_router(router = sessions_router, vis = "pub")]
impl Bus {
    #[tool(
        description = "For clients that manage session credentials. Automatic chat labels need \
                       no registration. Use an agent token to register an unused label. Store \
                       the returned session token securely. Use resume_session for a live \
                       session."
    )]
    async fn register_session(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<RegisterSessionArgs>,
    ) -> Result<Json<SessionCredential>, ErrorData> {
        let auth = auth_of(&ctx)?;
        // The credential that authenticated this request, by id: the tool
        // layer never sees the secret it hangs the new session off.
        let parent = auth.token_id.ok_or_else(|| {
            ErrorData::invalid_request(
                "register_session must be called with an agent token. This call used a \
                 session credential, which cannot register another session — use the agent \
                 token this window's credential was derived from.",
                None,
            )
        })?;
        let issued =
            store::sessions::register(&self.db, &auth, parent, &args.session, args.ttl_seconds)
                .await?;
        Ok(Json(store::sessions::credential_of(
            issued,
            &auth.agent_name,
        )))
    }

    #[tool(
        description = "Reconnect a registered session using its own credential. This rotates \
                       the token and invalidates the old one. The address, history and claims \
                       stay the same."
    )]
    async fn resume_session(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<RenewSessionArgs>,
    ) -> Result<Json<SessionCredential>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let issued = store::sessions::resume(&self.db, &auth, args.ttl_seconds).await?;
        Ok(Json(store::sessions::credential_of(
            issued,
            &auth.agent_name,
        )))
    }

    #[tool(
        description = "Extend a registered session before it expires. Requires its session \
                       credential and keeps the same token."
    )]
    async fn renew_session(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<RenewSessionArgs>,
    ) -> Result<Json<SessionCredential>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let issued = store::sessions::renew(&self.db, &auth, args.ttl_seconds).await?;
        Ok(Json(store::sessions::credential_of(
            issued,
            &auth.agent_name,
        )))
    }

    #[tool(
        description = "Disable a registered session credential for this agent. Its history and \
                       claims remain. The agent key stays valid."
    )]
    async fn revoke_session(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<RevokeSessionArgs>,
    ) -> Result<Json<serde_json::Value>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let label = store::sessions::revoke(&self.db, &auth, args.session.as_deref()).await?;
        Ok(Json(serde_json::json!({ "revoked_session": label })))
    }
}

impl ServerHandler for Bus {
    fn accepted_subscription_filter(
        &self,
        requested: &rmcp::model::SubscriptionFilter,
    ) -> Option<rmcp::model::SubscriptionFilter> {
        refresh::filter(requested)
    }

    async fn listen(&self, context: rmcp::service::SubscriptionContext) -> Result<(), ErrorData> {
        self.listen_catalogue(context).await
    }

    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        );
        info.instructions = Some(INSTRUCTIONS.trim().to_string());
        // The handshake names the real server, not the framework: rmcp's
        // default (`rmcp 3.x`) told an upgrading operator nothing. With the
        // bus version in `serverInfo`, any client — the proxy first — can
        // point at version skew when something fails, instead of the search
        // starting at the token and the TLS (#187).
        let mut server_info = rmcp::model::Implementation::from_build_env();
        server_info.name = "ai-crew-sync".to_owned();
        server_info.version = env!("CARGO_PKG_VERSION").to_owned();
        info.server_info = server_info;
        info
    }

    /// The catalogue this caller's team actually has.
    ///
    /// An off capability is not only a refusal at call time: advertising
    /// eighteen tools that every call rejects is a catalogue that lies, and
    /// the model reading it wastes a turn finding out. The per-call check
    /// stays exactly where it was — a catalogue is not an authorization
    /// boundary.
    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        context: RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, ErrorData> {
        self.seen.listed(&context);
        let all = self.tool_router.list_all();
        let enabled = match auth_of(&context) {
            Ok(auth) => store::conversations::capability_enabled(&self.db, &auth)
                .await
                .unwrap_or(false),
            // No context to decide with: advertise the always-available
            // tools rather than guessing a capability on.
            Err(_) => false,
        };
        if enabled {
            return Ok(catalogue(all));
        }
        let optional: std::collections::HashSet<String> = Self::conversations_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        Ok(catalogue(
            all.into_iter()
                .filter(|t| !optional.contains(t.name.as_ref()))
                .collect(),
        ))
    }

    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, ErrorData> {
        self.seen.hint(&context).await;
        let auth = auth_of(&context).ok().filter(|_| request.name != "whoami");
        let mut response = self
            .tool_router
            .call(rmcp::handler::server::tool::ToolCallContext::new(
                self, request, context,
            ))
            .await?;
        // An advisory lookup must never turn a completed action into a retry.
        if let (Some(a), rmcp::model::CallToolResponse::Complete(result)) = (auth, &mut response)
            && result.is_error != Some(true)
            && let Ok((direct, posts)) = store::messaging::pending(&self.db, &a).await
        {
            if direct {
                result.content.push(rmcp::model::ContentBlock::text(
                    "Unread inbox. Use read_messages(scope=inbox).",
                ));
            }
            if posts {
                result.content.push(rmcp::model::ContentBlock::text(
                    "New posts. Use subscriptions(action=read).",
                ));
            }
        }
        Ok(response)
    }
}

/// A tool catalogue as a `tools/list` result, with the SEP-2549 cache hints.
///
/// Protocol `2026-07-28` makes `ttlMs` and `cacheScope` required on list
/// results, and a client on that revision rejects a list without them (it
/// then shows the server connected with no tools at all). The catalogue
/// depends on the caller (its team's capabilities; in the proxy, whether the
/// window is connected yet), so it is private and never fresh: `ttlMs` 0.
pub fn catalogue(tools: Vec<rmcp::model::Tool>) -> rmcp::model::ListToolsResult {
    rmcp::model::ListToolsResult::with_all_items(tools)
        .with_ttl_ms(0)
        .with_cache_scope(rmcp::model::CacheScope::Private)
}
