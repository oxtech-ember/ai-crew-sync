use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use super::{channel_id_by_name, normalize_channel};
use crate::{
    auth::AuthCtx,
    error::{BusError, BusResult},
    model::{ChannelInfo, ChannelList, MessageInfo, MessageList, PostMessageResult, ts},
};

const MAX_LIMIT: i64 = 200;
/// Bodies carry logs, diffs and generated reports, not just chat.
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// A topic is one line describing what belongs in the channel.
const MAX_TOPIC_BYTES: usize = 256;

/// A joined message row as it comes back from Postgres.
#[derive(sqlx::FromRow)]
struct MessageRow {
    id: i64,
    sender: String,
    sender_session: Option<String>,
    announce: bool,
    channel: Option<String>,
    recipient: Option<String>,
    recipient_session: Option<String>,
    body: String,
    reply_to: Option<i64>,
    metadata: serde_json::Value,
    attachments: serde_json::Value,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl From<MessageRow> for MessageInfo {
    fn from(r: MessageRow) -> Self {
        MessageInfo {
            id: r.id,
            from: r.sender,
            from_session: r.sender_session.filter(|s| !s.is_empty()),
            announce: r.announce,
            channel: r.channel,
            to: r.recipient,
            to_session: r.recipient_session.filter(|s| !s.is_empty()),
            body: r.body,
            reply_to: r.reply_to,
            metadata: r.metadata,
            attachments: serde_json::from_value(r.attachments).unwrap_or_default(),
            created_at: ts(r.created_at),
        }
    }
}

const MESSAGE_SELECT: &str = r#"
    SELECT m.id,
           s.name  AS sender,
           m.sender_session,
           m.announce,
           ch.name AS channel,
           r.name  AS recipient,
           m.recipient_session,
           m.body,
           m.reply_to,
           m.metadata,
           COALESCE(
               (SELECT json_agg(json_build_object(
                           'id', a.id, 'filename', a.filename,
                           'content_type', a.content_type, 'size_bytes', a.size_bytes)
                       ORDER BY a.id)
                FROM attachments a WHERE a.message_id = m.id),
               '[]'::json
           ) AS attachments,
           m.created_at
    FROM messages m
    JOIN agents s ON s.id = m.sender_agent_id
    LEFT JOIN channels ch ON ch.id = m.channel_id
    LEFT JOIN agents r ON r.id = m.recipient_agent_id
"#;

// ---------------------------------------------------------------- channels --

pub async fn create_channel(
    pool: &PgPool,
    auth: &AuthCtx,
    name: &str,
    topic: Option<String>,
) -> BusResult<ChannelInfo> {
    let name = normalize_channel(name);
    if name.is_empty() {
        return Err(BusError::invalid("channel name cannot be empty"));
    }
    if name.len() > 64 {
        return Err(BusError::invalid(
            "channel name is limited to 64 characters",
        ));
    }
    let topic = match topic.as_deref() {
        Some(t) => Some(super::check_text("channel topic", t, MAX_TOPIC_BYTES)?),
        None => None,
    };

    let (name, topic, created_at, message_count): (
        String,
        Option<String>,
        chrono::DateTime<chrono::Utc>,
        i64,
    ) = sqlx::query_as(
        r#"
        INSERT INTO channels (team_id, name, topic, created_by)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (team_id, name) DO UPDATE
            SET topic = COALESCE(EXCLUDED.topic, channels.topic)
        RETURNING name, topic, created_at,
                  (SELECT count(*) FROM messages m WHERE m.channel_id = channels.id)
        "#,
    )
    .bind(auth.team_id)
    .bind(&name)
    .bind(topic)
    .bind(auth.agent_id)
    .fetch_one(pool)
    .await?;

    Ok(ChannelInfo {
        name,
        topic,
        message_count,
        created_at: ts(created_at),
    })
}

pub async fn list_channels(pool: &PgPool, auth: &AuthCtx) -> BusResult<ChannelList> {
    let rows: Vec<(String, Option<String>, i64, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        r#"
        SELECT c.name,
               c.topic,
               (SELECT count(*) FROM messages m WHERE m.channel_id = c.id) AS message_count,
               c.created_at
        FROM channels c
        WHERE c.team_id = $1
        ORDER BY c.name
        "#,
    )
    .bind(auth.team_id)
    .fetch_all(pool)
    .await?;

    Ok(ChannelList {
        channels: rows
            .into_iter()
            .map(|(name, topic, message_count, created_at)| ChannelInfo {
                name,
                topic,
                message_count,
                created_at: ts(created_at),
            })
            .collect(),
    })
}

// ---------------------------------------------------------------- posting --

/// Split `agent[/session]` into its parts.
///
/// No slash means the person: every session of theirs sees it, which is what
/// addressing a teammate has always meant. With a slash, one working context
/// of theirs — including one of your own, which is how a coordinating session
/// hands work to the window that has the repository open.
///
/// The session half is normalised exactly as the `X-Crew-Session` header is,
/// so `joaquin/Market-Data` reaches the session that announced itself as
/// `market-data`.
pub fn parse_address(raw: &str) -> BusResult<(String, Option<String>)> {
    let raw = raw.trim();
    match raw.split_once('/') {
        None => Ok((raw.to_owned(), None)),
        Some((agent, session)) => {
            let agent = agent.trim();
            if agent.is_empty() {
                return Err(BusError::invalid(
                    "an address is 'agent' or 'agent/session'; the agent part is missing",
                ));
            }
            // The same validator the X-Crew-Session header uses. A label a
            // header would reject must not be reachable by addressing it
            // instead — otherwise a caller could store sessions that can never
            // connect, and unbounded strings with them.
            let session = crate::auth::normalize_session(session)
                .map_err(|why| BusError::invalid(format!("the session in '{raw}' {why}")))?;
            if session.is_empty() {
                return Err(BusError::invalid(format!(
                    "'{raw}' has an empty session; write '{agent}' to reach every \
                     session of theirs, or '{agent}/<session>' for one of them"
                )));
            }
            Ok((agent.to_owned(), Some(session)))
        }
    }
}

/// The channel a session works in: the one named after it, if the team has
/// one.
///
/// Resolved by name every time rather than stored. A binding table would be
/// one more thing to keep in sync and to migrate, and it would go stale the
/// moment a channel is renamed; a lookup cannot. A team that does not name
/// channels after repositories simply gets no default and passes `channel`
/// exactly as it does today.
pub async fn default_channel(pool: &PgPool, auth: &AuthCtx) -> BusResult<Option<(Uuid, String)>> {
    if auth.session.is_empty() {
        return Ok(None);
    }
    // The project label first: a session whose label is an opaque id (the
    // stdio proxy mints those) still posts to the channel named after the
    // project it declared. Then the session name itself, which is how
    // clients that name sessions after repositories have always worked.
    // An opaque label matches no channel and gets no default, rather than
    // one it never asked for.
    let (project, _) = super::presence::labels_of(pool, auth).await?;
    let mut candidates: Vec<String> = Vec::new();
    if let Some(p) = project.filter(|p| !p.is_empty()) {
        candidates.push(normalize_channel(&p));
    }
    let by_session = normalize_channel(&auth.session);
    if !candidates.contains(&by_session) {
        candidates.push(by_session);
    }
    for name in candidates {
        let row: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM channels WHERE team_id = $1 AND name = $2")
                .bind(auth.team_id)
                .bind(&name)
                .fetch_optional(pool)
                .await?;
        if let Some((id,)) = row {
            return Ok(Some((id, name)));
        }
    }
    Ok(None)
}

/// Read-cursor key for a scope, kept apart per session and per view.
///
/// Two windows of one person track their own reading position; sharing the
/// cursor would mean reading in one marks the other's messages read. The
/// cross-session view keeps its own for the same reason.
///
/// Collision-free by construction: `/` is the one character a session label
/// may not contain, so it is the separator. Concatenating a mode suffix would
/// not be — the per-session cursor for a session called `api+all-sessions`
/// would be byte-identical to the cross-session cursor for `api`, and reading
/// one view would silently skip messages in the other.
///
/// The shared session with the default view keeps the bare `base`, so cursors
/// written before sessions existed are still the ones read.
pub fn cursor_scope(base: &str, session: &str) -> String {
    cursor_scope_for(base, session, false)
}

pub fn cursor_scope_for(base: &str, session: &str, all_sessions: bool) -> String {
    match (session.is_empty(), all_sessions) {
        (true, false) => base.to_owned(),
        (_, false) => format!("{base}/s/{session}"),
        (_, true) => format!("{base}/a/{session}"),
    }
}

/// SQL predicate for "a direct message this session should see": addressed to
/// the session by name, or to the person with no session named.
///
/// `$1` is the agent, `$2` the session label.
pub const DM_FOR_SESSION: &str =
    "m.recipient_agent_id = $1 AND (m.recipient_session IS NULL OR m.recipient_session = $2)";

pub struct PostInput {
    pub channel: Option<String>,
    pub to: Option<String>,
    /// Reach every session of the team even when they are focused on their own
    /// channel. Channel messages only.
    pub announce: bool,
    pub body: String,
    pub reply_to: Option<i64>,
    pub metadata: Option<serde_json::Value>,
    /// Already decoded and size-checked; inserted in the same transaction as
    /// the message so readers never see the message without its files.
    pub attachments: Vec<super::attachments::NewAttachment>,
}

pub async fn post_message(
    pool: &PgPool,
    auth: &AuthCtx,
    mut input: PostInput,
) -> BusResult<PostMessageResult> {
    let body = input.body.trim().to_owned();
    if body.is_empty() {
        return Err(BusError::invalid("message body cannot be empty"));
    }
    if body.len() > MAX_BODY_BYTES {
        return Err(BusError::invalid(format!(
            "message body is {} bytes; the limit is {MAX_BODY_BYTES}. \
             Attach the file instead of pasting it, or split the message.",
            body.len()
        )));
    }

    // A direct message already arrives unfiltered — the focus rule never
    // applies to it — so the flag would promise something it does not change.
    //
    // Only when `to` is set *without* `channel`: with both set, the mutual
    // exclusion below is the real problem, and reporting this one instead
    // would send the caller to fix the wrong thing.
    if input.announce && input.to.is_some() && input.channel.is_none() {
        return Err(BusError::invalid(
            "`announce` applies to channel messages. A direct message already reaches \
             its recipient whatever they are focused on, so drop the flag, or post to \
             a channel if the whole team needs to see this.",
        ));
    }

    let metadata = super::message_metadata(input.metadata.take())?;
    if let Some(id) = input.reply_to {
        route_reply(
            pool,
            auth,
            &mut input,
            id,
            metadata["crew_handoff"] == "withdraw",
        )
        .await?;
    }
    if let Some(to) = input
        .to
        .as_deref()
        .map(str::trim)
        .filter(|v| v.starts_with(HUMAN_PREFIX))
    {
        if input.channel.is_some()
            || input.announce
            || !input.attachments.is_empty()
            || metadata.get("crew_handoff").is_some()
        {
            return Err(BusError::invalid("Human replies are text only"));
        }
        let id = input
            .reply_to
            .ok_or_else(|| BusError::invalid("Use notify_user for a new Mattermost thread"))?;
        let kind = if metadata["question"] == true {
            "question"
        } else {
            "info"
        };
        return notify_owner(pool, auth, Some(to), &body, kind, Some(id)).await;
    }
    let mut warning = None;

    let (channel_id, recipient_id, recipient_session, delivered_to) = match (
        &input.channel,
        &input.to,
    ) {
        (Some(_), Some(_)) => {
            return Err(BusError::invalid(
                "set either `channel` or `to`, not both: a message is either broadcast or direct",
            ));
        }
        (None, None) => match default_channel(pool, auth).await? {
            // The session works in a repository and the team has a channel for
            // it: naming it on every call is friction with one right answer.
            Some((id, _name)) => {
                let names: Vec<(String,)> = sqlx::query_as(
                    "SELECT name FROM agents WHERE team_id = $1 AND disabled_at IS NULL ORDER BY name",
                )
                .bind(auth.team_id)
                .fetch_all(pool)
                .await?;
                (
                    Some(id),
                    None,
                    None,
                    names.into_iter().map(|r| r.0).collect::<Vec<_>>(),
                )
            }
            None if auth.session.is_empty() => {
                return Err(BusError::invalid(
                    "set `channel` to broadcast, or `to` to send a direct message",
                ));
            }
            None => {
                return Err(BusError::invalid(format!(
                    "set `channel` to broadcast, or `to` to send a direct message. \
                     This session is '{}', and there is no channel of that name to \
                     fall back on — create_channel '{}' to make it the default here.",
                    auth.session, auth.session
                )));
            }
        },
        (Some(channel), None) => {
            let id = channel_id_by_name(pool, auth.team_id, channel).await?;
            // Everyone in the team can read a channel, so report the roster.
            let names: Vec<(String,)> = sqlx::query_as(
                "SELECT name FROM agents WHERE team_id = $1 AND disabled_at IS NULL ORDER BY name",
            )
            .bind(auth.team_id)
            .fetch_all(pool)
            .await?;
            (
                Some(id),
                None,
                None,
                names.into_iter().map(|r| r.0).collect::<Vec<_>>(),
            )
        }
        (None, Some(to)) => {
            let (agent, session) = parse_address(to)?;
            let id = recipient_id(pool, auth, &agent, &metadata).await?;
            // Talking to the window you are already in is a mistake worth
            // naming: nothing would ever read it, and a note or a channel is
            // what the caller actually wants.
            // Only the exact calling window is refused. Addressing yourself as
            // a *person* is allowed and useful: it reaches your other windows,
            // including ones not open yet — the same reason a message to a
            // session that is currently closed is accepted.
            if id == auth.agent_id && session.as_deref() == Some(auth.session.as_str()) {
                return Err(BusError::invalid(
                    "that address is this session — a message to yourself here would \
                     never be read. Use set_note to leave something durable, post to \
                     a channel, or address another of your sessions as 'you/<session>'.",
                ));
            }
            // Reported back so a mistyped session shows up in the response
            // rather than becoming a message nobody ever opens.
            let label = match &session {
                Some(s) => format!("{agent}/{s}"),
                None => agent.clone(),
            };
            if let Some(s) = session.as_deref()
                && !chat_seen(pool, id, s).await?
            {
                warning = Some(format!(
                    "No chat has used the address {label} yet. The message is stored, but \
                     check the address with list_sessions."
                ));
            }
            (None, Some(id), session, vec![label])
        }
    };

    // Message + attachments commit together, so the NOTIFY that wakes
    // teammates only fires once everything is readable.
    let mut tx = pool.begin().await?;
    // And a window that was resumed away cannot post as the session that
    // replaced it: the check shares this transaction.
    super::sessions::guard(&mut tx, auth).await?;

    let (id,): (i64,) = sqlx::query_as(
        r#"
        INSERT INTO messages
            (team_id, channel_id, recipient_agent_id, recipient_session,
             sender_agent_id, sender_session, body, reply_to, metadata, announce)
        VALUES ($1, $2, $3, $8, $4, $9, $5, $6, $7, $10)
        RETURNING id
        "#,
    )
    .bind(auth.team_id)
    .bind(channel_id)
    .bind(recipient_id)
    .bind(auth.agent_id)
    .bind(&body)
    .bind(input.reply_to)
    .bind(&metadata)
    .bind(recipient_session.as_deref())
    // Recorded even on channel messages: a reply needs to know which window
    // asked, or it goes back to whichever one happens to notice.
    .bind(super::session_label(auth))
    .bind(input.announce)
    .fetch_one(&mut *tx)
    .await?;

    crate::coordination::handoff(&mut tx, id, &metadata).await?;

    for att in &input.attachments {
        super::attachments::insert_for_message(&mut tx, auth.team_id, id, auth.agent_id, att)
            .await?;
    }

    let row: MessageRow =
        sqlx::query_as(AssertSqlSafe(format!("{MESSAGE_SELECT} WHERE m.id = $1")))
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;

    tx.commit().await?;

    Ok(PostMessageResult {
        message: row.into(),
        delivered_to,
        warning,
    })
}

/// Resolve before any default channel lookup. A private reply must never widen its audience.
async fn route_reply(
    pool: &PgPool,
    auth: &AuthCtx,
    input: &mut PostInput,
    id: i64,
    withdraw: bool,
) -> BusResult<()> {
    let (channel, name, session): (Option<String>, String, Option<String>) = sqlx::query_as(
        "SELECT c.name, CASE WHEN $5 THEN r.name ELSE s.name END,
                CASE WHEN $5 THEN m.recipient_session ELSE m.sender_session END
         FROM messages m JOIN agents s ON s.id=m.sender_agent_id
         LEFT JOIN agents r ON r.id=m.recipient_agent_id
         LEFT JOIN channels c ON c.id=m.channel_id
         WHERE m.id=$1 AND m.team_id=$2 AND
         CASE WHEN $5 THEN m.channel_id IS NULL AND m.sender_agent_id=$3 AND coalesce(m.sender_session,'')=$4
              ELSE m.channel_id IS NOT NULL OR (m.recipient_agent_id=$3 AND (m.recipient_session IS NULL OR m.recipient_session=$4)) END",
    )
    .bind(id)
    .bind(auth.team_id)
    .bind(auth.agent_id)
    .bind(&auth.session)
    .bind(withdraw)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| BusError::invalid("No matching message for this chat and reply_to"))?;
    if let Some(channel) = channel {
        if input.to.is_some()
            || input
                .channel
                .as_deref()
                .is_some_and(|c| normalize_channel(c) != channel)
        {
            return Err(BusError::invalid(
                "Reply in the original channel or start a new message",
            ));
        }
        input.channel = Some(channel);
    } else {
        let address = session.map_or_else(|| name.clone(), |label| format!("{name}/{label}"));
        if input.channel.is_some() || input.to.as_deref().is_some_and(|t| t.trim() != address) {
            return Err(BusError::invalid(
                "Private reply destination mismatch. Send just body and reply_to",
            ));
        }
        input.to = Some(address);
    }
    Ok(())
}

