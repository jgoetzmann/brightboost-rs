//! `backend/src/utils/audit.ts`: who did what, for the sensitive actions.

use sqlx::PgPool;

use crate::db::cuid;
use crate::js::{self, Obj};

/// Stores an entry. A failure is logged and never stops the action itself.
pub async fn log(db: &PgPool, action: &str, actor: Option<&str>, meta: Obj) {
    let stored = sqlx::query!(
        r#"INSERT INTO "AuditLog" (id, action, "actorId", meta)
           VALUES ($1, $2, $3, $4::text::jsonb)"#,
        cuid(),
        action,
        actor,
        js::stringify_string(&meta)
    )
    .execute(db)
    .await;
    if let Err(error) = stored {
        eprintln!("[AUDIT FAILURE] Action: {action}: {error}");
    }
}
