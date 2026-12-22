//! Exactly-once bookkeeping of factory tool calls: a call is claimed by its `call_id` before it
//! runs and its result is stored once, so a re-sent call is answered, not executed again
//! (`specs/factory-tools/spec.md`).

use df_core::{RunId, TaskId};
use serde_json::Value;
use sqlx::{PgExecutor, Postgres, Transaction};
use uuid::Uuid;

use crate::pool::DbError;

/// A claimed call as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredCall {
    /// The run that claimed the call.
    pub run_id: RunId,
    /// The result, `None` while the call runs or if its executor died.
    pub result: Option<Value>,
    /// The claim is older than five minutes: an unanswered one was abandoned.
    pub abandoned: bool,
}

/// Claims `call_id` for `run_id`. Returns `true` for the first claim, `false` for a repeat.
///
/// The task row is locked `FOR SHARE` first and a deleted task is [`DbError::TaskDeleted`]:
/// the claim-time check stops the forge call when the deletion committed first
/// (`task-retention` D9). The caller commits the transaction right after, so no row lock is
/// held while the tool runs.
pub async fn claim(
    tx: &mut Transaction<'_, Postgres>,
    call_id: Uuid,
    run_id: RunId,
    task_id: TaskId,
    tool_name: &str,
    arguments: &Value,
) -> Result<bool, DbError> {
    crate::task_retention::lock_live_task(tx, task_id).await?;
    let claimed = sqlx::query!(
        r#"
        INSERT INTO tool_calls (call_id, run_id, tool_name, arguments)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (call_id) DO NOTHING
        "#,
        call_id,
        run_id.as_uuid(),
        tool_name,
        arguments
    )
    .execute(&mut **tx)
    .await?;
    Ok(claimed.rows_affected() == 1)
}

/// Stores `result` for the call unless a result is already there: the first one is kept.
///
/// Like [`claim`], the task row is locked `FOR SHARE` first and a deleted task is refused, so
/// the result and its blob writes stay in the caller's transaction under that lock
/// (`task-retention` D9).
pub async fn store_result(
    tx: &mut Transaction<'_, Postgres>,
    call_id: Uuid,
    task_id: TaskId,
    result: &Value,
) -> Result<(), DbError> {
    crate::task_retention::lock_live_task(tx, task_id).await?;
    sqlx::query!(
        "UPDATE tool_calls SET result = $2, completed_at = now()
         WHERE call_id = $1 AND result IS NULL",
        call_id,
        result
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Reads the claimed call; an error if `call_id` was never claimed.
pub async fn get(executor: impl PgExecutor<'_>, call_id: Uuid) -> Result<StoredCall, DbError> {
    let row = sqlx::query!(
        r#"
        SELECT run_id, result,
               created_at < now() - interval '5 minutes' AS "abandoned!"
        FROM tool_calls WHERE call_id = $1
        "#,
        call_id
    )
    .fetch_one(executor)
    .await?;
    Ok(StoredCall {
        run_id: RunId::from_uuid(row.run_id),
        result: row.result,
        abandoned: row.abandoned,
    })
}

#[cfg(test)]
mod tests;
