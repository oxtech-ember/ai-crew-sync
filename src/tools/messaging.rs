use rmcp::{
    ErrorData, Json, handler::server::wrapper::Parameters, service::RequestContext, tool,
    tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Bus, auth_of};
use crate::{
    model::{ChannelInfo, ChannelList, MessageList, PostMessageResult},
    store::messaging,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NotifyArgs {
    /// Text for your agent's owner. Do not include secrets.
    message: String,
    /// Defaults to info.
    #[serde(default, rename = "type")]
    #[schemars(schema_with = "crate::model::notice_kind")]
    kind: Option<String>,
}
fn default_limit() -> i64 {
    50
}
fn default_true() -> bool {
    true
}
fn default_scope() -> String {
    "all".into()
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateChannelArgs {
    /// Channel name, e.g. "deploys". A leading '#' is optional and names are
    /// lowercased. Creating a channel that already exists is not an error.
    pub name: String,
    /// Optional one-line description of what belongs in this channel.
    #[serde(default)]
    pub topic: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PostMessageArgs {
    /// Team channel. Choose either channel or to.
    #[serde(default)]
    pub channel: Option<String>,
    /// Channel messages only. Alert all listening chats about urgent team changes.
    #[serde(default)]
    pub announce: bool,
    /// agent/session for one chat, or agent for all its chats.
    #[serde(default)]
    pub to: Option<String>,
    /// The message text. Keep it short and factual; teammates' agents read
    /// this. Hard limit 1 MiB — attach a file rather than pasting a huge log.
    pub body: String,
    /// Original message ID. Routes the reply to the sender chat or original channel. Omit to and channel.
    #[serde(default)]
    pub reply_to: Option<i64>,
    /// Project this message is about. Chats that follow it are notified of channel messages.
    #[serde(default)]
    pub project: Option<String>,
    /// Component or work area this message is about, for example Ports / Assimp.
    #[serde(default)]
    pub area: Option<String>,
    /// True only if you need a reply.
    #[serde(default)]
    pub question: bool,
    /// Transfer of responsibility for area, in direct messages only. offer starts it and you
    /// stay responsible until accept. Answer an offer with accept, or with decline and the
    /// reason in body. withdraw cancels your own pending offer. All three need reply_to with
    /// the offer ID.
    #[serde(default)]
    #[schemars(schema_with = "crate::model::handoff_step")]
    pub handoff: Option<String>,
    /// Extra JSON data. Use the named arguments above where one exists.
    #[serde(default)]
    #[schemars(schema_with = "crate::model::any_json_schema")]
    pub metadata: Option<serde_json::Value>,
    /// Small files to ship with the message (diffs, logs, configs). Max 8
    /// files, 256 KiB each (decoded).
    #[serde(default)]
    pub attachments: Option<Vec<AttachmentInput>>,
}

/// Fold the named arguments into `metadata`, where the bus and older clients
/// keep them. The same key given twice with different values is an error.
pub(super) fn with_labels(
    metadata: Option<serde_json::Value>,
    labels: [(&str, Option<serde_json::Value>); 4],
) -> Result<Option<serde_json::Value>, crate::error::BusError> {
    use crate::error::BusError;
    if labels.iter().all(|(_, v)| v.is_none()) {
        return Ok(metadata);
    }
    let mut value =
        crate::store::normalize_metadata(metadata).unwrap_or_else(|| serde_json::json!({}));
    let map = value
        .as_object_mut()
        .ok_or_else(|| BusError::invalid("metadata must be a JSON object"))?;
    for (key, label) in labels {
        let Some(label) = label else { continue };
        if map.get(key).is_some_and(|old| *old != label) {
            return Err(BusError::invalid(format!(
                "metadata.{key} contradicts the argument of the same meaning. Send only the \
                 argument"
            )));
        }
        map.insert(key.to_owned(), label);
    }
    Ok(Some(value))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttachmentInput {
    pub filename: String,
    /// MIME type; defaults to application/octet-stream.
    #[serde(default)]
    pub content_type: Option<String>,
    /// File content, base64-encoded.
    pub data_base64: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadMessagesArgs {
    /// inbox for direct messages, a channel name for one channel, or all for both (default).
    #[serde(default = "default_scope")]
    pub scope: String,
    /// When true (the default) return only messages you have not read yet and
    /// advance your read cursor. Set false to re-read recent history.
    #[serde(default = "default_true")]
    pub only_new: bool,
    /// Maximum messages to return (1-200).
    #[serde(default = "default_limit")]
    pub limit: i64,
    /// Include direct messages to other chats of this agent. Off by default. This view has its
    /// own read position.
    #[serde(default)]
    pub all_sessions: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchMessagesArgs {
    /// Full-text search terms.
    pub query: String,
    /// Maximum messages to return (1-200).
    #[serde(default = "default_limit")]
    pub limit: i64,
}

#[tool_router(router = messaging_router, vis = "pub")]
impl Bus {
    #[tool(
        description = "Follow channel posts about a project, an area or both. follow and unfollow take the filter, list shows your filters, read returns new posts. Repeat read while more is true."
    )]
    async fn subscriptions(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<messaging::SubscriptionArgs>,
    ) -> Result<Json<messaging::SubscriptionResult>, ErrorData> {
        Ok(Json(
            messaging::subscriptions(&self.db, &auth_of(&ctx)?, args).await?,
        ))
    }

    #[tool(description = "List team channels, their topics and message counts.")]
    async fn list_channels(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
    ) -> Result<Json<ChannelList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(messaging::list_channels(&self.db, &auth).await?))
    }

    #[tool(description = "Create a team channel or update the topic of an existing one.")]
    async fn create_channel(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<CreateChannelArgs>,
    ) -> Result<Json<ChannelInfo>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            messaging::create_channel(&self.db, &auth, &args.name, args.topic).await?,
        ))
    }

    #[tool(
        description = "Send your owner, a person, a private Mattermost message. Starts a new thread. Reply in an existing thread with post_message and reply_to. Replies arrive in read_messages."
    )]
    async fn notify_user(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<NotifyArgs>,
    ) -> Result<Json<PostMessageResult>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            messaging::notify_owner(
                &self.db,
                &auth,
                None,
                &args.message,
                args.kind.as_deref().unwrap_or("info"),
                None,
            )
            .await?,
        ))
    }
    #[tool(
        description = "Send a message to one chat (to=agent/session), to all chats of an agent (to=agent) or to a team channel (channel). Reply with body and reply_to only. Human replies go to the original Mattermost thread. For a direct question set question=true. Pass message.id as question_id to wait_for_updates."
    )]
    async fn post_message(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<PostMessageArgs>,
    ) -> Result<Json<PostMessageResult>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let raw = args.attachments.unwrap_or_default();
        let metadata = with_labels(
            args.metadata,
            [
                ("project", args.project.map(Into::into)),
                ("area", args.area.map(Into::into)),
                ("question", args.question.then_some(true.into())),
                ("crew_handoff", args.handoff.map(Into::into)),
            ],
        )?;
        if raw.len() > 8 {
            return Err(
                crate::error::BusError::invalid("a message carries at most 8 attachments").into(),
            );
        }
        let attachments = raw
            .into_iter()
            .map(|a| {
                crate::store::attachments::decode_input(&a.filename, a.content_type, &a.data_base64)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let input = messaging::PostInput {
            channel: args.channel,
            to: args.to,
            announce: args.announce,
            body: args.body,
            reply_to: args.reply_to,
            metadata,
            attachments,
        };
        Ok(Json(messaging::post_message(&self.db, &auth, input).await?))
    }

    #[tool(
        description = "Read new messages and mark them read for this chat. Use scope=inbox for direct messages only. Set only_new=false to see recent history without marking it read."
    )]
    async fn read_messages(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<ReadMessagesArgs>,
    ) -> Result<Json<MessageList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let input = messaging::ReadInput {
            scope: args.scope,
            only_new: args.only_new,
            limit: args.limit,
            all_sessions: args.all_sessions,
        };
        Ok(Json(
            messaging::read_messages(&self.db, &auth, input).await?,
        ))
    }

    #[tool(
        description = "Search team channels and direct messages sent or received by this agent \
                       across all its chats. Read positions stay unchanged."
    )]
    async fn search_messages(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<SearchMessagesArgs>,
    ) -> Result<Json<MessageList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            messaging::search_messages(&self.db, &auth, &args.query, args.limit).await?,
        ))
    }
}
