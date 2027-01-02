//! One bot, one direct channel per linked person. Only a reply to a known
//! root from that person can enter the originating agent's inbox.
use crate::{
    auth::hash_token,
    error::{BusError, BusResult},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

pub struct Bot {
    url: String,
    token: String,
    client: reqwest::Client,
}

pub fn bot() -> Option<&'static Bot> {
    static BOT: std::sync::OnceLock<Option<Bot>> = std::sync::OnceLock::new();
    BOT.get_or_init(|| {
        let url = std::env::var("BUS_MATTERMOST_URL").ok()?;
        let token = std::env::var("BUS_MATTERMOST_TOKEN").ok()?;
        if token.is_empty() || url.is_empty() {
            return None;
        }
        Some(Bot {
            url: format!("{}/api/v4", url.trim_end_matches('/')),
            token,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()?,
        })
    })
    .as_ref()
}

impl Bot {
    async fn api(&self, path: &str, body: Option<Value>) -> anyhow::Result<Value> {
        let url = format!("{}{path}", self.url);
        let req = match body {
            Some(v) => self.client.post(url).json(&v),
            None => self.client.get(url),
        };
        Ok(req
            .bearer_auth(&self.token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    pub async fn send(
        &self,
        channel: &str,
        text: &str,
        root: Option<&str>,
    ) -> BusResult<(String, i64)> {
        let mut body = json!({"channel_id":channel,"message":text});
        if let Some(id) = root {
            body["root_id"] = json!(id);
        }
        let post = self.api("/posts", Some(body)).await.ok();
        post.and_then(|p| {
            p["id"]
                .as_str()
                .map(|id| (id.to_owned(), p["create_at"].as_i64().unwrap_or(0)))
        })
        .ok_or_else(|| {
            BusError::invalid(
                "Mattermost did not confirm delivery. Check the thread before retrying.",
            )
        })
    }

    async fn receive(&self, db: &PgPool) -> anyhow::Result<()> {
        let pending: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT FROM mm_codes WHERE expires_at>now())")
                .fetch_one(db)
                .await?;
        let mut channels: Vec<(String, i64)> =
            sqlx::query_as("SELECT channel,since_ms FROM mm_links")
                .fetch_all(db)
                .await?;
        if pending {
            let list = self.api("/users/me/channels", None).await?;
            for dm in list.as_array().ok_or_else(|| anyhow::anyhow!("channels"))? {
                if dm["type"] == "D"
                    && let Some(id) = dm["id"].as_str()
                    && !channels.iter().any(|(c, _)| c == id)
                {
                    channels.push((id.to_owned(), now_ms() - 310000));
                }
            }
        }
        for (channel, since) in channels {
            if self.poll(db, &channel, since, pending).await.is_err() {
                tracing::warn!("Mattermost DM sync failed; retrying");
            }
        }
        Ok(())
    }

    async fn poll(
        &self,
        db: &PgPool,
        channel: &str,
        since: i64,
        pending: bool,
    ) -> anyhow::Result<()> {
        let next = now_ms() - 15000;
        let page = self
            .api(&format!("/channels/{channel}/posts?since={since}"), None)
            .await?;
        let posts = page["posts"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("posts"))?;
        let mut rows: Vec<_> = posts.values().collect();
        rows.sort_by_key(|p| p["create_at"].as_i64());
        for p in rows {
            if p["channel_id"] != channel || p["delete_at"] != 0 || p["type"] != "" {
                continue;
            }
            let (Some(user), Some(body), Some(root), Some(id)) = (
                p["user_id"].as_str(),
                p["message"].as_str(),
                p["root_id"].as_str(),
                p["id"].as_str(),
            ) else {
                continue;
            };
            if body.trim().is_empty() {
                continue;
            }
            if root.is_empty() {
                if pending && let Some(code) = body.trim().strip_prefix("link ") {
                    sqlx::query("WITH matched AS (DELETE FROM mm_codes WHERE digest=$1 AND expires_at>now() RETURNING owner_id)
                     INSERT INTO mm_links(owner_id,mm_user,channel,since_ms) SELECT owner_id,$2,$3,$4 FROM matched ON CONFLICT DO NOTHING")
                    .bind(hash_token(code)).bind(user).bind(channel).bind(next).execute(db).await?;
                }
                continue;
            }
            sqlx::query("INSERT INTO messages(team_id,sender_agent_id,recipient_agent_id,recipient_session,body,reply_to,mm_post)
              SELECT q.team_id,q.recipient_agent_id,q.sender_agent_id,q.sender_session,$4,q.id,$5
              FROM (SELECT * FROM mm_threads WHERE root=$1 AND sent_ms<=$6 ORDER BY sent_ms DESC,question DESC LIMIT 1) t JOIN mm_links l ON l.id=t.link_id JOIN messages q ON q.id=t.question
              JOIN agents a ON a.id=q.sender_agent_id AND a.owner_id=l.owner_id AND a.disabled_at IS NULL
              WHERE t.root=$1 AND l.channel=$2 AND l.mm_user=$3 ON CONFLICT(mm_post) DO NOTHING")
            .bind(root).bind(channel).bind(user).bind(body).bind(id).bind(p["create_at"].as_i64().unwrap_or(i64::MAX)).execute(db).await?;
        }
        sqlx::query("UPDATE mm_links SET since_ms=$2 WHERE channel=$1 AND since_ms=$3")
            .bind(channel)
            .bind(next)
            .bind(since)
            .execute(db)
            .await?;
        Ok(())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn start(db: PgPool) {
    if let Some(bot) = bot() {
        tokio::spawn(async move {
            loop {
                if bot.receive(&db).await.is_err() {
                    tracing::warn!("Mattermost sync unavailable; retrying");
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
}

pub async fn action(
    db: &PgPool,
    owner: Uuid,
    disconnect: bool,
) -> Result<Value, axum::http::StatusCode> {
    use axum::http::StatusCode;
    let error = |_| StatusCode::SERVICE_UNAVAILABLE;
    if disconnect {
        sqlx::query("WITH cancel AS (DELETE FROM mm_codes WHERE owner_id=$1) DELETE FROM mm_links WHERE owner_id=$1").bind(owner).execute(db).await.map_err(error)?;
        return Ok(json!({"ok":true}));
    }
    if bot().is_none() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let code = Uuid::new_v4().simple().to_string();
    sqlx::query("INSERT INTO mm_codes(owner_id,digest) VALUES ($1,$2) ON CONFLICT(owner_id) DO UPDATE SET digest=excluded.digest,expires_at=excluded.expires_at")
        .bind(owner).bind(hash_token(&code)).execute(db).await.map_err(error)?;
    Ok(json!({"command":format!("link {code}")}))
}

pub(crate) async fn deliver(
    tx: &mut sqlx::PgConnection,
    notice: crate::notifications::Notice<'_>,
) -> BusResult<()> {
    let crate::notifications::Notice {
        owner,
        auth,
        id,
        reply_to,
        label,
        project,
        body,
        question,
    } = notice;
    let bot = bot().ok_or_else(|| BusError::invalid("No notification channel configured"))?;
    let (link, channel): (Uuid, String) =
        sqlx::query_as("SELECT id,channel FROM mm_links WHERE owner_id=$1 FOR SHARE")
            .bind(owner)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                BusError::invalid(
                    "The owner must link a notification channel in the personal panel",
                )
            })?;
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
    let (post, sent_ms) = bot.send(&channel, &text, root.as_deref()).await?;
    if root.is_none() || question {
        sqlx::query("INSERT INTO mm_threads(root,link_id,question,sent_ms) VALUES($1,$2,$3,$4)")
            .bind(root.unwrap_or(post))
            .bind(link)
            .bind(id)
            .bind(sent_ms)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}
