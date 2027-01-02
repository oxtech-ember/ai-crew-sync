use std::time::Duration;

use rmcp::{
    ErrorData, Json, handler::server::wrapper::Parameters, service::RequestContext, tool,
    tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

use super::{Bus, auth_of};
use crate::{
    auth::AuthCtx,
    events::BusEvent,
    model::{WaitEvent, WaitResult},
    store::messaging::{self, Scope},
};

const DEFAULT_TIMEOUT_SECS: i64 = 25;
const MAX_TIMEOUT_SECS: i64 = 55;

/// What a wait can be narrowed to. An enum, so that a kind that does not exist
/// is refused instead of waiting for something that never comes.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WaitKind {
    Message,
    Task,
    Lock,
    Note,
}

impl WaitKind {
    fn name(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Task => "task",
            Self::Lock => "lock",
            Self::Note => "note",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitArgs {
    /// Wait only for the reply to your direct question. Use message.id from post_message.
    pub question_id: Option<i64>,
    /// Seconds to wait, 5-55 (default 25). Up to 1800 through `ai-crew-sync mcp proxy`.
    #[serde(default)]
    pub timeout_seconds: Option<i64>,
    /// Event kinds to wake on. Omit for all.
    #[serde(default)]
    pub kinds: Option<Vec<WaitKind>>,
    /// Wake on every channel, not only this chat's default channel.
    #[serde(default)]
    pub all_channels: bool,
    /// resume_from of your previous wait. Reports task, lock and note changes made since then.
    /// Omit on a first wait.
    #[serde(default)]
    pub since: Option<String>,
    /// Messages to wait for, with the same values as read_messages: inbox, a channel name or
    /// all (default). It does not narrow tasks, locks and notes. Use kinds for those.
    #[serde(default)]
    pub scope: Option<String>,
    /// Also wake on posts that match this chat's subscriptions.
    #[serde(default)]
    pub subscriptions: bool,
}

async fn unread_dms(pool: &PgPool, auth: &AuthCtx) -> Result<i64, sqlx::Error> {
    // This session's inbox: what is addressed to it by name, plus what is
    // addressed to the person. Another window's mail is not this window's
    // backlog, and each keeps its own cursor.
    sqlx::query_scalar(
        r#"
        SELECT count(*)
        FROM messages m
        LEFT JOIN read_cursors c ON c.agent_id = $1 AND c.scope = $3
        WHERE m.recipient_agent_id = $1
          AND m.id > COALESCE(c.last_message_id, 0)
          AND (m.recipient_session IS NULL OR m.recipient_session = $2)
        "#,
    )
    .bind(auth.agent_id)
    .bind(&auth.session)
    .bind(crate::store::messaging::cursor_scope(
        "inbox",
        &auth.session,
    ))
    .fetch_one(pool)
    .await
}

/// Does this message event belong to the scope the wait watches? The same
/// sets `read_messages` reads, so what wakes the wait is what the matching
/// read returns.
fn in_scope(event: &BusEvent, scope: &Scope, focus: Option<Uuid>, auth: &AuthCtx) -> bool {
    match scope {
        // A direct message counts only when it is for this window: the
        // same rule as the backlog count and the inbox read.
        Scope::All => {
            (!event.is_direct_message() || for_this_window(event, auth)) && in_focus(event, focus)
        }
        Scope::Inbox => event.is_direct_message() && for_this_window(event, auth),
        Scope::Channel { id, .. } => event.channel_id() == Some(*id),
    }
}

/// A direct message addressed to this window, or to the person. `visible_to`
/// also lets through every message this agent *sent*, so a message between
/// two other windows of yours (general to web) would otherwise wake a third
/// window's inbox wait that has nothing to read (#226 review).
fn for_this_window(event: &BusEvent, auth: &AuthCtx) -> bool {
    event.recipient_agent_id() == Some(auth.agent_id)
        && event
            .recipient_session()
            .is_none_or(|addressed| addressed == auth.session)
}

/// Is this event inside the session's channel focus?
///
/// Only channel messages are filtered: a direct message, a task, a lock or a
/// note is not tied to a channel, and silencing those would hide work rather
/// than noise.
fn in_focus(event: &BusEvent, focus: Option<Uuid>) -> bool {
    // An announcement is the sender saying "this one is for everyone, even if
    // you are concentrating". Filtering it by channel would silence exactly
    // the message the flag exists to deliver.
    if event.is_announcement() {
        return true;
    }
    match (focus, event.channel_id()) {
        (Some(channel), Some(posted_in)) => channel == posted_in,
        _ => true,
    }
}

/// Turn a raw bus event into a one-line summary, resolving ids to names.
async fn describe(pool: &PgPool, event: &BusEvent) -> Option<WaitEvent> {
    match event.kind() {
        "message" => {
            let id = event.message_id()?;
            let row: (String, Option<String>, Option<String>, String) =
                sqlx::query_as::<_, (String, Option<String>, Option<String>, String)>(
                    r#"
                    SELECT s.name, ch.name, r.name, left(m.body, 200)
                    FROM messages m
                    JOIN agents s ON s.id = m.sender_agent_id
                    LEFT JOIN channels ch ON ch.id = m.channel_id
                    LEFT JOIN agents r ON r.id = m.recipient_agent_id
                    WHERE m.id = $1
                    "#,
                )
                .bind(id)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten()?;
            let (sender, channel, recipient, body) = row;
            let target = channel
                .map(|c| format!("#{c}"))
                .or(recipient.map(|r| format!("@{r}")))
                .unwrap_or_default();
            Some(WaitEvent {
                kind: "message".into(),
                summary: format!("{sender} → {target}: {body}"),
            })
        }
        "task" => {
            let key = event.0.get("key").and_then(|v| v.as_str())?;
            let status = event
                .0
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let holder = match event.0.get("claimed_by").and_then(|v| v.as_str()) {
                Some(uuid) => {
                    sqlx::query_scalar::<_, String>("SELECT name FROM agents WHERE id = $1::uuid")
                        .bind(uuid)
                        .fetch_optional(pool)
                        .await
                        .ok()
                        .flatten()
                        .map(|n| format!(" by {n}"))
                        .unwrap_or_default()
                }
                None => String::new(),
            };
            Some(WaitEvent {
                kind: "task".into(),
                summary: format!("task '{key}' is now {status}{holder}"),
            })
        }
        "lock" => {
            let name = event.0.get("name").and_then(|v| v.as_str())?;
            let what = event
                .0
                .get("event")
                .and_then(|v| v.as_str())
                .unwrap_or("changed");
            Some(WaitEvent {
                kind: "lock".into(),
                summary: format!("lock '{name}' {what}"),
            })
        }
        "note" => {
            let scope = event
                .0
                .get("scope")
                .and_then(|v| v.as_str())
                .unwrap_or("global");
            let key = event.0.get("key").and_then(|v| v.as_str())?;
            Some(WaitEvent {
                kind: "note".into(),
                summary: format!("note {scope}/{key} was updated"),
            })
        }
        _ => None,
    }
}

fn suggestion_for(events: &[WaitEvent], unread: i64, in_scope: i64, read_with: &str) -> String {
    if events.iter().any(|e| e.kind == "subscription") {
        "Fetch new posts with subscriptions(action=read).".into()
    } else if events.iter().any(|e| e.kind == "message") || in_scope > 0 {
        format!("Call {read_with} to fetch the new messages.")
    } else if unread > 0 {
        "Call read_messages {\"scope\": \"inbox\"} to fetch your unread direct messages.".into()
    } else if events.iter().any(|e| e.kind == "task") {
        "Call list_tasks (or get_task) to see what changed.".into()
    } else if events.iter().any(|e| e.kind == "lock") {
        "Call list_locks (or retry acquire_lock) now.".into()
    } else if events.iter().any(|e| e.kind == "note") {
        "Call get_note to read the updated note.".into()
    } else {
        "Nothing happened. Every further wait costs you a model turn: do other work, \
         or end your turn if there is none, rather than waiting again in a loop. If you \
         must keep watching, wait once with a long timeout_seconds (up to 1800 through \
         ai-crew-sync mcp proxy)."
            .into()
    }
}

/// Longest `since` accepted: a snapshot of a busy server is a few hundred
/// bytes; anything longer is not one this bus returned.
const MAX_SINCE_LEN: usize = 4096;
/// Task, lock and note events described in one answer; the rest are
/// summarised so nothing is skipped silently.
const REPLAY_LIMIT: i64 = 50;

/// What the log holds for a caller between two positions.
struct Replay {
    /// The snapshot this read used: the next position.
    position: String,
    /// Up to REPLAY_LIMIT events, oldest first.
    events: Vec<BusEvent>,
    /// How many there were in all.
    total: i64,
}

/// Task, lock and note events of the caller's team, of the wanted kinds,
/// written by transactions `since` could not see and visible now. One
/// statement, so the events and the returned snapshot agree exactly: a
/// transaction still running is neither reported nor skipped, it is simply
/// still invisible in the returned position and comes back next time. With
/// no `since`, only the position is read.
async fn replay(
    pool: &PgPool,
    auth: &AuthCtx,
    since: Option<&str>,
    kinds: Option<&[String]>,
) -> Result<Replay, ErrorData> {
    let row: (String, i64, serde_json::Value) = sqlx::query_as(
        r#"
        WITH ev AS (
            SELECT e.id, e.payload
            FROM bus_event_log e
            WHERE $2::pg_snapshot IS NOT NULL
              AND e.team_id = $1
              AND NOT pg_visible_in_snapshot(e.tx, $2::pg_snapshot)
              AND ($3::text[] IS NULL OR e.payload ->> 'kind' = ANY($3))
        )
        SELECT pg_current_snapshot()::text,
               (SELECT count(*) FROM ev),
               COALESCE((SELECT json_agg(payload ORDER BY id)
                           FROM (SELECT id, payload FROM ev ORDER BY id LIMIT $4) first),
                        '[]'::json)
        "#,
    )
    .bind(auth.team_id)
    .bind(since)
    .bind(kinds)
    .bind(REPLAY_LIMIT)
    .fetch_one(pool)
    .await
    .map_err(|e| {
        if let sqlx::Error::Database(db) = &e
            && db.code().is_some_and(|c| c.starts_with("22"))
        {
            return ErrorData::invalid_params(
                "since is not a resume_from this bus returned. Pass resume_from from the \
                 previous wait_for_updates exactly, or omit since to start fresh.",
                None,
            );
        }
        tracing::error!(error = %e, "event replay failed");
        ErrorData::internal_error("database error", None)
    })?;
    let (position, total, payloads) = row;
    let events = payloads
        .as_array()
        .map(|a| a.iter().cloned().map(BusEvent).collect())
        .unwrap_or_default();
    Ok(Replay {
        position,
        events,
        total,
    })
}

/// Say how many logged changes were left out of the answer, and how to
/// re-sync, rather than drop them.
fn push_overflow(events: &mut Vec<WaitEvent>, replay: &Replay) {
    let shown = replay.events.len() as i64;
    if replay.total > shown {
        events.push(WaitEvent {
            kind: "backlog".into(),
            summary: format!(
                "{} more task, lock or note change(s) since your last wait; call list_tasks, \
                 list_locks or list_notes to see the current state",
                replay.total - shown
            ),
        });
    }
}

#[tool_router(router = events_router, vis = "pub")]
impl Bus {
    #[tool(
        description = "Wait once for new events or pass question_id to get a linked answer, even if it already arrived. Repeat with the same ID to wait longer without sending again. For direct messages use scope=inbox and kinds=[\"message\"], then call read_messages. Add subscriptions=true for followed posts. Do not call it in a loop: each call costs a turn."
    )]
    async fn wait_for_updates(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<WaitArgs>,
    ) -> Result<Json<WaitResult>, ErrorData> {
        let auth = auth_of(&ctx)?;
        let timeout = args
            .timeout_seconds
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .clamp(5, MAX_TIMEOUT_SECS);
        if let Some(id) = args.question_id {
            if args.kinds.is_some()
                || args.scope.is_some()
                || args.subscriptions
                || args.all_channels
                || args.since.is_some()
            {
                return Err(crate::error::BusError::invalid(
                    "Use question_id with timeout_seconds only",
                )
                .into());
            }
            return self.wait_for_answer(&auth, id, timeout).await;
        }
        let kind_filter: Option<Vec<String>> = args
            .kinds
            .map(|ks| ks.into_iter().map(|k| k.name().to_owned()).collect());
        let wants = |kind: &str| {
            kind_filter
                .as_ref()
                .map(|ks| ks.iter().any(|k| k == kind))
                .unwrap_or(true)
        };

        // The channel this session works in, when it has one and the caller
        // has not asked for the whole team. A window working on market-data
        // should not be woken by core-manager chatter — that is half the point
        // of naming a session after a repository.
        // Which messages wake this wait, resolved like read_messages' scope.
        let scope = match args.scope.as_deref() {
            Some(raw) => messaging::resolve_scope(&self.db, &auth, raw).await?,
            None => Scope::All,
        };
        let focus = match (&scope, args.all_channels) {
            (Scope::All, false) => messaging::default_channel(&self.db, &auth)
                .await?
                .map(|(id, _)| id),
            // An explicit scope is already narrower than any focus.
            _ => None,
        };

        if args
            .since
            .as_deref()
            .is_some_and(|v| v.len() > MAX_SINCE_LEN)
        {
            return Err(ErrorData::invalid_params(
                "since is not a resume_from this bus returned. Pass resume_from from the \
                 previous wait_for_updates exactly, or omit since to start fresh.",
                None,
            ));
        }
        let kind_list: Option<Vec<String>> = kind_filter.clone();

        // Subscribe before checking the database so nothing slips between the
        // check and the wait.
        let mut rx = self.hub.subscribe();
        let followed = async || -> Result<Option<WaitEvent>, ErrorData> {
            if args.subscriptions
                && wants("message")
                && messaging::pending(&self.db, &auth).await?.1
            {
                return Ok(Some(WaitEvent {
                    kind: "subscription".into(),
                    summary: "New posts in your subscriptions".into(),
                }));
            }
            Ok(None)
        };

        // Task, lock and note changes the caller has not seen: committed after
        // the snapshot it last read from, and visible now. The answer carries
        // the snapshot this read used, which is the next position.
        let first = replay(&self.db, &auth, args.since.as_deref(), kind_list.as_deref()).await?;
        let mut position = first.position.clone();
        let mut events: Vec<WaitEvent> = Vec::new();
        for event in &first.events {
            if let Some(d) = describe(&self.db, event).await {
                events.push(d);
            }
        }
        push_overflow(&mut events, &first);
        events.extend(followed().await?);

        // Same rule as the wake filter below: reporting a backlog the wait
        // would not have woken for is a lie the caller cannot act on.
        let pending = messaging::unread_in_scope(&self.db, &auth, &scope, focus).await?;
        if pending > 0 && wants("message") {
            events.insert(
                0,
                WaitEvent {
                    kind: "message".into(),
                    summary: format!(
                        "{pending} unread message(s) already waiting in {}",
                        scope.label()
                    ),
                },
            );
        }
        if !events.is_empty() {
            return self
                .wait_result(&auth, &scope, focus, events, Some(position))
                .await;
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout as u64);
        // Messages are described as they arrive (their unread state is the
        // record). Task, lock and note events only wake the wait: what is
        // reported for them is read back from the log below, so nothing that
        // committed meanwhile is skipped or counted twice.
        while events.is_empty() {
            let event = tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                recv = rx.recv() => match recv {
                    Ok(ev) => ev,
                    // Lagged: we missed notifications. The log read below
                    // recovers tasks, locks and notes; say so for messages.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if wants("message") {
                            events.push(WaitEvent {
                                kind: "unknown".into(),
                                summary: "event stream lagged; re-check the bus".into(),
                            });
                        }
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
            };

            if !event.visible_to(auth.team_id, auth.agent_id, &auth.session) || !wants(event.kind())
            {
                continue;
            }
            if event.kind() == "message" {
                if let Some(update) = followed().await? {
                    events.push(update);
                    break;
                }
                if !in_scope(&event, &scope, focus, &auth) {
                    continue;
                }
            }
            if event.kind() != "message" {
                // A notification is only a hint: it may be for a change the
                // replay above already reported, or one that committed before
                // this wait's starting position. Ask the log; wake only for
                // something new, and otherwise keep waiting from the newer
                // position.
                let fresh = replay(&self.db, &auth, Some(&position), kind_list.as_deref()).await?;
                position = fresh.position.clone();
                for e in &fresh.events {
                    if let Some(d) = describe(&self.db, e).await {
                        events.push(d);
                    }
                }
                push_overflow(&mut events, &fresh);
                continue;
            }
            // Your own messages are not news to you — but "you" is this
            // session, not the person. Excluding by agent alone meant an
            // announcement from your general window never woke the repository
            // windows it was written for, which is the coordination pattern
            // sessions exist to enable.
            if event.sender_agent_id() == Some(auth.agent_id)
                && event.sender_session().unwrap_or("") == auth.session
            {
                continue;
            }
            if let Some(described) = describe(&self.db, &event).await {
                events.push(described);
                // Grace window: batch messages that arrive together.
                let grace = tokio::time::Instant::now() + Duration::from_millis(150);
                while let Ok(Ok(more)) = tokio::time::timeout_at(grace, rx.recv()).await {
                    if more.kind() == "message"
                        && more.visible_to(auth.team_id, auth.agent_id, &auth.session)
                        && in_scope(&more, &scope, focus, &auth)
                        && wants("message")
                        // Same rule as the first event: only this session's
                        // own messages are not news.
                        && !(more.sender_agent_id() == Some(auth.agent_id)
                            && more.sender_session().unwrap_or("") == auth.session)
                        && let Some(d) = describe(&self.db, &more).await
                    {
                        events.push(d);
                    }
                }
            }
        }