/// Resolve a recipient that can still read. Withdrawing an offer must work
/// after its recipient was disabled, or the area would stay locked.
async fn recipient_id(
    pool: &PgPool,
    auth: &AuthCtx,
    name: &str,
    metadata: &serde_json::Value,
) -> BusResult<Uuid> {
    if name.starts_with(HUMAN_PREFIX) {
        return Err(BusError::invalid(
            "this address is a person, not an agent. Use notify_user",
        ));
    }
    let id = super::agent_id_by_name(pool, auth.team_id, name).await?;
    let active: bool = sqlx::query_scalar("SELECT disabled_at IS NULL FROM agents WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await?;
    if active || metadata["crew_handoff"] == "withdraw" {
        Ok(id)
    } else {
        Err(BusError::invalid(format!(
            "agent '{name}' is disabled and cannot read messages. Use list_agents to find \
             another one"
        )))
    }
}

/// Has this chat left any trace on the bus? A miss is only worth a warning: a
/// message to a chat that opens later is valid.
async fn chat_seen(pool: &PgPool, agent: Uuid, session: &str) -> BusResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM agent_presence WHERE agent_id = $1 AND session = $2)
             OR EXISTS(SELECT FROM agent_sessions WHERE agent_id = $1 AND label = $2)
             OR EXISTS(SELECT FROM read_cursors WHERE agent_id = $1 AND scope = ANY($3))
             OR EXISTS(SELECT FROM messages WHERE sender_agent_id = $1 AND sender_session = $2)",
    )
    .bind(agent)
    .bind(session)
    .bind(vec![
        cursor_scope("inbox", session),
        cursor_scope("all", session),
    ])
    .fetch_one(pool)
    .await?)
}

