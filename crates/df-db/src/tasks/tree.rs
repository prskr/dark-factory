//! The task tree (`task-tree`): the effective base branch, open subtasks, base task resolution
//! and the delegation limits.

use std::collections::HashSet;

use df_core::config::TasksConfig;
use df_core::task_transition::{CancelledBy, TaskEvent};
use df_core::{Principal, TaskId, TaskKey, TaskStatus};
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::PR_SYNC_KIND;
use crate::pool::DbError;
use crate::task_events::apply_task_events;
use crate::task_views::status_list;

/// Which delegation limit a creation hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DelegationLimit {
    #[error(
        "the limit `tasks.maxDepth` ({0}) is reached: a task may have at most {0} ancestors, so this task cannot create subtasks"
    )]
    Depth(u32),
    #[error(
        "the limit `tasks.maxOpenSubtasks` ({0}) is reached: this task has {0} open subtasks; wait for some to finish"
    )]
    OpenSubtasks(u32),
}

/// A subtask that holds back its parent's completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSubtask {
    pub key: TaskKey,
    pub pr_url: Option<String>,
}

/// The effective base branch of the task (`task-tree` "Effective base branch"): the branch of its
/// base task, or, once the base task is Done (`completed`), that task's own base branch, applied
/// recursively. For a task with a read-only workspace, a Done task in the chain is skipped only
/// if its PR was merged: the work of one marked Done without a merge exists only on its branch.
/// Without a base task: the base of the PR the task is attached to (`tasks.base_branch`), else the
/// project's. The lateral query in `egress.rs` is a copy of this rule.
pub async fn base_branch(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
) -> Result<String, DbError> {
    // The recursion follows Done base tasks only (merged ones for a read-only workspace), so the
    // last row's base task is absent, open or, for a read-only workspace, Done without a merge.
    let branch = sqlx::query_scalar!(
        r#"WITH RECURSIVE chain AS (
             SELECT id, project_id, base_task_id, base_branch, read_only_workspace AS read_only,
                    0 AS depth
             FROM tasks WHERE id = $1
             UNION ALL
             SELECT b.id, b.project_id, b.base_task_id, b.base_branch, c.read_only, c.depth + 1
             FROM chain c JOIN tasks b ON b.id = c.base_task_id
             WHERE b.status = 'completed' AND (NOT c.read_only OR b.pr_merged_at IS NOT NULL)
         )
         SELECT COALESCE(open_base.branch, c.base_branch, p.base_branch) AS "branch!"
         FROM (SELECT * FROM chain ORDER BY depth DESC LIMIT 1) c
         JOIN projects p ON p.id = c.project_id
         LEFT JOIN tasks open_base ON open_base.id = c.base_task_id"#,
        task_id.as_uuid()
    )
    .fetch_optional(executor)
    .await?;
    branch.ok_or_else(|| DbError::NotFound(format!("task `{task_id}` not found")))
}

/// The base task of a task, as a read-only subtask's instructions state it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseTask {
    pub key: TaskKey,
    pub status: TaskStatus,
    /// The base task's pull request was merged.
    pub pr_merged: bool,
    /// The base task's stored branch.
    pub branch: String,
}

/// The base task of `task_id`; `None` for a task without one.
pub async fn base_task(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
) -> Result<Option<BaseTask>, DbError> {
    let row = sqlx::query!(
        r#"SELECT b.key, b.status, b.pr_merged_at IS NOT NULL AS "pr_merged!", b.branch
         FROM tasks t JOIN tasks b ON b.id = t.base_task_id WHERE t.id = $1"#,
        task_id.as_uuid()
    )
    .fetch_optional(executor)
    .await?;
    row.map(|row| {
        Ok(BaseTask {
            key: row.key.parse()?,
            status: row.status.parse()?,
            pr_merged: row.pr_merged,
            branch: row.branch,
        })
    })
    .transpose()
}

