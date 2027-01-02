//! Each adapter maps its own conversation IDs to local message IDs.
//! Replies must use the original owner's verified route, never another channel.
use crate::{auth::AuthCtx, error::BusResult};
use sqlx::PgConnection;
use uuid::Uuid;

pub(crate) struct Notice<'a> {
    pub owner: Uuid,
    pub auth: &'a AuthCtx,
    pub id: i64,
    pub reply_to: Option<i64>,
    pub label: &'a str,
    pub project: &'a str,
    pub body: &'a str,
    pub question: bool,
}

pub(crate) async fn deliver(db: &mut PgConnection, notice: Notice<'_>) -> BusResult<()> {
    crate::mattermost::deliver(db, notice).await
}