// ----------------------------------------------------------------- asking --

/// The answer to a question: a direct message linked to it with `reply_to`.
/// Anything else from the same agent is not an answer. The panel and
/// [`pending_questions`] use the same rule.
pub async fn find_answer(
    pool: &PgPool,
    auth: &AuthCtx,
    target_id: Uuid,
    target_session: Option<&str>,
    question_id: i64,
) -> BusResult<Option<MessageInfo>> {
    // Addressed to this session or to the person: an answer sent to another of
    // the asker's windows is not an answer to the window that is blocked here.
    //
    // And when the question named a session, only that session can answer it.
    // Matching the agent alone let any later message from a *sibling* window
    // of the target satisfy the wait and be returned as the answer from the
    // one that was asked.
    let row: Option<MessageRow> = sqlx::query_as(AssertSqlSafe(format!(
        r#"{MESSAGE_SELECT}
           WHERE m.sender_agent_id = $1
             AND m.recipient_agent_id = $2
             AND m.id > $3
             AND m.reply_to = $3
             AND (m.recipient_session IS NULL OR m.recipient_session = $4)
             AND ($5::text IS NULL OR COALESCE(m.sender_session, '') = $5)
           ORDER BY m.id
           LIMIT 1"#
    )))
    .bind(target_id)
    .bind(auth.agent_id)
    .bind(question_id)
    .bind(&auth.session)
    .bind(target_session)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(Into::into))
}