/// The direct subtasks of `parent` that hold back its completion (`task-tree` "Open subtasks"),
/// by task number. A subtask based on its parent also counts while its pull request is unmerged,
/// and while the job that opens it is still pending: the run end wakes the parent before that
/// job ran, so without the second rule `complete_task` could pass in that window.
pub async fn open_subtasks(
    executor: impl PgExecutor<'_>,
    parent: TaskId,
) -> Result<Vec<OpenSubtask>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT t.key, t.pr_url FROM tasks t
         WHERE t.parent_id = $1
           AND (t.status <> ALL($2)
                OR (t.base_task_id = t.parent_id AND t.status <> ALL($3)
                    AND (t.pr_number IS NOT NULL
                         OR EXISTS (
                             SELECT 1 FROM outbox o
                             WHERE o.kind = $4 AND o.payload ->> 'task_id' = t.id::text
                               AND (o.payload ->> 'open')::boolean
                               AND o.done_at IS NULL AND o.gave_up_at IS NULL))))
         ORDER BY t.number"#,
        parent.as_uuid(),
        &status_list(TaskStatus::SUBTASK_FINISHED),
        &status_list(TaskStatus::CLOSED),
        PR_SYNC_KIND
    )
    .fetch_all(executor)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(OpenSubtask {
                key: row.key.parse()?,
                pr_url: row.pr_url,
            })
        })
        .collect()
}

/// Cancels `root` and each of its descendants that is not `completed`, `failed` or `cancelled`
/// in the caller's transaction (`task-tree` "Cancelling a subtree"): the subtree is locked first
/// (`lock_subtree`, the global order "runs, then task" of every other transaction), then
/// `Cancelled` is applied to all of them at once, parents before children (design D6), so a
/// child's `NotifyParent` finds its parent cancelled and wakes nobody. Only the root's parent is
/// woken, unless `cause` of the root is `ParentAgent`; the rest get `Ancestor`.
pub(super) async fn cancel_subtree(
    tx: &mut Transaction<'_, Postgres>,
    root: TaskId,
    cause: CancelledBy,
    actor: &Principal,
) -> Result<(), DbError> {
    let tree = lock_subtree(tx, root).await?.tree;
    let events: Vec<(TaskId, TaskEvent)> = tree
        .iter()
        .filter(|task| task.depth == 0 || !task.is_final())
        .map(|task| {
            let by = if task.depth > 0 {
                CancelledBy::Ancestor {
                    via: task.root_key.clone(),
                }
            } else {
                cause.clone()
            };
            (TaskId::from_uuid(task.id), TaskEvent::Cancelled { by })
        })
        .collect();
    apply_task_events(tx, &events, actor).await?;
    Ok(())
}

/// One task of the subtree of a closing or a cancelling (design D5).
pub(super) struct SubtreeTask {
    pub(super) id: Uuid,
    pub(super) parent_id: Option<Uuid>,
    pub(super) depth: i32,
    pub(super) status: TaskStatus,
    /// The key of the subtree's root, named `via` in the audit entries of a closing.
    pub(super) root_key: String,
    /// The key of the task itself, named in the confirmation of "Mark done" (design D8).
    pub(super) task_key: String,
    pub(super) pr_number: Option<i64>,
    pub(super) pr_merged_at: Option<jiff_sqlx::Timestamp>,
}

impl SubtreeTask {
    /// Whether the task is final (`completed`, `failed` or `cancelled`).
    pub(super) fn is_final(&self) -> bool {
        self.status.is_done()
    }
}

/// One task of the subtree as read from the row: the status is parsed when the row is read
/// ([`SubtreeTask`]), an unknown value is invalid data.
struct SubtreeTaskRow {
    id: Uuid,
    parent_id: Option<Uuid>,
    depth: i32,
    status: String,
    root_key: String,
    task_key: String,
    pr_number: Option<i64>,
    pr_merged_at: Option<jiff_sqlx::Timestamp>,
}

impl TryFrom<SubtreeTaskRow> for SubtreeTask {
    type Error = DbError;

    fn try_from(row: SubtreeTaskRow) -> Result<Self, Self::Error> {
        let status = row.status.parse()?;
        Ok(SubtreeTask {
            id: row.id,
            parent_id: row.parent_id,
            depth: row.depth,
            status,
            root_key: row.root_key,
            task_key: row.task_key,
            pr_number: row.pr_number,
            pr_merged_at: row.pr_merged_at,
        })
    }
}

/// The task ids whose run rows and task rows `lock_subtree` locked in the caller's transaction.
/// One locked set for the whole transaction: a later pass takes it and checks the
/// subtree against it instead of locking again, so a run row is never locked while task rows
/// are held.
#[derive(Debug, Clone)]
pub struct SubtreeLock {
    ids: HashSet<Uuid>,
}

