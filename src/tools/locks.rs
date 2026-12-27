use rmcp::{
    ErrorData, Json, handler::server::wrapper::Parameters, service::RequestContext, tool,
    tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Bus, auth_of};
use crate::{
    model::{Ack, LockList, LockResult},
    store::locks,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AcquireLockArgs {
    /// Resource to lock, e.g. "deploy:staging" or "schema:users". Free-form,
    /// lowercased; pick names the whole team will recognise.
    pub name: String,
    /// Seconds until the lock lapses on its own (5-86400, default 300).
    /// Re-acquire before it expires to extend it.
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
    /// One line shown to whoever finds the resource locked.
    #[serde(default)]
    pub purpose: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LockNameArgs {
    /// The lock name.
    pub name: String,
}

#[tool_router(router = locks_router, vis = "pub")]
impl Bus {
    #[tool(
        description = "Reserve a shared resource for this chat. If acquired is false, check the \
                       holder and wait. Locks expire. Request the same lock again to extend it."
    )]
    async fn acquire_lock(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<AcquireLockArgs>,
    ) -> Result<Json<LockResult>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            locks::acquire_lock(&self.db, &auth, &args.name, args.ttl_seconds, args.purpose)
                .await?,
        ))
    }

    #[tool(description = "Release a lock held by this chat. Only its holder can release it.")]
    async fn release_lock(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
        Parameters(args): Parameters<LockNameArgs>,
    ) -> Result<Json<Ack>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(
            locks::release_lock(&self.db, &auth, &args.name).await?,
        ))
    }

    #[tool(description = "Show active team locks, their holders, reasons and expiry times.")]
    async fn list_locks(
        &self,
        ctx: RequestContext<rmcp::RoleServer>,
    ) -> Result<Json<LockList>, ErrorData> {
        let auth = auth_of(&ctx)?;
        Ok(Json(locks::list_locks(&self.db, &auth).await?))
    }
}
