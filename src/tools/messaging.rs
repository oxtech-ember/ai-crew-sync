use std::time::Duration;

use rmcp::{
    ErrorData, Json, handler::server::wrapper::Parameters, service::RequestContext, tool,
    tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Bus, auth_of};
use crate::{
    model::{AskResult, ChannelInfo, ChannelList, MessageList, PostMessageResult},
    store::{agent_id_by_name, messaging},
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
const ASK_DEFAULT_TIMEOUT_SECS: i64 = 45;
const ASK_MAX_TIMEOUT_SECS: i64 = 55;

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

/// Does this agent have a live presence row for some *other* session?
///
/// Used to tell an impossible question from a reasonable one: asking yourself
/// as a person is fine when another of your windows is around to answer, and
/// hopeless when it is not.
async fn has_another_live_session(
    pool: &sqlx::PgPool,
    auth: &crate::auth::AuthCtx,
) -> Result<bool, crate::error::BusError> {
    let (other,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (
             SELECT 1 FROM agent_presence
             WHERE agent_id = $1 AND session <> $2 AND expires_at > now()
         )",
    )
    .bind(auth.agent_id)
    .bind(&auth.session)
    .fetch_one(pool)
    .await?;
    Ok(other)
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
    /// ID of the message you answer. Without it your message does not count as an answer. Set
    /// to or channel as well.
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
#[serde(deny_unknown_fields)]
pub struct AskAgentArgs {
    /// Use list_sessions to find an exact agent/session address. An agent name alone asks all
    /// its chats.
    pub to: String,
    /// The question, sent as a direct message. Omit when resuming with
    /// `resume_message_id`.
    #[serde(default)]
    pub question: Option<String>,
    /// How long to wait for the answer, in seconds (5-55, default 45).
    /// Kept under a minute so HTTP intermediaries do not cut the call.
    #[serde(default)]
    pub timeout_seconds: Option<i64>,
    /// Keep waiting on an earlier question instead of sending a new one:
    /// pass the `question_message_id` from a timed-out ask_agent call.
    #[serde(default)]
    pub resume_message_id: Option<i64>,
}

/// What to tell an asker whose question was not answered in time (#224):
/// the question is stored either way, and what is known about the recipient
/// decides whether waiting longer is likely to help. Never a promise.
fn timeout_suggestion(
    to: &str,
    timeout: i64,
    question_id: i64,
    recipient: &crate::model::RecipientState,
) -> String {
    let resume = format!(
        "ask_agent again with resume_message_id={question_id} (it does not re-send the question)"
    );
    let stored = format!(
        "You still own the problem. Continue within your authority or ask another qualified \
         agent. If blocked, report what you tried and what is missing. Only a reply with \
         reply_to={question_id} counts as the answer, so also check read_messages. {to} has \
         not answered within {timeout}s. Your question (message {question_id}) is stored and \
         stays in their inbox"
    );
    let live = recipient.windows.iter().filter(|w| w.online).count();
    let reach = match recipient.routing.as_str() {
        "agent" if live > 1 => format!(
            " The bare name reaches every window of theirs ({live} connected); ask one \
             window by its `agent/session` address (see list_sessions) to know which will \
             read it."
        ),
        _ => String::new(),
    };
    let online: Vec<&crate::model::RecipientWindow> =
        recipient.windows.iter().filter(|w| w.online).collect();
    if online.is_empty() {
        return format!(
            "{stored}, but no window of theirs is connected: nothing is reading it now. Do \
             what you can now. Check read_messages later, or {resume} once list_sessions shows \
             them online.{reach}"
        );
    }
    if let Some(w) = online
        .iter()
        .find(|w| matches!(w.attention.state.as_str(), "attending" | "waiting"))
    {
        return format!(
            "{stored}. {} is {} (observed {}), so an answer may still come: {resume}.{reach}",
            w.address,
            w.attention.state,
            w.attention.observed_at.as_deref().unwrap_or("recently"),
        );
    }
    if let Some(w) = online.iter().find(|w| w.attention.wake != "unknown") {
        let last = match w.attention.last_wake.as_deref() {
            Some("failed") => " Its last wake attempt failed, so it may need its human.",
            _ => "",
        };
        return format!(
            "{stored}. {} is connected but its model is {}; it announces a wake mechanism \
             ({}), which may start a turn for your question.{last} {resume}, or do other \
             work on the problem and check read_messages later.{reach}",
            w.address, w.attention.state, w.attention.wake,
        );
    }
    let w = online[0];
    format!(
        "{stored}, but {} is connected with its model {} and announces no way to be woken: \
         the question will likely wait until its human starts a turn. Do not wait in a \
         loop. Continue solving the problem and check read_messages later.\
         {reach}",
        w.address, w.attention.state,
    )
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
        description = "Send your owner, a person, a private Mattermost message. Use it when you need human input or to answer a human: sender. Replies arrive in read_messages."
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
        description = "Send a message to one chat (to=agent/session), to all chats of an agent (to=agent) or to a team channel (channel). To answer, set to=from/from_session and reply_to. Use ask_agent if you want to wait for the reply."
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
        // A person has no inbox on the bus. Replies to `human:` senders, and
        // the @owner address for clients with a cached tool list, go to
        // Mattermost instead of a message that nobody would ever read.
        let to = args.to.as_deref().map(str::trim);
        if let Some(to) = to.filter(|to| *to == "@owner" || to.starts_with(messaging::HUMAN_PREFIX))
        {
            let data = crate::store::message_metadata(metadata)?;
            if args.channel.is_some()
                || args.announce
                || !raw.is_empty()
                || data.get("crew_handoff").is_some()
            {
                return Err(crate::error::BusError::invalid(
                    "a message to a person is text only: no channel, announce, attachments or \
                     handoff",
                )
                .into());
            }
            let kind = match data["type"].as_str() {
                Some(kind) => kind,
                None if data["question"] == true => "question",
                None => "info",
            };
            let person = (to != "@owner").then_some(to);
            return Ok(Json(
                messaging::notify_owner(&self.db, &auth, person, &args.body, kind, args.reply_to)
                    .await?,
            ));
        }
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
        description = "Ask one agent a question and wait up to 55 seconds. Only a reply with reply_to counts as the answer. You still own the problem if nobody answers. After a timeout, pass question_message_id as resume_message_id to wait again without resending."
    )]
    async fn ask_agent(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<AskAgentArgs>,
    ) -> Result<Json<AskResult>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let to = args.to.trim().to_owned();
        let timeout = args
            .timeout_seconds
            .unwrap_or(ASK_DEFAULT_TIMEOUT_SECS)
            .clamp(5, ASK_MAX_TIMEOUT_SECS);

        let (target_name, target_session) = messaging::parse_address(&to)?;
        let target_id = agent_id_by_name(&self.db, auth.team_id, &target_name).await?;
        // Asking another of your own sessions is the point of session
        // addressing. What cannot work is an address only *this* window can
        // read, because the call blocks until something answers it.
        if target_id == auth.agent_id {
            let only_me = match target_session.as_deref() {
                // This exact window: nothing else will ever read it.
                Some(s) => s == auth.session,
                // The person: another live window of yours can answer, so this
                // is only hopeless when there is no other one.
                None => !has_another_live_session(&self.db, &auth).await?,
            };
            if only_me {
                return Err(crate::error::BusError::invalid(
                    "nothing would ever read that question: the address resolves to this \
                     session and no other window of yours is live. Ask a teammate, or \
                     another of your own sessions as 'you/<session>' — list_agents shows \
                     which are open.",
                )
                .into());
            }
        }

        // Subscribe before posting or checking so an answer arriving in
        // between still wakes us.
        let mut rx = self.hub.subscribe();

        let question_id = match args.resume_message_id {
            Some(id) => {
                messaging::verify_question(
                    &self.db,
                    &auth,
                    target_id,
                    target_session.as_deref(),
                    id,
                )
                .await?;
                id
            }
            None => {
                let question = args
                    .question
                    .as_deref()
                    .map(str::trim)
                    .filter(|q| !q.is_empty())
                    .ok_or_else(|| {
                        crate::error::BusError::invalid(
                            "provide `question`, or `resume_message_id` to keep waiting on \
                             an earlier one",
                        )
                    })?;
                let posted = messaging::post_message(
                    &self.db,
                    &auth,
                    messaging::PostInput {
                        channel: None,
                        to: Some(to.clone()),
                        // A question is a direct message; it already reaches
                        // the addressee whatever they are focused on.
                        announce: false,
                        body: question.to_owned(),
                        reply_to: None,
                        metadata: Some(serde_json::json!({ "question": true })),
                        attachments: Vec::new(),
                    },
                )
                .await?;
                posted.message.id
            }
        };

        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout as u64);
        loop {
            // Check the database first: covers resumed asks whose answer
            // already landed, and events lost while lagging.
            if let Some(answer) = messaging::find_answer(
                &self.db,
                &auth,
                target_id,
                target_session.as_deref(),
                question_id,
            )
            .await?
            {
                let recipient = crate::store::presence::recipient_state(
                    &self.db,
                    &auth,
                    target_id,
                    &target_name,
                    target_session.as_deref(),
                )
                .await?;
                return Ok(Json(AskResult {
                    answered: true,
                    to,
                    question_message_id: question_id,
                    answer: Some(answer),
                    suggestion: "The answer also sits unread in your inbox; read_messages \
                                 will mark it read."
                        .into(),
                    question_stored: true,
                    recipient,
                }));
            }

            // Wait for a direct message from the target (or the deadline).
            let woke = loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => break false,
                    recv = rx.recv() => match recv {
                        Ok(ev) => {
                            // Later than the question, so asking another of your
                            // own sessions does not wake on your own question.
                            // Addressed here or to the person, so a message to a
                            // sibling window does not either.
                            let for_us = ev.recipient_session().is_none_or(|s| s == auth.session);
                            if ev.kind() == "message"
                                && ev.sender_agent_id() == Some(target_id)
                                && ev.recipient_agent_id() == Some(auth.agent_id)
                                && ev.message_id().is_some_and(|id| id > question_id)
                                && for_us
                            {
                                break true;
                            }
                        }
                        // Lagged: events were dropped; resync from the database.
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break false,
                    }
                }
            };

            if !woke {
                // One last look: the answer may have raced the deadline.
                let answer = messaging::find_answer(
                    &self.db,
                    &auth,
                    target_id,
                    target_session.as_deref(),
                    question_id,
                )
                .await?;
                let answered = answer.is_some();
                let recipient = crate::store::presence::recipient_state(
                    &self.db,
                    &auth,
                    target_id,
                    &target_name,
                    target_session.as_deref(),
                )
                .await?;
                return Ok(Json(AskResult {
                    answered,
                    suggestion: if answered {
                        "The answer also sits unread in your inbox; read_messages will \
                         mark it read."
                            .into()
                    } else {
                        timeout_suggestion(&to, timeout, question_id, &recipient)
                    },
                    to,
                    question_message_id: question_id,
                    answer,
                    question_stored: true,
                    recipient,
                }));
            }
        }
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