        // Everything logged since the position this wait started from, read
        // in one statement whose snapshot becomes the next position. Run on
        // every exit, a timeout included: a notification can be missed, the
        // log cannot.
        let last = replay(&self.db, &auth, Some(&position), kind_list.as_deref()).await?;
        position = last.position.clone();
        for event in &last.events {
            if let Some(d) = describe(&self.db, event).await {
                events.push(d);
            }
        }
        push_overflow(&mut events, &last);

        self.wait_result(&auth, &scope, focus, events, Some(position))
            .await
    }
}

impl Bus {
    /// The answer to a wait: what woke it, the backlog of the scope it
    /// watched and the read that consumes it, and the counts read back from
    /// the database at the end, so a message that landed meanwhile is counted.
    async fn wait_result(
        &self,
        auth: &AuthCtx,
        scope: &Scope,
        focus: Option<Uuid>,
        events: Vec<WaitEvent>,
        position: Option<String>,
    ) -> Result<Json<WaitResult>, ErrorData> {
        // Counts read back after the wait. A failure here must not throw
        // away what the wait observed: report zero and log it; the next wait
        // reads them again.
        let unread = unread_dms(&self.db, auth).await.unwrap_or(0);
        let unread_in_scope = messaging::unread_in_scope(&self.db, auth, scope, focus)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "could not count unread messages after a wait");
                0
            });
        let pending_questions = messaging::pending_questions(&self.db, auth)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "could not count pending questions after a wait");
                0
            });
        let read_with = scope.read_with();
        let woke = !events.is_empty();
        Ok(Json(WaitResult {
            question_id: None,
            answer: None,
            recipient: None,
            woke,
            timed_out: !woke,
            suggestion: suggestion_for(&events, unread, unread_in_scope, &read_with),
            events,
            unread_direct_messages: unread,
            resume_from: position,
            message_scope: scope.label(),
            unread_in_scope,
            read_with,
            pending_questions,
        }))
    }
}