/// The subtree of a root as `lock_subtree` locked and read it: the tree under the locks and the
/// locked set that stays valid for the whole transaction.
pub(super) struct LockedSubtree {
    pub(super) tree: Vec<SubtreeTask>,
    pub(super) lock: SubtreeLock,
}

/// Locks the subtree of `root` (design D7): the run rows of the root and its descendants that
/// are not final, ordered by id, then their task rows, ordered by id (ADR-0055) — the first half
/// of a cancelling, and the first thing every path that closes takes. Returns the whole subtree
/// read again under the locks: every descendant with its parent, status, pull request number and
/// merge time, parents before children, including the final ones the walk of a closing needs to
/// know what lies below a subtask that stays open (design D5).
///
/// A descendant that was final at the first read and is open in the reread is outside
/// the locked set. Locking its run row now would hold task rows already and deadlock with the
/// transaction that reopened it, so the reread reports [`DbError::SubtreeChanged`] and the
/// caller rolls back and starts again, with the descendant in the locked set from the first
/// read.
pub(super) async fn lock_subtree(
    tx: &mut Transaction<'_, Postgres>,
    root: TaskId,
) -> Result<LockedSubtree, DbError> {
    let tree = subtree(tx, root).await?;
    // The lock list: the root and its descendants that are not final.
    let ids: Vec<Uuid> = tree
        .iter()
        .filter(|task| task.depth == 0 || !task.is_final())
        .map(|task| task.id)
        .collect();
    sqlx::query!(
        r#"SELECT 1 AS "locked!" FROM runs WHERE task_id = ANY($1) ORDER BY id FOR UPDATE"#,
        &ids
    )
    .fetch_all(&mut **tx)
    .await?;
    // The root's parent is locked with them (design D6 of `cancel-subtask-tool`): "Mark done",
    // a merge and a cancel of the parent lock it before its subtasks, because it is older, and
    // closing the root's requests locks it after them.
    let mut task_rows = ids.clone();
    task_rows.extend(tree.first().and_then(|root| root.parent_id));
    sqlx::query!(
        r#"SELECT 1 AS "locked!" FROM tasks WHERE id = ANY($1) ORDER BY id FOR UPDATE"#,
        &task_rows
    )
    .fetch_all(&mut **tx)
    .await?;
    // The tree is read again under the locks: a descendant may have finished meanwhile.
    let tree = subtree(tx, root).await?;
    let lock = SubtreeLock {
        ids: ids.into_iter().collect(),
    };
    if outside_locked_set(&tree, &lock) {
        return Err(DbError::SubtreeChanged);
    }
    Ok(LockedSubtree { tree, lock })
}

/// Whether the tree read under the locks holds a task that is open but outside the locked set:
/// a descendant that was final at the first read and reopened meanwhile, or a new
/// descendant below one.
fn outside_locked_set(tree: &[SubtreeTask], lock: &SubtreeLock) -> bool {
    tree.iter()
        .any(|task| !task.is_final() && !lock.ids.contains(&task.id))
}

/// Reads the subtree of `root` again under the locks `lock` took: the later pass of a
/// transaction that locked the subtree before, as `record_merge` does between its status check
/// and the closing. Like [`lock_subtree`], a task that is open but outside the locked set
/// reports [`DbError::SubtreeChanged`]; unlike it, this never locks a row, so no run row is
/// locked while task rows are held.
pub(super) async fn rescan_subtree(
    tx: &mut Transaction<'_, Postgres>,
    root: TaskId,
    lock: &SubtreeLock,
) -> Result<Vec<SubtreeTask>, DbError> {
    let tree = subtree(tx, root).await?;
    if outside_locked_set(&tree, lock) {
        return Err(DbError::SubtreeChanged);
    }
    Ok(tree)
}

