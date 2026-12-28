//! Read as the signed-in person. Never move an agent's cursor or issue a receipt.
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Command {
    Overview {
        filters: Value,
    },
    Remind {
        message: String,
        recipient: String,
        chat: String,
    },
}

pub(crate) async fn run(
    db: &PgPool,
    team: Uuid,
    handle: &str,
    cmd: Command,
) -> Result<Value, StatusCode> {
    use StatusCode as S;
    let (uid, remind) = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT u.id,o.can_remind FROM team_users u JOIN crew_observers o ON o.user_id=u.id
         WHERE u.team_id=$1 AND u.handle=$2",
    )
    .bind(team)
    .bind(handle)
    .fetch_optional(db)
    .await
    .map_err(|_| S::SERVICE_UNAVAILABLE)?
    .ok_or(S::FORBIDDEN)?;
    match cmd {
        Command::Overview { filters } => {
            sqlx::query_scalar::<_, Value>(include_str!("coordination.sql"))
                .bind(team)
                .bind(uid)
                .bind(filters)
                .fetch_optional(db)
                .await
                .map_err(|_| S::SERVICE_UNAVAILABLE)?
                .ok_or(S::FORBIDDEN)
        }
        Command::Remind {
            message,
            recipient,
            chat,
        } if remind => {
            let row = sqlx::query(
                "INSERT INTO crew_reminders(ref,agent,chat,author)
              SELECT w.ref,w.agent,w.chat,$1 FROM crew_waiting w
              JOIN agents a ON a.id=w.agent AND a.team_id=w.team_id
              JOIN crew_observers o ON o.user_id=$1 AND o.can_remind
              WHERE w.team_id=$2 AND w.ref=$3 AND a.name=$4 AND w.chat=$5
              AND EXISTS(SELECT FROM crew_visible($1) v WHERE v.ref=w.ref)
              ON CONFLICT(ref,agent,chat) DO UPDATE SET sent=crew_reminders.sent",
            )
            .bind(uid)
            .bind(team)
            .bind(message)
            .bind(recipient)
            .bind(chat)
            .execute(db)
            .await
            .map_err(|_| S::SERVICE_UNAVAILABLE)?;
            if row.rows_affected() == 0 {
                return Err(S::CONFLICT);
            }
            Ok(json!({"ok":true}))
        }
        _ => Err(S::FORBIDDEN),
    }
}

pub(crate) async fn notices(
    db: &PgPool,
    a: &crate::auth::AuthCtx,
) -> crate::error::BusResult<Vec<Value>> {
    Ok(sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('message',r.ref,'from',u.handle,'at',r.sent,
      'action','check_and_reply','conversation',v.room)
      FROM crew_reminders r JOIN team_users u ON u.id=r.author
      JOIN crew_waiting w USING(ref,agent,chat) JOIN crew_feed v ON v.ref=w.ref
      WHERE w.team_id=$1 AND w.agent=$2 AND (w.chat=$3 OR (w.chat='' AND w.seat IS NULL))
      AND (w.seat IS NULL OR EXISTS(SELECT FROM conversation_memberships m WHERE m.id=w.seat
        AND m.state='active' AND m.conversation_id=v.room AND (m.session_id IS NULL OR m.session_id=$4)
        AND coalesce(m.history_from_seq,0)<=(SELECT seq FROM conversation_messages WHERE id::text=w.ref)))
      UNION ALL SELECT jsonb_build_object('message',q.id::text,'area',o.area,'to',b.name,'chat',q.recipient_session,
          'action',CASE WHEN o.response IS NULL THEN 'still_yours_continue_or_withdraw'
                        ELSE 'declined_continue_or_redirect' END,
          'reply',d.id::text,'reason',left(d.body,240))
      FROM crew_offers o JOIN messages q ON q.id=o.message_id JOIN agents b ON b.id=q.recipient_agent_id
      LEFT JOIN messages d ON d.id=o.response
      LEFT JOIN read_cursors c ON c.agent_id=$2 AND c.scope=$5
      WHERE q.team_id=$1 AND o.sender=$2 AND o.chat=$3 AND
        (o.response IS NULL OR (d.metadata->>'crew_handoff'='decline' AND d.id>coalesce(c.last_message_id,0)))
      LIMIT 30")
      .bind(a.team_id).bind(a.agent_id).bind(&a.session).bind(a.session_id).bind(crate::store::messaging::cursor_scope("inbox",&a.session)).fetch_all(db).await?)
}

/// Apply the optional handoff to an already validated direct message, in the
/// same transaction. A normal post or reply does not change ownership.
pub(crate) async fn handoff(
    db: &mut sqlx::PgConnection,
    id: i64,
    metadata: &Value,
) -> crate::error::BusResult<()> {
    use crate::error::BusError;
    let Some(op) = metadata.get("crew_handoff") else {
        return Ok(());
    };
    match op.as_str() {
        Some("offer") => {
            let area = metadata["area"].as_str().unwrap_or_default().trim();
            if area.is_empty() || area.chars().count() > 120 {
                return Err(BusError::invalid(
                    "give the offer an area (1-120 characters)",
                ));
            }
            let row=sqlx::query("INSERT INTO crew_offers(message_id,sender,chat,area)
        SELECT id,sender_agent_id,coalesce(sender_session,''),$2 FROM messages
        WHERE id=$1 AND recipient_agent_id IS NOT NULL AND reply_to IS NULL
        AND (recipient_agent_id<>sender_agent_id OR (recipient_session IS NOT NULL AND recipient_session<>coalesce(sender_session,'')))
        ON CONFLICT DO NOTHING").bind(id).bind(area).execute(db).await?;
            if row.rows_affected() != 1 {
                return Err(BusError::conflict(
                    "use a new direct message; withdraw any pending offer for this area first",
                ));
            }
        }
        Some(action @ ("accept" | "decline" | "withdraw")) => {
            let row=sqlx::query("UPDATE crew_offers o SET response=r.id,accepted=$2
        FROM messages q JOIN messages r ON r.reply_to=q.id AND q.team_id=r.team_id
        WHERE o.message_id=q.id AND o.response IS NULL AND r.id=$1 AND
        CASE WHEN $3 THEN r.sender_agent_id=q.recipient_agent_id AND r.recipient_agent_id=q.sender_agent_id
          AND (q.recipient_session IS NULL OR q.recipient_session=r.sender_session)
          AND r.recipient_session IS NOT DISTINCT FROM q.sender_session
        ELSE r.sender_agent_id=q.sender_agent_id AND r.sender_session IS NOT DISTINCT FROM q.sender_session
          AND r.recipient_agent_id=q.recipient_agent_id AND r.recipient_session IS NOT DISTINCT FROM q.recipient_session END")
        .bind(id).bind(action=="accept").bind(action!="withdraw").execute(db).await?;
            if row.rows_affected() != 1 {
                return Err(BusError::conflict(
                    "no pending offer matches this reply and address",
                ));
            }
        }
        _ => {
            return Err(BusError::invalid(
                "crew_handoff must be offer, accept, decline or withdraw",
            ));
        }
    }
    Ok(())
}