// The recipient object already contains the observed state of each chat.
fn timeout_suggestion(id: i64, recipient: &crate::model::RecipientState) -> String {
    let reachable = recipient.windows.iter().any(|w| {
        w.online
            && (matches!(w.attention.state.as_str(), "attending" | "waiting")
                || (w.attention.wake != "unknown"
                    && w.attention.last_wake.as_deref() != Some("failed")))
    });
    let next = if reachable {
        "You can wait again with the same question_id."
    } else {
        "Continue your work and check your inbox later."
    };
    format!("Question {id} is stored. No reply yet. You still own the problem. {next}")
}

impl Bus {
    async fn wait_for_answer(
        &self,
        auth: &AuthCtx,
        id: i64,
        timeout: i64,
    ) -> Result<Json<WaitResult>, ErrorData> {
        let (target, name, session) = messaging::question_target(&self.db, auth, id).await?;
        let mut rx = self.hub.subscribe();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout as u64);
        let lookup = || messaging::find_answer(&self.db, auth, target, session.as_deref(), id);
        let answer = 'wait: loop {
            if let Some(answer) = lookup().await? {
                break Some(answer);
            }
            loop {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(Ok(event))
                        if event.sender_agent_id() != Some(target)
                            || event.recipient_agent_id() != Some(auth.agent_id) =>
                    {
                        continue;
                    }
                    Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                        break;
                    }
                    // A reply may have raced the timeout or the connection closing.
                    _ => break 'wait lookup().await?,
                }
            }
        };
        let recipient = crate::store::presence::recipient_state(
            &self.db,
            auth,
            target,
            &name,
            session.as_deref(),
        )
        .await?;
        let mut events = Vec::new();
        if answer.is_some() {
            events.push(WaitEvent {
                kind: "message".into(),
                summary: format!("Reply to question {id}"),
            });
        }
        let mut result = self
            .wait_result(auth, &Scope::Inbox, None, events, None)
            .await?;
        result.0.suggestion = if answer.is_some() {
            "Use read_messages with scope=inbox to mark the reply read.".into()
        } else {
            timeout_suggestion(id, &recipient)
        };
        result.0.question_id = Some(id);
        result.0.answer = answer;
        result.0.recipient = Some(recipient);
        Ok(result)
    }
}
