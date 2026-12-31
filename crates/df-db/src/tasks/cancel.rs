//! Cancelling a task and its subtree, by a board member or by the agent of the parent task
//! (`task-tree` "Cancelling a subtree", `task-delegation` "Parent cancels its own subtask").

use df_core::task_transition::{CancelledBy, ChildEnd, ChildEnded};
use df_core::{Principal, ProjectId, TaskId, TaskKey};
use sqlx::PgPool;

use super::{subtree_retry_or_fail, tree};
use crate::pool::DbError;
use crate::task_events::load_child_ended;

/// A board member cancels a task (design D2): one transaction sets `cancelled`, discards the
/// undelivered messages, closes the pending requests (`task-cancelled`), stops the active run
/// as in [`super::stop_run`] and audits `task.cancel`. The same happens to each descendant that is not
/// `completed`, `failed` or `cancelled` (`task-tree` "Cancelling a subtree", `tree::cancel_subtree`).
/// A `completed` or `cancelled` task is rejected with [`DbError::Conflict`]. The PR and the issue
/// are not touched.
pub async fn cancel_task(pool: &PgPool, task_id: TaskId, actor: Principal) -> Result<(), DbError> {
    cancel_with(pool, task_id, CancelledBy::Board, &actor).await?;
    Ok(())
}

/// The agent of `parent` cancels its subtask `key` in `project_id` (`task-delegation` "Parent
/// cancels its own subtask"): the effects of [`cancel_task`], but the parent is not woken and the
/// audit entry of the subtask holds `reason`, with secrets masked. Returns what the wake-up
/// message would say. The subtask is found by project and parent here, not by
/// [`super::child_task_id`], which a delegated task in another project may pass (design D4).
/// [`DbError::NotFound`] if `key` is no subtask of `parent`.
pub async fn cancel_subtask(
    pool: &PgPool,
    project_id: ProjectId,
    parent: TaskId,
    key: &TaskKey,
    reason: &str,
    actor: Principal,
) -> Result<ChildEnded, DbError> {
    let child = sqlx::query_scalar!(
        "SELECT id FROM tasks WHERE project_id = $1 AND key = $2 AND parent_id = $3",
        project_id.as_uuid(),
        key.to_string(),
        parent.as_uuid()
    )
    .fetch_optional(pool)
    .await?
    .map(TaskId::from_uuid)
    .ok_or_else(|| DbError::NotFound(format!("subtask {key}")))?;
    let reason = df_core::secrets::builtin_rules().mask_text(reason);
    cancel_with(pool, child, CancelledBy::ParentAgent { reason }, &actor).await
}

/// [`tree::cancel_subtree`] with the retry of a reopened descendant. The result is what the
/// parent would be told; whether it is woken is decided by [`CancelledBy::wakes_parent`].
async fn cancel_with(
    pool: &PgPool,
    task_id: TaskId,
    cause: CancelledBy,
    actor: &Principal,
) -> Result<ChildEnded, DbError> {
    // A reopened descendant rolls back and retries, bounded by subtree_retry_or_fail.
    let mut attempt = 1;
    loop {
        let mut tx = pool.begin().await?;
        let cancelled = tree::cancel_subtree(&mut tx, task_id, cause.clone(), actor).await;
        match cancelled {
            Ok(()) => {
                let told = load_child_ended(&mut tx, task_id, ChildEnd::Cancelled).await?;
                tx.commit().await?;
                return Ok(told);
            }
            Err(DbError::SubtreeChanged) => {
                tx.rollback().await?;
                subtree_retry_or_fail(attempt)?;
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}
