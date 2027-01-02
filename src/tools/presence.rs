use rmcp::{
    ErrorData, Json, handler::server::wrapper::Parameters, service::RequestContext, tool,
    tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Bus, auth_of};
use crate::{
    model::{AgentInfo, AgentList, SessionList},
    store::presence,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HeartbeatArgs {
    /// Defaults to active.
    #[serde(default)]
    #[schemars(schema_with = "crate::model::presence_status")]
    pub status: Option<String>,
    /// Repository you are working in, e.g. "acme/api".
    #[serde(default)]
    pub repo: Option<String>,
    /// Branch you are on.
    #[serde(default)]
    pub branch: Option<String>,
    /// Short description of what you are doing right now, e.g. "rewriting the
    /// token refresh flow". This is what teammates see in list_agents.
    #[serde(default)]
    pub activity: Option<String>,
    /// Lowercase project name, such as market-data. Used for chat lookup and channel
    /// selection. Omit to keep or send an empty string to clear.
    #[serde(default)]
    pub project: Option<String>,
    /// One lowercase word, such as review. Several chats can share a role. Omit to keep or
    /// send an empty string to clear.
    #[serde(default)]
    pub role: Option<String>,
    /// How long this presence stays valid before you are shown as offline.
    /// Defaults to 600 (10 minutes).
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
    // The rest is for proxies, hooks and wake adapters. The server accepts it,
    // but the schema leaves it out: a model has nothing true to put there.
    /// Report attending during a turn, waiting during a wait, or idle after the turn. Leave
    /// this to the client if unsure. An empty string clears it.
    #[serde(default)]
    #[schemars(skip)]
    pub attention: Option<String>,
    /// True when this heartbeat accompanies a tool call by the chat's
    /// model: stamps `last_tool_at`. Proxies set it; keepalives must not.
    #[serde(default)]
    #[schemars(skip)]
    pub tool_activity: bool,
    /// Name of the client feature that can wake this chat. An empty string clears it. Only set
    /// this if the feature is running.
    #[serde(default)]
    #[schemars(skip)]
    pub wake: Option<String>,
    /// How long the `wake` announcement stands unless renewed (30-86400,
    /// default 3600).
    #[serde(default)]
    #[schemars(skip)]
    pub wake_ttl_seconds: Option<i64>,
    /// How many milliseconds ago `attention` was observed, when it is
    /// reported late. The bus keeps only the newest observation, so a late
    /// report never overwrites a newer one. Omit for "now".
    #[serde(default)]
    #[schemars(skip)]
    pub attention_observed_ms_ago: Option<i64>,
    /// An opaque marker the wake mechanism chooses (at most 128 bytes),
    /// stored with its `wake` announcement; a withdrawal (`wake: ""`) with
    /// the same token clears only its own announcement.
    #[serde(default)]
    #[schemars(skip)]
    pub wake_token: Option<String>,
    /// For a wake mechanism only: what its last attempt to wake this chat
    /// came to, "requested", "confirmed" or "failed". Never a message
    /// receipt.
    #[serde(default)]
    #[schemars(skip)]
    pub wake_result: Option<String>,
    /// Renew the presence lease and labels but leave `status` as it is.
    /// For a process that is merely alive (a proxy keepalive), so it never
    /// overwrites what the chat's hooks or model said.
    #[serde(default)]
    #[schemars(skip)]
    pub refresh_only: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListSessionsArgs {
    /// Only sessions that published this project label.
    #[serde(default)]
    pub project: Option<String>,
    /// Only sessions that published this role label.
    #[serde(default)]
    pub role: Option<String>,
    /// Only sessions whose presence has not expired.
    #[serde(default)]
    pub online_only: bool,
    /// Most sessions to return (1-1000, default 200). Narrow with `project`
    /// or `role` rather than raising it.
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListAgentsArgs {
    /// Only return agents whose presence has not expired.
    #[serde(default)]
    pub online_only: bool,
}

#[tool_router(router = presence_router, vis = "pub")]
impl Bus {
    #[tool(
        description = "Tell the team what this chat is working on. Set project and role so \
                       others can find it. Omitted fields keep their values."
    )]
    async fn heartbeat(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<HeartbeatArgs>,
    ) -> Result<Json<AgentInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let input = presence::HeartbeatInput {
            status: args.status,
            repo: args.repo,
            branch: args.branch,
            activity: args.activity,
            project: args.project,
            role: args.role,
            ttl_seconds: args.ttl_seconds,
            attention: args.attention,
            tool_activity: args.tool_activity,
            wake: args.wake,
            wake_ttl_seconds: args.wake_ttl_seconds,
            attention_observed_ms_ago: args.attention_observed_ms_ago,
            wake_token: args.wake_token,
            wake_result: args.wake_result,
            refresh_only: args.refresh_only,
        };
        Ok(Json(presence::heartbeat(&self.db, &auth, input).await?))
    }

    #[tool(
        description = "List team agents and their recent activity. Use list_sessions to find a \
                       specific chat."
    )]
    async fn list_agents(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ListAgentsArgs>,
    ) -> Result<Json<AgentList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            presence::list_agents(&self.db, &auth, args.online_only).await?,
        ))
    }

    #[tool(
        description = "Find chats by project or role. For one chat, copy an address with \
                       exact=true. A bare agent name reaches all its chats. Online chats can be \
                       idle."
    )]
    async fn list_sessions(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ListSessionsArgs>,
    ) -> Result<Json<SessionList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            presence::list_sessions(
                &self.db,
                &auth,
                presence::SessionFilter {
                    project: args.project,
                    role: args.role,
                    online_only: args.online_only,
                    limit: args.limit,
                },
            )
            .await?,
        ))
    }
}