/// Begins a transaction on `pool` and locks the subtree of `root` in it, retrying a reopened
/// descendant as [`super::subtree_retry_or_fail`] bounds it. Returns the transaction and the
/// tree read under the locks.
pub(super) async fn lock_subtree_retrying(
    pool: &PgPool,
    root: TaskId,
) -> Result<(Transaction<'_, Postgres>, Vec<SubtreeTask>), DbError> {
    let mut attempt = 1;
    loop {
        let mut tx = pool.begin().await?;
        match lock_subtree(&mut tx, root).await {
            Ok(locked) => return Ok((tx, locked.tree)),
            Err(DbError::SubtreeChanged) => {
                tx.rollback().await?;
                super::subtree_retry_or_fail(attempt)?;
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// `root` and its descendants (at any depth), parents before children, with their parent,
/// status, key, pull request number and merge time (design D5). Final tasks are listed too: the
/// walk of a closing needs them; `cancel_subtree` and `lock_subtree` filter them themselves. The
/// root is always listed: a final root is rejected by its event.
async fn subtree(conn: &mut sqlx::PgConnection, root: TaskId) -> Result<Vec<SubtreeTask>, DbError> {
    let rows = sqlx::query_as!(
        SubtreeTaskRow,
        r#"WITH RECURSIVE sub AS (
             SELECT id, parent_id, status, pr_number, pr_merged_at, key AS root_key, key AS task_key, 0 AS depth
             FROM tasks WHERE id = $1
             UNION ALL
             SELECT t.id, t.parent_id, t.status, t.pr_number, t.pr_merged_at, s.root_key, t.key, s.depth + 1
             FROM tasks t JOIN sub s ON t.parent_id = s.id
         )
         SELECT id AS "id!", parent_id, depth AS "depth!", status AS "status!",
                root_key AS "root_key!", task_key AS "task_key!", pr_number, pr_merged_at FROM sub
         ORDER BY depth, id"#,
        root.as_uuid()
    )
    .fetch_all(conn)
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

/// The pull request numbers a closing of `root`'s subtree must ask the forge about (design D7,
/// step 1): every descendant at any depth that is not final and has a pull request without a
/// recorded merge. Runs before any transaction is opened; the states are read again under the
/// locks of the closing, and a number the forge did not answer stays out of the map.
pub async fn pr_numbers_to_ask(
    executor: impl PgExecutor<'_>,
    root: TaskId,
) -> Result<Vec<u64>, DbError> {
    let rows = sqlx::query!(
        r#"WITH RECURSIVE sub AS (
             SELECT id, status, pr_number, pr_merged_at, 0 AS depth FROM tasks WHERE id = $1
             UNION ALL
             SELECT t.id, t.status, t.pr_number, t.pr_merged_at, s.depth + 1
             FROM tasks t JOIN sub s ON t.parent_id = s.id
         )
         SELECT pr_number AS "pr_number!" FROM sub
         WHERE depth > 0
           AND status <> ALL($2)
           AND pr_number IS NOT NULL
           AND pr_merged_at IS NULL
         ORDER BY id"#,
        root.as_uuid(),
        &status_list(TaskStatus::DONE)
    )
    .fetch_all(executor)
    .await?;
    rows.into_iter()
        .map(|row| pr_number_u64(row.pr_number))
        .collect()
}

/// The pull request number of a row as a `u64` (design D7): a negative number in the row is
/// invalid data.
pub(super) fn pr_number_u64(number: i64) -> Result<u64, DbError> {
    u64::try_from(number)
        .map_err(|_negative| DbError::InvalidData(format!("pull request number {number}")))
}

/// Whether a merge of the task's pull request could still close anything
/// (`complete_on_merge_as_tx`, design D4): the merge is not recorded already and the task is
/// neither `completed` nor `cancelled` (those keep their status; only the merge time is
/// recorded). Runs before the transaction opens, so a caller can skip asking the forge when
/// nothing would be closed; the result under the lock still decides.
pub async fn merge_closing_pending(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
) -> Result<bool, DbError> {
    let row = sqlx::query!(
        r#"SELECT pr_merged_at IS NULL AS "unrecorded!", status <> ALL($2) AS "open!"
           FROM tasks WHERE id = $1"#,
        task_id.as_uuid(),
        &status_list(TaskStatus::CLOSED)
    )
    .fetch_optional(executor)
    .await?;
    Ok(row.is_some_and(|row| row.unrecorded && row.open))
}

/// What `merge_subtask_pr` checks about a subtask and its project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtaskToMerge {
    pub id: TaskId,
    pub parent_id: Option<TaskId>,
    pub base_task_id: Option<TaskId>,
    pub status: TaskStatus,
    pub pr_number: Option<u64>,
    pub pr_url: Option<String>,
    /// The project's `subtask_merge` setting.
    pub policy: df_core::SubtaskMerge,
}

/// The task `key` of `project` with the facts the parent's merge of its PR depends on; `None` for
/// an unknown key.
pub async fn subtask_to_merge(
    executor: impl PgExecutor<'_>,
    project: df_core::ProjectId,
    key: &TaskKey,
) -> Result<Option<SubtaskToMerge>, DbError> {
    let row = sqlx::query!(
        "SELECT t.id, t.parent_id, t.base_task_id, t.status, t.pr_number, t.pr_url, p.subtask_merge
         FROM tasks t JOIN projects p ON p.id = t.project_id
         WHERE t.project_id = $1 AND t.key = $2",
        project.as_uuid(),
        key.to_string()
    )
    .fetch_optional(executor)
    .await?;
    row.map(|row| {
        let pr_number = row.pr_number.map(pr_number_u64).transpose()?;
        Ok(SubtaskToMerge {
            id: TaskId::from_uuid(row.id),
            parent_id: row.parent_id.map(TaskId::from_uuid),
            base_task_id: row.base_task_id.map(TaskId::from_uuid),
            status: row.status.parse()?,
            pr_number,
            pr_url: row.pr_url,
            policy: row.subtask_merge.parse()?,
        })
    })
    .transpose()
}

/// Locks the subtree of `task` (design D7: the run rows of the root and its descendants ordered
/// by id, then their task rows — the order every closing takes, so a run end of a descendant
/// cannot deadlock with a closing that started here) and returns the status of `task` with the
/// locked set, which a later pass of the same transaction checks instead of locking
/// again; `None` for an unknown task.
pub async fn lock_task_status(
    tx: &mut Transaction<'_, Postgres>,
    task: TaskId,
) -> Result<(Option<TaskStatus>, SubtreeLock), DbError> {
    let locked = lock_subtree(tx, task).await?;
    Ok((locked.tree.first().map(|task| task.status), locked.lock))
}

/// The id of the base task `key` of a new task in `project`: a task of the project that is not
/// Done, failed or cancelled, with a writable workspace. A chat or a read-only subtask has no
/// branch to build on, so it is no base task. The row is locked FOR SHARE by the creation's
/// combined lock (`lock_creation_tasks` in `tasks.rs`, design D7), which serializes with the run
/// end of the base task, which locks its row `FOR UPDATE`: the creation either commits before
/// that check (the base then sees the child and stays `in_review`) or reads the status the run
/// end left (Done, and the creation is refused).
pub(super) async fn resolve_base_task(
    tx: &mut Transaction<'_, Postgres>,
    project: df_core::ProjectId,
    key: &TaskKey,
) -> Result<TaskId, DbError> {
    if key.is_chat() {
        return Err(DbError::InvalidBaseTask(key.to_string()));
    }
    let id = sqlx::query_scalar!(
        "SELECT id FROM tasks
         WHERE project_id = $1 AND key = $2 AND status <> ALL($3) AND NOT read_only_workspace",
        project.as_uuid(),
        key.to_string(),
        &status_list(TaskStatus::DONE)
    )
    .fetch_optional(&mut **tx)
    .await?;
    id.map(TaskId::from_uuid)
        .ok_or_else(|| DbError::InvalidBaseTask(key.to_string()))
}

/// Checks `limits` for a task created by `parent`. The project row lock of the key allocation
/// serializes creations, so the counts cannot change under it.
pub(super) async fn check_limits(
    tx: &mut Transaction<'_, Postgres>,
    parent: TaskId,
    limits: TasksConfig,
) -> Result<(), DbError> {
    let ancestors = sqlx::query_scalar!(
        r#"WITH RECURSIVE chain AS (
             SELECT parent_id FROM tasks WHERE id = $1
             UNION ALL
             SELECT t.parent_id FROM chain c JOIN tasks t ON t.id = c.parent_id
         )
         SELECT count(*) AS "ancestors!" FROM chain WHERE parent_id IS NOT NULL"#,
        parent.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    // The parent's ancestors plus the parent itself.
    if ancestors + 1 > i64::from(limits.max_depth) {
        return Err(DelegationLimit::Depth(limits.max_depth).into());
    }
    let open = open_subtasks(&mut **tx, parent).await?.len();
    if open >= limits.max_open_subtasks as usize {
        return Err(DelegationLimit::OpenSubtasks(limits.max_open_subtasks).into());
    }
    Ok(())
}
