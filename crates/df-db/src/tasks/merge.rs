//! The recording of a merged pull request (`iter3-webhooks` design D4, `task-tree` "Merging
//! subtask PRs"): the merge time, the Done of the task and the closing of its subtree, in the
//! caller's transaction.

use df_core::forge::PullRequestStates;
use df_core::task_transition::{DoneBy, TaskEvent};
use df_core::{Principal, TaskId, TaskStatus};
use sqlx::{Postgres, Transaction};

use super::closing;
use super::tree::{self, SubtreeLock, SubtreeTask};
use crate::pool::DbError;

/// `system` reason of the `task.done` audit entry of a merged pull request.
pub const MERGED_REASON: &str = "pr.merged";

/// Completes the task of a merged pull request (`iter3-webhooks` design D4) in the caller's
/// transaction: records the merge and, unless the task is `completed` or `cancelled`, sets
/// `completed`, stops its active run, closes its pending requests, closes its subtasks with it
/// (`task-tree` "Closing subtasks with their parent", [`closing::close_locked`]) and audits
/// `task.done` as [`MERGED_REASON`] with the merging login. The pull request is left as it is.
/// `states` holds the forge's answers by pull request number, read before the transaction
/// (design D7, step 2). Returns `false` for a merge already seen (a redelivery) or an unknown
/// task.
pub async fn complete_on_merge_tx(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    login: &str,
    states: &PullRequestStates,
) -> Result<bool, DbError> {
    complete_on_merge_as_tx(
        tx,
        task_id,
        login,
        &Principal::system(MERGED_REASON),
        states,
    )
    .await
}

/// [`complete_on_merge_tx`] for a merge that Dark Factory requested itself
/// (`merge_subtask_pr`): `actor`, the agent of the parent task, is the actor of the audit entry.
pub async fn complete_on_merge_as_tx(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    login: &str,
    actor: &Principal,
    states: &PullRequestStates,
) -> Result<bool, DbError> {
    // The subtree lock comes first (design D7): the run rows of the root and its descendants
    // ordered by id, then their task rows, so a run end of a descendant cannot deadlock with
    // the closing. A descendant that reopened under the locks is
    // [`DbError::SubtreeChanged`]; the caller rolls back and starts again.
    let locked = tree::lock_subtree(tx, task_id).await?;
    complete_on_merge_body(tx, task_id, login, actor, states, locked.tree).await
}

/// [`complete_on_merge_as_tx`] on a subtree that is already locked in this transaction
/// (`lock_task_status`): the tree is read again and checked against the locked set
/// instead of locking again, so no run row is locked while task rows are held. A task that is
/// open but outside the set is [`DbError::SubtreeChanged`]; the caller rolls back and starts
/// again.
pub async fn complete_on_merge_locked_tx(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    login: &str,
    actor: &Principal,
    states: &PullRequestStates,
    lock: &SubtreeLock,
) -> Result<bool, DbError> {
    let tree = tree::rescan_subtree(tx, task_id, lock).await?;
    complete_on_merge_body(tx, task_id, login, actor, states, tree).await
}

/// The body of the merge recording, on the subtree read under the locks.
async fn complete_on_merge_body(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    login: &str,
    actor: &Principal,
    states: &PullRequestStates,
    tree: Vec<SubtreeTask>,
) -> Result<bool, DbError> {
    let Some(root) = tree.first() else {
        return Ok(false);
    };
    if root.pr_merged_at.is_some() {
        // A redelivery: the merge is recorded already.
        return Ok(false);
    }
    sqlx::query!(
        "UPDATE tasks SET pr_merged_at = now() WHERE id = $1",
        task_id.as_uuid()
    )
    .execute(&mut **tx)
    .await?;
    let status = root.status;
    if TaskStatus::CLOSED.contains(&status) {
        // The task does not *become* Done: only the merge time is recorded and the subtree
        // stays as it is (design D4, "Merge on a task that is already completed or cancelled").
        return Ok(true);
    }
    let done = TaskEvent::MarkedDone(DoneBy::Merge {
        login: login.to_string(),
    });
    closing::close_locked(tx, task_id, tree, done, states, actor).await?;
    Ok(true)
}
