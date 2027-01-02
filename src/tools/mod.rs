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

pub const INSTRUCTIONS: &str = include_str!("instructions.md");

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Module {
    Locks,
    Tasks,
    Notes,
    Files,
    Groups,
}

#[derive(Deserialize, JsonSchema)]
struct WhoArgs {
    project: Option<String>,
    role: Option<String>,
    activity: Option<String>,
}

const CORE: &[&str] = &[
    "whoami",
    "find_recipient",
    "list_channels",
    "post_message",
    "read_messages",
    "search_messages",
    "notify_user",
    "subscriptions",
    "wait_for_updates",
];

/// Callable but not listed. Clients, proxies and wake adapters use these by
/// name. In front of a model they only compete with the tools it needs.
const UNLISTED: &[&str] = &[
    "heartbeat",
    "register_session",
    "resume_session",
    "renew_session",
    "revoke_session",
    "conversation_inbox_status",
    "recover_conversation_history",
    // claim_task extends a live claim too.
    "renew_task_lease",
];

/// Tools that change nothing, not even a read position.
const READ_ONLY: &[&str] = &[
    "team_digest",
    "list_channels",
    "search_messages",
    "list_tasks",
    "get_task",
    "find_recipient",
    "get_note",
    "list_notes",
    "search_notes",
    "list_locks",
    "get_attachment",
    "list_conversations",
    "read_conversation",
    "get_conversation_message",
    "get_message_receipts",
    "wait_for_conversation_updates",
    "list_projects",
];

/// Tools whose effect the caller cannot undo.
const DESTRUCTIVE: &[&str] = &["delete_note", "remove_conversation_member"];

/// Drop the unlisted tools and add the hints clients use to decide when to ask
/// a person for approval.
fn listed(tools: Vec<rmcp::model::Tool>) -> Vec<rmcp::model::Tool> {
    tools
        .into_iter()
        .filter(|t| !UNLISTED.contains(&t.name.as_ref()))
        .map(|mut t| {
            let name = t.name.as_ref();
            let hints = rmcp::model::ToolAnnotations::new()
                .read_only(READ_ONLY.contains(&name))
                .destructive(DESTRUCTIVE.contains(&name))
                .open_world(matches!(name, "notify_user" | "post_message"));
            t.annotations = Some(hints);
            t
        })
        .collect()
}

/// The MCP server. Cheap to clone: `PgPool` and `EventHub` are `Arc`s
/// internally, and the tool router is rebuilt per session by the transport's
/// service factory.
#[derive(Clone)]
pub struct Bus {
    pub(crate) modules: Vec<Module>,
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
            modules: Vec::new(),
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
        description = "Call first. Optionally set project, role and activity for this chat. Shows your agent, team and chat, unread messages, unanswered questions, pending handoffs, reminders and claimed tasks."
    )]
    async fn whoami(
        &self,
        Parameters(args): Parameters<WhoArgs>,
        ctx: RequestContext<rmcp::RoleServer>,
    ) -> Result<Json<WhoAmI>, ErrorData> {
        let (auth, source) = request_identity(&ctx)?;
        if !auth.session.is_empty()
            || args.project.is_some()
            || args.role.is_some()
            || args.activity.is_some()
        {
            store::presence::heartbeat(
                &self.db,
                &auth,
                store::presence::HeartbeatInput {
                    project: args.project,
                    role: args.role,
                    activity: args.activity,
                    refresh_only: true,
                    tool_activity: true,
                    ..Default::default()
                },
            )
            .await?;
        }
        let mut me = store::whoami(&self.db, &auth).await?;
        me.diagnostics = diagnostics::inventory(&ctx, &auth);
        if !self.modules.is_empty() || me.diagnostics.is_some() {
            me.thread_id_present = Some(ctx.meta.0.0.contains_key("threadId"));
        }
        if self.modules.is_empty() {
            me.agent_id.clear();
            me.team_id.clear();
            me.session_identity = None;
        }
        me.session_source = Some(source);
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
        description = "For clients that manage session credentials. Uses an agent token to register an unused chat label. Store the returned token securely."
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
        let mut instructions = INSTRUCTIONS.trim().to_string();
        if self.modules.contains(&Module::Locks) {
            instructions.push_str("\nLock shared resources while changing them.");
        }
        if self.modules.contains(&Module::Tasks) {
            instructions.push_str(
                "\nClaim a tracked task before starting and complete or release it when done.",
            );
        }
        info.instructions = Some(instructions);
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
        let mut tools: Vec<_> = self
            .tool_router
            .list_all()
            .into_iter()
            .filter(|t| CORE.contains(&t.name.as_ref()))
            .collect();
        for t in &mut tools {
            t.output_schema = None;
            if t.name == "wait_for_updates" {
                let schema = std::sync::Arc::make_mut(&mut t.input_schema);
                schema.remove("$defs");
                if let Some(props) = schema
                    .get_mut("properties")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    props.retain(|k, _| matches!(k.as_str(), "message_id" | "timeout_seconds"));
                }
            }
        }
        for module in &self.modules {
            match module {
                Module::Locks => tools.extend(Self::locks_router().list_all()),
                Module::Tasks => {
                    tools.extend(Self::tasks_router().list_all());
                    tools.extend(
                        Self::core_router()
                            .list_all()
                            .into_iter()
                            .filter(|t| t.name == "team_digest"),
                    );
                }
                Module::Notes => tools.extend(Self::notes_router().list_all()),
                Module::Files => tools.extend(Self::attachments_router().list_all()),
                Module::Groups => {
                    tools.extend(
                        Self::messaging_router()
                            .list_all()
                            .into_iter()
                            .filter(|t| t.name == "create_channel"),
                    );
                    if let Ok(auth) = auth_of(&context)
                        && store::conversations::capability_enabled(&self.db, &auth)
                            .await
                            .unwrap_or(false)
                    {
                        tools.extend(Self::conversations_router().list_all());
                    }
                }
            }
        }
        Ok(catalogue(listed(tools)))
    }

    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, ErrorData> {
        self.seen.hint(&context).await;
        let auth = auth_of(&context).ok().filter(|_| request.name != "whoami");
        if let Some(a) = &auth
            && !a.session.is_empty()
            && request.name != "heartbeat"
        {
            store::presence::heartbeat(
                &self.db,
                a,
                store::presence::HeartbeatInput {
                    refresh_only: true,
                    tool_activity: true,
                    ..Default::default()
                },
            )
            .await?;
        }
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
            && (direct || posts)
        {
            result.content.push(rmcp::model::ContentBlock::text(
                "New messages. Call read_messages.",
            ));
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
