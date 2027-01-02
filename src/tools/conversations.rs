//! MCP tools for conversations: addressed threads with honest receipts.
//!
//! Thin, like every other handler here. Two things are worth saying about
//! the descriptions, because they are read by models:
//!
//! * they name what a receipt **is not** — reading is not acknowledging, a
//!   resolution does not complete a task, and an unknown presentation is not
//!   a "no";
//! * they never offer a way to speak for someone else. There is no argument
//!   for whose receipt this is, and there is no "send as".

use rmcp::{
    ErrorData, Json, handler::server::wrapper::Parameters, service::RequestContext, tool,
    tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Bus, auth_of};
use crate::{
    model::{
        ConversationInfo, ConversationList, ConversationRead, ConversationUpdates, InboxBatch,
        InboxState, MessageReceipts, ProjectInfo, ProjectList, ReceiptInfo, SentMessage,
        TransferResult,
    },
    store::{conversations as store, inbox},
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InboxFetchArgs {
    /// How many references to take at most. Default 20, ceiling 50.
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InboxConfirmArgs {
    /// The `delivery_id` of every reference you are now holding durably.
    pub delivery_ids: Vec<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct EmptyInboxArgs {}

fn uuid_arg(field: &str, raw: &str) -> Result<Uuid, ErrorData> {
    raw.trim().parse::<Uuid>().map_err(|_| {
        ErrorData::invalid_params(
            format!("{field} must be the opaque id returned by the bus, not a name"),
            None,
        )
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateConversationArgs {
    /// What this thread is about, in a line.
    pub title: String,
    /// Project this thread belongs to, by name or id. Everyone with access
    /// to that project can read it. Required unless `private` is true.
    #[serde(default)]
    pub project: Option<String>,
    /// Make it visible only to its members. Fixed at creation: a thread
    /// cannot be widened afterwards, because people spoke in it on those
    /// terms.
    #[serde(default)]
    pub private: bool,
    /// Windows to invite, as `agent` or `agent/session` (find_recipient gives
    /// you the exact address). They are invited, not enrolled: each accepts
    /// with join_conversation.
    #[serde(default)]
    pub invite: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConversationIdArgs {
    /// The conversation's opaque id.
    pub conversation_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListConversationsArgs {
    /// Include archived threads.
    #[serde(default)]
    pub include_archived: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InviteArgs {
    pub conversation_id: String,
    /// `agent` or `agent/session`.
    pub address: String,
    /// Defaults to participant. An observer reads and acknowledges but does not post.
    #[serde(default)]
    #[schemars(schema_with = "crate::model::member_role")]
    pub role: Option<String>,
    /// Also share earlier messages, as far back as you can read yourself. A member invited
    /// again after removal always starts from now.
    #[serde(default)]
    pub history_from_start: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveMemberArgs {
    pub conversation_id: String,
    /// `agent` or `agent/session`.
    pub address: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendConversationMessageArgs {
    pub conversation_id: String,
    pub body: String,
    /// A new UUID for each message. Repeat it only to retry the same body: that returns the
    /// original message instead of posting twice.
    pub request_id: String,
    /// ID of the message you answer.
    #[serde(default)]
    pub reply_to: Option<String>,
    /// Component or work area this message is about.
    #[serde(default)]
    pub area: Option<String>,
    /// True only if every recipient should reply.
    #[serde(default)]
    pub question: bool,
    /// Extra JSON data. Use the named arguments above where one exists.
    #[serde(default)]
    #[schemars(schema_with = "crate::model::any_json_schema")]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadConversationArgs {
    pub conversation_id: String,
    /// Return messages after this logical sequence. Use `next_after_seq`
    /// from the previous page.
    #[serde(default)]
    pub after_seq: Option<i64>,
    /// Messages per page (1-200, default 50).
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MessageIdArgs {
    pub message_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AckArgs {
    /// The message you are acknowledging. Explicit: acknowledging happens
    /// one message at a time, never "everything up to here".
    pub message_id: String,
    /// Also record that you acted on it, not only that you read it. This
    /// does not complete a task, merge a PR or close anything by itself.
    #[serde(default)]
    pub resolved: bool,
    /// A line for the sender: what you did, or why you will not.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TransferArgs {
    pub conversation_id: String,
    /// Another window **of your own agent**, as `agent/session`. It has to
    /// accept with join_conversation; nothing moves until it does.
    pub to: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitConversationArgs {
    /// How long to block, in seconds (1-300, default 50).
    #[serde(default)]
    pub timeout_seconds: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectArgs {
    /// Project name (one lower-case word) or id.
    pub project: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectAccessArgs {
    pub project: String,
    /// Teammate's agent handle.
    pub agent: String,
    /// Grant access, or revoke it with false.
    #[serde(default = "default_true")]
    pub grant: bool,
}

fn default_true() -> bool {
    true
}

#[tool_router(router = conversations_router, vis = "pub")]
impl Bus {
    #[tool(
        description = "Start a thread with named members, where you can see who read and who acted on each message. Set project to let everyone with access to it read the thread, or private=true for members only. This cannot be changed later. Each invited chat must accept with join_conversation."
    )]
    async fn create_conversation(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<CreateConversationArgs>,
    ) -> Result<Json<ConversationInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            store::create_conversation(
                &self.db,
                &auth,
                store::CreateInput {
                    title: args.title,
                    project: args.project,
                    private: args.private,
                    invite: args.invite,
                },
            )
            .await?,
        ))
    }

    #[tool(
        description = "List threads this chat belongs to or is invited to, and project threads you can read. Private threads of others are not shown."
    )]
    async fn list_conversations(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ListConversationsArgs>,
    ) -> Result<Json<ConversationList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(ConversationList {
            conversations: store::list_conversations(&self.db, &auth, args.include_archived)
                .await?,
        }))
    }

    #[tool(
        description = "Invite a chat to a thread, or change the role of a member. Owners and moderators only. The chat becomes a member when it calls join_conversation."
    )]
    async fn invite_to_conversation(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<InviteArgs>,
    ) -> Result<Json<ConversationInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        Ok(Json(
            store::invite(
                &self.db,
                &auth,
                id,
                &args.address,
                args.role.as_deref(),
                args.history_from_start,
            )
            .await?,
        ))
    }

    #[tool(
        description = "Accept an invitation or a seat transfer addressed to this chat. Another chat of yours cannot accept it for you."
    )]
    async fn join_conversation(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ConversationIdArgs>,
    ) -> Result<Json<ConversationInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        Ok(Json(store::join(&self.db, &auth, id).await?))
    }

    #[tool(
        description = "Leave a thread. Your messages and receipts stay. You need a new invitation to return."
    )]
    async fn leave_conversation(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ConversationIdArgs>,
    ) -> Result<Json<serde_json::Value>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        store::leave(&self.db, &auth, id).await?;
        Ok(Json(serde_json::json!({ "left": args.conversation_id })))
    }

    #[tool(
        description = "Remove another member from a thread. Owners and moderators only, and only an owner can remove an owner. Their messages stay."
    )]
    async fn remove_conversation_member(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<RemoveMemberArgs>,
    ) -> Result<Json<ConversationInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        Ok(Json(
            store::remove_member(&self.db, &auth, id, &args.address).await?,
        ))
    }

    #[tool(
        description = "Close a thread to new messages. Its history stays readable. Owners and moderators only."
    )]
    async fn archive_conversation(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ConversationIdArgs>,
    ) -> Result<Json<ConversationInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        Ok(Json(
            store::archive_conversation(&self.db, &auth, id).await?,
        ))
    }

    #[tool(
        description = "Offer this chat's seat in a thread to another chat of your own agent. You keep the seat until that chat calls join_conversation. Use invite_to_conversation for other agents."
    )]
    async fn transfer_membership(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<TransferArgs>,
    ) -> Result<Json<TransferResult>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        Ok(Json(
            store::transfer_membership(&self.db, &auth, id, &args.to).await?,
        ))
    }

    #[tool(
        description = "Post a message in a thread. The result lists the chats it is addressed to. It does not show that anyone read it. If publication is pending_publication the message is recorded: do not send it again."
    )]
    async fn send_conversation_message(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<SendConversationMessageArgs>,
    ) -> Result<Json<SentMessage>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        let request_id = uuid_arg("request_id", &args.request_id)?;
        let reply_to = match args.reply_to.as_deref() {
            Some(r) => Some(uuid_arg("reply_to", r)?),
            None => None,
        };
        Ok(Json(
            store::send(
                &self.db,
                &auth,
                id,
                store::SendInput {
                    body: args.body,
                    request_id,
                    reply_to,
                    metadata: super::messaging::with_labels(
                        args.metadata,
                        [
                            ("area", args.area.map(Into::into)),
                            ("question", args.question.then_some(true.into())),
                            ("project", None),
                            ("crew_handoff", None),
                        ],
                    )?,
                },
            )
            .await?,
        ))
    }

    #[tool(
        description = "Read a thread, oldest first. Use next_after_seq as after_seq for the next page. Reading does not acknowledge anything: use ack_message for that. If `unavailable` is not null, body is an empty placeholder: the backend is unreachable, or the text was never stored or is no longer held. Never quote or summarise it."
    )]
    async fn read_conversation(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ReadConversationArgs>,
    ) -> Result<Json<ConversationRead>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        Ok(Json(
            store::read(
                &self.db,
                &self.backends,
                &auth,
                id,
                args.after_seq,
                args.limit,
            )
            .await?,
        ))
    }

    #[tool(
        description = "Read one thread message by ID, with your own receipt. If `unavailable` is not null, body is an empty placeholder: the backend is unreachable, or the text was never stored or is no longer held. Never quote or summarise it."
    )]
    async fn get_conversation_message(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<MessageIdArgs>,
    ) -> Result<Json<crate::model::ConversationMessage>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let message_id = uuid_arg("message_id", &args.message_id)?;
        Ok(Json(
            store::get_message(&self.db, &self.backends, &auth, message_id).await?,
        ))
    }

    #[tool(
        description = "Record that this chat read a thread message, or with resolved=true that it also acted on it. This does not complete a task or close anything else."
    )]
    async fn ack_message(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<AckArgs>,
    ) -> Result<Json<ReceiptInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let message_id = uuid_arg("message_id", &args.message_id)?;
        Ok(Json(
            store::ack(&self.db, &auth, message_id, args.resolved, args.note).await?,
        ))
    }

    #[tool(
        description = "Show who a thread message was addressed to and what each chat did with it: delivered, presented, acknowledged, resolved. A missing time means not observed. It does not mean no."
    )]
    async fn get_message_receipts(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<MessageIdArgs>,
    ) -> Result<Json<MessageReceipts>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let message_id = uuid_arg("message_id", &args.message_id)?;
        Ok(Json(store::receipts(&self.db, &auth, message_id).await?))
    }

    #[tool(
        description = "List thread messages waiting for this chat, without their text. Read each with get_conversation_message, then call confirm_inbox_delivery. A reference can arrive twice."
    )]
    async fn fetch_conversation_inbox(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<InboxFetchArgs>,
    ) -> Result<Json<InboxBatch>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            inbox::fetch(&self.db, &self.backends, &auth, args.limit).await?,
        ))
    }

    #[tool(
        description = "Confirm that you received references from fetch_conversation_inbox, so they are not sent again. `ai-crew-sync mcp proxy` does this for you. It does not mean read: use ack_message for that."
    )]
    async fn confirm_inbox_delivery(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<InboxConfirmArgs>,
    ) -> Result<Json<serde_json::Value>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let done = inbox::confirm(&self.db, &self.backends, &auth, &args.delivery_ids).await?;
        Ok(Json(serde_json::json!({
            "confirmed": done.confirmed.len(),
            "of": args.delivery_ids.len(),
            // Which ids, so a caller that lost the previous answer can tell
            // what it may forget from what it is still owed.
            "confirmed_ids": done.confirmed,
            "already_confirmed": done.already_confirmed,
        })))
    }

    #[tool(
        description = "For wake adapters. Count thread messages waiting for this chat. undelivered is authoritative. Compare pending_heads to detect arrivals. Broker numbers can lag or be missing."
    )]
    async fn conversation_inbox_status(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(_args): Parameters<EmptyInboxArgs>,
    ) -> Result<Json<InboxState>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(inbox::state(&self.db, &self.backends, &auth).await?))
    }

    #[tool(
        description = "Wait until a thread has messages this chat has not acknowledged, or a timeout. Returns threads and counts. Read the text with read_conversation."
    )]
    async fn wait_for_conversation_updates(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<WaitConversationArgs>,
    ) -> Result<Json<ConversationUpdates>, ErrorData> {
        let auth = auth_of(&ctx)?;
        store::require_capability(&self.db, &auth).await?;
        let timeout = args.timeout_seconds.unwrap_or(50).clamp(1, 300);
        let started = std::time::Instant::now();
        // Subscribe before the first check, so a message that lands between
        // the two is not missed; notifications are hints and the database is
        // the truth, exactly as wait_for_updates does it.
        let mut rx = self.hub.subscribe();
        loop {
            let waiting = store::activity(&self.db, &auth).await?;
            if !waiting.is_empty() {
                return Ok(Json(ConversationUpdates {
                    conversations: waiting,
                    waited_seconds: started.elapsed().as_secs() as i64,
                }));
            }
            let left = timeout - started.elapsed().as_secs() as i64;
            if left <= 0 {
                return Ok(Json(ConversationUpdates {
                    conversations: Vec::new(),
                    waited_seconds: started.elapsed().as_secs() as i64,
                }));
            }
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(left.min(5) as u64),
                rx.recv(),
            )
            .await;
        }
    }

    #[tool(
        description = "Create a project that controls who can read its threads. You get access. Give it to others with grant_project_access."
    )]
    async fn create_project(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ProjectArgs>,
    ) -> Result<Json<ProjectInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            store::create_project(&self.db, &auth, &args.project).await?,
        ))
    }

    #[tool(description = "List projects you have access to and who else has it.")]
    async fn list_projects(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
    ) -> Result<Json<ProjectList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(ProjectList {
            projects: store::list_projects(&self.db, &auth).await?,
        }))
    }

    #[tool(
        description = "Give an agent access to a project, or remove it with grant=false. You need access yourself. Removal takes effect at once."
    )]
    async fn grant_project_access(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ProjectAccessArgs>,
    ) -> Result<Json<ProjectInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            store::set_project_access(&self.db, &auth, &args.project, &args.agent, args.grant)
                .await?,
        ))
    }

    #[tool(
        description = "Read a thread after every chat of your agent that belonged to it has closed. Needs the agent token. Read-only and audited. It restores no membership."
    )]
    async fn recover_conversation_history(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ReadConversationArgs>,
    ) -> Result<Json<ConversationRead>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let id = uuid_arg("conversation_id", &args.conversation_id)?;
        Ok(Json(
            store::recover_history(
                &self.db,
                &self.backends,
                &auth,
                id,
                args.after_seq,
                args.limit,
            )
            .await?,
        ))
    }
}