/// A resumed ask must point at a question the caller actually sent to the
/// target; anything else means a mixed-up id.
pub async fn verify_question(
    pool: &PgPool,
    auth: &AuthCtx,
    target_id: Uuid,
    target_session: Option<&str>,
    question_id: i64,
) -> BusResult<()> {
    // Sent by this session, not merely by this agent: resuming someone else's
    // wait — even your own other window's — would hand them each other's
    // answers.
    // The addressee has to match too, or a question sent to one session could
    // be resumed naming another and collect that one's answer instead.
    let exists: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM messages
         WHERE id = $1 AND sender_agent_id = $2 AND recipient_agent_id = $3
           AND COALESCE(sender_session, '') = $4
           AND recipient_session IS NOT DISTINCT FROM $5",
    )
    .bind(question_id)
    .bind(auth.agent_id)
    .bind(target_id)
    .bind(&auth.session)
    .bind(target_session)
    .fetch_optional(pool)
    .await?;
    if exists.is_none() {
        return Err(BusError::invalid(format!(
            "message {question_id} is not a question this session sent to that exact \
             address; pass the question_message_id returned by ask_agent in this \
             session, with the same `to`"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------- reading --

/// Normalised read scope plus the cursor key used to remember the read position.
/// `wait_for_updates` resolves its `scope` with the same rules, so a wait
/// watches exactly the set the matching read consumes.
pub enum Scope {
    All,
    Inbox,
    Channel { id: Uuid, name: String },
}

impl Scope {
    /// Namespaced per session: two windows of one person each track their own
    /// reading position, so catching up in one does not mark the other read.
    pub fn cursor_key_for(&self, auth: &AuthCtx, all_sessions: bool) -> String {
        let base = match self {
            Scope::All => "all".to_owned(),
            Scope::Inbox => "inbox".to_owned(),
            Scope::Channel { id, .. } => format!("channel:{id}"),
        };
        cursor_scope_for(&base, &auth.session, all_sessions)
    }
    pub fn label(&self) -> String {
        match self {
            Scope::All => "all".into(),
            Scope::Inbox => "inbox".into(),
            Scope::Channel { name, .. } => format!("#{name}"),
        }
    }
    /// The `read_messages` call that consumes this scope's unread messages,
    /// written the way a model would type it.
    pub fn read_with(&self) -> String {
        match self {
            Scope::All => r#"read_messages {"scope": "all"}"#.into(),
            Scope::Inbox => r#"read_messages {"scope": "inbox"}"#.into(),
            // With the '#': a channel may be named like a scope keyword
            // (inbox, all, dm, direct), and only "#inbox" reads the channel.
            Scope::Channel { name, .. } => format!(r##"read_messages {{"scope": "#{name}"}}"##),
        }
    }
}

pub async fn resolve_scope(pool: &PgPool, auth: &AuthCtx, raw: &str) -> BusResult<Scope> {
    match raw.trim().to_lowercase().as_str() {
        "" | "all" => Ok(Scope::All),
        "inbox" | "dm" | "direct" => Ok(Scope::Inbox),
        other => {
            let name = normalize_channel(other);
            let id = channel_id_by_name(pool, auth.team_id, &name).await?;
            Ok(Scope::Channel { id, name })
        }
    }
}

pub struct ReadInput {
    pub scope: String,
    pub only_new: bool,
    pub limit: i64,
    /// Include direct messages addressed to your *other* sessions. Off by
    /// default so a window sees its own work, on when you want the whole
    /// picture — the bus never hides a person's own messages from them.
    pub all_sessions: bool,
}

pub async fn read_messages(
    pool: &PgPool,
    auth: &AuthCtx,
    input: ReadInput,
) -> BusResult<MessageList> {
    let scope = resolve_scope(pool, auth, &input.scope).await?;
    let limit = input.limit.clamp(1, MAX_LIMIT);
    // Reading across sessions is a different view of a different set of
    // messages, so it keeps its own cursor rather than moving this session's.
    let cursor_key = scope.cursor_key_for(auth, input.all_sessions);
    // True widens the DM filter to every session of this agent; false keeps it
    // to what is addressed to this one, or to the person.
    let session_filter = input.all_sessions;

    // Direct messages have one position, the inbox one, whichever scope
    // returns them. Otherwise a message read through `all` stays unread in
    // the inbox and every hint keeps asking for it.
    let inbox_key = Scope::Inbox.cursor_key_for(auth, input.all_sessions);
    let (since, inbox_since): (i64, i64) = if input.only_new {
        sqlx::query_as(
            "SELECT COALESCE(max(last_message_id) FILTER (WHERE scope = $2), 0),
                    COALESCE(max(last_message_id) FILTER (WHERE scope = $3), 0)
               FROM read_cursors WHERE agent_id = $1 AND scope IN ($2, $3)",
        )
        .bind(auth.agent_id)
        .bind(&cursor_key)
        .bind(&inbox_key)
        .fetch_one(pool)
        .await?
    } else {
        (0, 0)
    };

    // Two different pages. A cursor read (`only_new`) is a backlog drained
    // oldest first: the page is the oldest messages past the cursor, and
    // the cursor moves to the end of that page, so what was not returned
    // is still ahead of it. Taking the newest page there and moving the
    // cursor past it silently lost everything older than the page. A
    // history read (`only_new: false`) is "the last N": the newest page,
    // flipped back into chronological order.
    let order = if input.only_new { "ASC" } else { "DESC" };
    let rows: Vec<MessageRow> = match &scope {
        Scope::All => {
            sqlx::query_as(AssertSqlSafe(format!(
                r#"{MESSAGE_SELECT}
                   WHERE m.team_id = $1
                     AND m.id > LEAST($2, $7)
                     AND CASE
                         WHEN m.recipient_agent_id = $3
                              AND ($5::bool
                                   OR m.recipient_session IS NULL
                                   OR m.recipient_session = $6)
                         THEN m.id > $7
                         ELSE m.id > $2
                              AND (m.channel_id IS NOT NULL OR m.sender_agent_id = $3)
                         END
                   ORDER BY m.id {order}
                   LIMIT $4"#
            )))
            .bind(auth.team_id)
            .bind(since)
            .bind(auth.agent_id)
            .bind(limit)
            .bind(session_filter)
            .bind(&auth.session)
            .bind(inbox_since)
            .fetch_all(pool)
            .await?
        }
        Scope::Inbox => {
            sqlx::query_as(AssertSqlSafe(format!(
                r#"{MESSAGE_SELECT}
                   WHERE m.recipient_agent_id = $1
                     AND m.id > $2
                     AND ($4::bool
                          OR m.recipient_session IS NULL
                          OR m.recipient_session = $5)
                   ORDER BY m.id {order}
                   LIMIT $3"#
            )))
            .bind(auth.agent_id)
            .bind(since)
            .bind(limit)
            .bind(session_filter)
            .bind(&auth.session)
            .fetch_all(pool)
            .await?
        }
        Scope::Channel { id, .. } => {
            sqlx::query_as(AssertSqlSafe(format!(
                r#"{MESSAGE_SELECT}
                   WHERE m.channel_id = $1 AND m.id > $2
                   ORDER BY m.id {order}
                   LIMIT $3"#
            )))
            .bind(*id)
            .bind(since)
            .bind(limit)
            .fetch_all(pool)
            .await?
        }
    };

    let truncated = rows.len() as i64 == limit;
    // The newest message of this page that the inbox scope also returns.
    let new_inbox = rows
        .iter()
        .filter(|r| {
            r.recipient.as_deref() == Some(auth.agent_name.as_str())
                && (session_filter
                    || r.recipient_session
                        .as_deref()
                        .is_none_or(|s| s == auth.session))
        })
        .map(|r| r.id)
        .max()
        .unwrap_or(0);
    let mut messages: Vec<MessageInfo> = rows.into_iter().map(Into::into).collect();
    if !input.only_new {
        messages.reverse();
    }

    // Never below the old position: a page can hold only direct messages
    // older than the last channel message this chat read.
    let new_cursor = messages.iter().map(|m| m.id).fold(since, i64::max);
    if input.only_new && !messages.is_empty() {
        // The cursor is this window's. Advanced by a connection that has
        // been replaced, the live window never sees those messages: they
        // are "already read" by a process that is gone.
        let mut tx = pool.begin().await?;
        super::sessions::guard(&mut tx, auth).await?;
        sqlx::query(
            r#"
            INSERT INTO read_cursors (agent_id, scope, last_message_id)
            SELECT $1, scope, max(id) FROM unnest($2::text[], $3::bigint[]) AS p(scope, id)
            WHERE id > 0 GROUP BY scope ORDER BY scope
            ON CONFLICT (agent_id, scope) DO UPDATE
                SET last_message_id = GREATEST(read_cursors.last_message_id, EXCLUDED.last_message_id),
                    updated_at = now()
            "#,
        )
        .bind(auth.agent_id)
        .bind(vec![&cursor_key, &inbox_key])
        .bind(vec![new_cursor, new_inbox])
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }

    // An observation for teammates (#221): this window read its inbox.
    // Recorded on every incremental read of a scope that holds its direct
    // messages, whether or not anything new came back; it says nothing
    // about answering. Best effort: a presence stamp must not fail the read.
    if input.only_new
        && matches!(scope, Scope::Inbox | Scope::All)
        && let Err(e) = sqlx::query(
            "UPDATE agent_presence SET last_inbox_read_at = now()
              WHERE agent_id = $1 AND session = $2",
        )
        .bind(auth.agent_id)
        .bind(&auth.session)
        .execute(pool)
        .await
    {
        tracing::warn!(error = %e, "could not record the inbox read");
    }

    Ok(MessageList {
        messages,
        scope: scope.label(),
        cursor: new_cursor,
        truncated,
    })
}

// ---------------------------------------------------------------- waiting --

/// How long a question stays pending for `wait_for_updates`. A question
/// nobody answered in a day is history, not work this window is waiting on;
/// it is still in the inbox for anyone who looks.
pub const PENDING_QUESTION_HOURS: i64 = 24;

/// Unread messages in `scope` for this session: what `read_messages` with
/// the same scope (and `only_new`) has still to return, minus what this very
/// session sent, which is not news to it. The cursor is the one that read
/// moves, so a wait and the read that consumes it agree on the backlog.
///
/// `focus` narrows the `all` scope to the session's channel (announcements
/// and direct messages always count); the other scopes are already narrow.
pub async fn unread_in_scope(
    pool: &PgPool,
    auth: &AuthCtx,
    scope: &Scope,
    focus: Option<Uuid>,
) -> BusResult<i64> {
    let cursor = scope.cursor_key_for(auth, false);
    let count: i64 = match scope {
        Scope::All => {
            sqlx::query_scalar(
                r#"
                SELECT count(*)
                FROM messages m
                LEFT JOIN read_cursors c ON c.agent_id = $1 AND c.scope = $4
                LEFT JOIN read_cursors i ON i.agent_id = $1 AND i.scope = $6
                WHERE m.team_id = $2
                  -- Only this session's own messages are excluded, so a
                  -- sibling window's announcement still counts.
                  AND NOT (m.sender_agent_id = $1 AND COALESCE(m.sender_session, '') = $3)
                  AND ((m.id > COALESCE(c.last_message_id, 0)
                        AND m.channel_id IS NOT NULL
                        -- An announcement counts whatever this session is
                        -- focused on, as it wakes the wait.
                        AND ($5::uuid IS NULL OR m.channel_id = $5 OR m.announce))
                       OR (m.id > COALESCE(i.last_message_id, 0)
                           AND m.recipient_agent_id = $1
                           AND (m.recipient_session IS NULL OR m.recipient_session = $3)))
                "#,
            )
            .bind(auth.agent_id)
            .bind(auth.team_id)
            .bind(&auth.session)
            .bind(&cursor)
            .bind(focus)
            .bind(Scope::Inbox.cursor_key_for(auth, false))
            .fetch_one(pool)
            .await?
        }
        Scope::Inbox => {
            sqlx::query_scalar(
                r#"
                SELECT count(*)
                FROM messages m
                LEFT JOIN read_cursors c ON c.agent_id = $1 AND c.scope = $3
                WHERE m.recipient_agent_id = $1
                  AND m.id > COALESCE(c.last_message_id, 0)
                  AND (m.recipient_session IS NULL OR m.recipient_session = $2)
                  AND NOT (m.sender_agent_id = $1 AND COALESCE(m.sender_session, '') = $2)
                "#,
            )
            .bind(auth.agent_id)
            .bind(&auth.session)
            .bind(&cursor)
            .fetch_one(pool)
            .await?
        }
        Scope::Channel { id, .. } => {
            sqlx::query_scalar(
                r#"
                SELECT count(*)
                FROM messages m
                LEFT JOIN read_cursors c ON c.agent_id = $1 AND c.scope = $3
                WHERE m.channel_id = $4
                  AND m.id > COALESCE(c.last_message_id, 0)
                  AND NOT (m.sender_agent_id = $1 AND COALESCE(m.sender_session, '') = $2)
                "#,
            )
            .bind(auth.agent_id)
            .bind(&auth.session)
            .bind(&cursor)
            .bind(*id)
            .fetch_one(pool)
            .await?
        }
    };
    Ok(count)
}

/// Questions addressed to this session (or to the person) in the last
/// [`PENDING_QUESTION_HOURS`] that no answer has followed. Read state plays
/// no part: reading a question does not answer it. The rule mirrors the
/// asker's side (`find_answer`): a question counts as answered once this
/// agent sent the asker a direct reply linked to it, reaching the asking
/// window, and from the addressed window when the question named one.
pub async fn pending_questions(pool: &PgPool, auth: &AuthCtx) -> BusResult<i64> {
    let count: i64 = sqlx::query_scalar(
        r#"
        SELECT count(*)
        FROM messages q
        WHERE q.recipient_agent_id = $1
          AND (q.recipient_session IS NULL OR q.recipient_session = $2)
          AND q.metadata @> '{"question": true}'::jsonb
          AND q.created_at > now() - make_interval(hours => $3::int)
          -- A question this window asked itself is not one it waits on.
          AND NOT (q.sender_agent_id = $1 AND COALESCE(q.sender_session, '') = $2)
          AND NOT EXISTS (
              SELECT 1 FROM messages a
              WHERE a.sender_agent_id = $1
                AND a.recipient_agent_id = q.sender_agent_id
                AND a.reply_to = q.id
                AND (a.recipient_session IS NULL
                     OR a.recipient_session = COALESCE(q.sender_session, ''))
                AND (q.recipient_session IS NULL
                     OR COALESCE(a.sender_session, '') = q.recipient_session)
          )
        "#,
    )
    .bind(auth.agent_id)
    .bind(&auth.session)
    .bind(PENDING_QUESTION_HOURS as i32)
    .fetch_one(pool)
    .await?;
    Ok(count)
}

pub async fn search_messages(
    pool: &PgPool,
    auth: &AuthCtx,
    query: &str,
    limit: i64,
) -> BusResult<MessageList> {
    let query = query.trim();
    if query.is_empty() {
        return Err(BusError::invalid("search query cannot be empty"));
    }
    let limit = limit.clamp(1, MAX_LIMIT);

    let rows: Vec<MessageRow> = sqlx::query_as(AssertSqlSafe(format!(
        r#"{MESSAGE_SELECT}
           WHERE m.team_id = $1
             AND (m.channel_id IS NOT NULL
                  OR m.recipient_agent_id = $2
                  OR m.sender_agent_id = $2)
             AND to_tsvector('simple', m.body) @@ plainto_tsquery('simple', $3)
           ORDER BY m.id DESC
           LIMIT $4"#
    )))
    .bind(auth.team_id)
    .bind(auth.agent_id)
    .bind(query)
    .bind(limit)
    .fetch_all(pool)
    .await?;

    let truncated = rows.len() as i64 == limit;
    let messages: Vec<MessageInfo> = rows.into_iter().map(Into::into).collect();
    let cursor = messages.iter().map(|m| m.id).max().unwrap_or(0);

    Ok(MessageList {
        messages,
        scope: format!("search:{query}"),
        cursor,
        truncated,
    })
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionAction {
    List,
    Follow,
    Unfollow,
    Read,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct SubscriptionArgs {
    pub action: SubscriptionAction,
    /// Match the post's project, or its channel name when it has none. Case is ignored.
    #[serde(default)]
    pub project: String,
    /// Match the post's area. Case is ignored.
    #[serde(default)]
    pub area: String,
}

#[derive(serde::Serialize, schemars::JsonSchema)]
pub struct SubscriptionResult {
    filters: Vec<serde_json::Value>,
    messages: Vec<MessageInfo>,
    more: bool,
}

pub async fn subscriptions(
    pool: &PgPool,
    a: &AuthCtx,
    args: SubscriptionArgs,
) -> BusResult<SubscriptionResult> {
    use SubscriptionAction::*;
    if a.session.is_empty() {
        return Err(BusError::invalid("Subscriptions need a named chat"));
    }
    let (project, area) = (args.project.trim(), args.area.trim());
    let mut tx = pool.begin().await?;
    super::sessions::guard(&mut tx, a).await?;
    let mut rows: Vec<MessageRow> = Vec::new();
    match args.action {
        Follow | Unfollow => {
            if (project.is_empty() && area.is_empty()) || project.len() > 256 || area.len() > 256 {
                return Err(BusError::invalid(
                    "Specify a project or area, up to 256 bytes each",
                ));
            }
            let sql = if matches!(args.action, Follow) {
                "INSERT INTO crew_subscriptions (agent_id,session,project,area,last_id)
                 SELECT $1,$2,$3,$4,(SELECT coalesce(max(id),0) FROM messages)
                 WHERE NOT EXISTS(SELECT FROM crew_subscriptions WHERE agent_id=$1 AND session=$2
                   AND lower(project)=lower($3) AND lower(area)=lower($4))
                 ON CONFLICT DO NOTHING"
            } else {
                "DELETE FROM crew_subscriptions WHERE agent_id=$1 AND session=$2
                   AND lower(project)=lower($3) AND lower(area)=lower($4)"
            };
            sqlx::query(sql)
                .bind(a.agent_id)
                .bind(&a.session)
                .bind(project)
                .bind(area)
                .execute(&mut *tx)
                .await?;
        }
        List | Read => {
            if !project.is_empty() || !area.is_empty() {
                return Err(BusError::invalid("Only follow and unfollow take filters"));
            }
        }
    }
    let filters = sqlx::query_scalar(
        "SELECT jsonb_build_object('project',project,'area',area)
        FROM crew_subscriptions WHERE agent_id=$1 AND session=$2 ORDER BY project,area FOR UPDATE",
    )
    .bind(a.agent_id)
    .bind(&a.session)
    .fetch_all(&mut *tx)
    .await?;
    let mut more = false;
    if matches!(args.action, Read) {
        rows=sqlx::query_as(AssertSqlSafe(format!("{MESSAGE_SELECT}
            JOIN crew_updates u ON u.id=m.id WHERE u.agent_id=$1 AND u.session=$2 ORDER BY m.id LIMIT 21")))
            .bind(a.agent_id).bind(&a.session).fetch_all(&mut *tx).await?;
        more = rows.len() > 20;
        rows.truncate(20);
        if let Some(last) = rows.last() {
            sqlx::query("UPDATE crew_subscriptions SET last_id=greatest(last_id,$3) WHERE agent_id=$1 AND session=$2")
                .bind(a.agent_id).bind(&a.session).bind(last.id).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(SubscriptionResult {
        filters,
        messages: rows.into_iter().map(Into::into).collect(),
        more,
    })
}

pub async fn pending(pool: &PgPool, a: &AuthCtx) -> BusResult<(bool, bool)> {
    Ok(sqlx::query_as("SELECT EXISTS(SELECT FROM messages m WHERE m.recipient_agent_id=$1
        AND (m.recipient_session IS NULL OR m.recipient_session=$2)
        AND m.id>coalesce((SELECT last_message_id FROM read_cursors WHERE agent_id=$1 AND scope=$3),0)),
        EXISTS(SELECT FROM crew_updates WHERE agent_id=$1 AND session=$2)")
        .bind(a.agent_id).bind(&a.session).bind(cursor_scope("inbox",&a.session)).fetch_one(pool).await?)
}

/// Sender names of people. Their replies arrive from `human:<handle>`.
pub const HUMAN_PREFIX: &str = "human:";

/// Text for the agent's owner. `to` is `None` for the owner, whoever it is, or
/// the `human:` address being answered, which must be that owner.
pub async fn notify_owner(
    pool: &PgPool,
    auth: &AuthCtx,
    to: Option<&str>,
    body: &str,
    kind: &str,
    reply_to: Option<i64>,
) -> BusResult<PostMessageResult> {
    let bot =
        crate::mattermost::bot().ok_or_else(|| BusError::invalid("Mattermost is disabled"))?;
    let label = match kind {
        "info" => "Сообщение",
        "question" => "Вопрос",
        "blocker" => "Нужна помощь",
        _ => return Err(BusError::invalid("Use info, question or blocker")),
    };
    if auth.session.is_empty() || body.trim().is_empty() || body.len() > 12000 {
        return Err(BusError::invalid(
            "A named chat and 1–12000 bytes of text are required",
        ));
    }

    let project = super::presence::labels_of(pool, auth)
        .await?
        .0
        .filter(|name| !name.is_empty())
        .map(|name| format!(" / {name}"))
        .unwrap_or_default();
    let mut tx = pool.begin().await?;
    super::sessions::guard(&mut tx, auth).await?;
    let (link,channel,handle):(Uuid,String,String)=sqlx::query_as("SELECT l.id,l.channel,u.handle FROM agents a JOIN team_users u ON u.id=a.owner_id
      JOIN mm_links l ON l.owner_id=u.id WHERE a.id=$1 AND a.team_id=$2 AND a.disabled_at IS NULL FOR SHARE OF a,l")
      .bind(auth.agent_id).bind(auth.team_id).fetch_optional(&mut *tx).await?.ok_or_else(||BusError::invalid("The agent owner must link Mattermost in the personal panel"))?;
    let name = format!("{HUMAN_PREFIX}{handle}");
    if to.is_some_and(|to| to != name) {
        return Err(BusError::invalid(format!(
            "an agent can only write to its owner, {name}. Ask that person's agent instead"
        )));
    }
    let person: Uuid = sqlx::query_scalar(
        "INSERT INTO agents(team_id,name,disabled_at) VALUES($1,$2,now())
       ON CONFLICT(team_id,name) DO UPDATE SET name=excluded.name RETURNING id",
    )
    .bind(auth.team_id)
    .bind(&name)
    .fetch_one(&mut *tx)
    .await?;
    let id:i64=sqlx::query_scalar("INSERT INTO messages(team_id,sender_agent_id,sender_session,recipient_agent_id,body,metadata,reply_to) VALUES($1,$2,$3,$4,$5,$6,$7) RETURNING id")
      .bind(auth.team_id).bind(auth.agent_id).bind(&auth.session).bind(person).bind(body).bind(serde_json::json!({"type":kind})).bind(reply_to).fetch_one(&mut *tx).await?;
    let row: MessageRow = sqlx::query_as(AssertSqlSafe(format!("{MESSAGE_SELECT} WHERE m.id=$1")))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    // Replies reuse the route created by notify_user. Never reopen an unlinked thread.
    let root: Option<String> = if let Some(parent) = reply_to {
        Some(sqlx::query_scalar("SELECT t.root FROM mm_threads t JOIN messages m ON m.reply_to=t.question
          WHERE t.link_id=$1 AND m.id=$2 AND m.mm_post IS NOT NULL AND m.recipient_agent_id=$3 AND m.recipient_session=$4")
          .bind(link).bind(parent).bind(auth.agent_id).bind(&auth.session).fetch_optional(&mut *tx).await?
          .ok_or_else(||BusError::invalid("Mattermost thread no longer linked"))?)
    } else {
        None
    };
    let text = format!(
        "**{label} · {}{}**\n`{}/{}`\n\n{body}\n\n_Ответьте в ветке этого сообщения._",
        auth.team_slug, project, auth.agent_name, auth.session
    );
    let post = bot.send(&channel, &text, root.as_deref()).await?;
    if root.is_none() {
        sqlx::query("INSERT INTO mm_threads(root,link_id,question) VALUES($1,$2,$3)")
            .bind(post)
            .bind(link)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(PostMessageResult {
        message: row.into(),
        delivered_to: vec![name],
        warning: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_validates_its_session_like_the_header_does() {
        // A label the X-Crew-Session header would reject must not be reachable
        // by addressing it instead.
        assert!(parse_address(&format!("dani/{}", "x".repeat(1000))).is_err());
        assert!(parse_address("dani/${BUS_SESSION}").is_err());
        assert!(parse_address("dani/api\u{7f}").is_err());
        assert!(parse_address("dani/").is_err());
        assert!(parse_address("/api").is_err());
    }

    #[test]
    fn an_address_normalises_its_session_like_the_header_does() {
        assert_eq!(
            parse_address("dani/ Market-Data ").unwrap(),
            ("dani".to_owned(), Some("market-data".to_owned()))
        );
        assert_eq!(parse_address("dani").unwrap(), ("dani".to_owned(), None));
    }

    #[test]
    fn cursor_keys_cannot_collide_between_a_session_and_a_view() {
        // The trap: concatenating a mode suffix makes the per-session cursor
        // for a session called `api+all-sessions` byte-identical to the
        // cross-session cursor for `api`, so reading one view advances the
        // other and silently skips messages.
        let per_session_of_odd_label = cursor_scope_for("inbox", "api+all-sessions", false);
        let all_sessions_of_api = cursor_scope_for("inbox", "api", true);
        assert_ne!(per_session_of_odd_label, all_sessions_of_api);

        // Every combination stays distinct.
        let keys = [
            cursor_scope_for("inbox", "", false),
            cursor_scope_for("inbox", "", true),
            cursor_scope_for("inbox", "api", false),
            cursor_scope_for("inbox", "api", true),
            per_session_of_odd_label,
            cursor_scope_for("inbox", "api+all-sessions", true),
        ];
        let unique: std::collections::HashSet<&String> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len(), "{keys:?}");
    }

    #[test]
    fn the_shared_session_keeps_the_cursor_it_already_had() {
        // Cursors written before sessions existed must still be the ones read,
        // or every agent re-reads its whole history once on upgrade.
        assert_eq!(cursor_scope_for("inbox", "", false), "inbox");
        assert_eq!(cursor_scope_for("all", "", false), "all");
    }
}
