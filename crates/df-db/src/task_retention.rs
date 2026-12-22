//! Task deletion and retention (spec `task-retention`): the tombstone of a task and its
//! subtree ([`delete_task`]), the due trees of a retention scan and the Keep exemption.
//!
//! Lock order of the tombstone transaction: the run rows of the subtree first, then its task
//! rows, both in id order — the global order "runs, then tasks" of every other transaction
//! (`lock_runs_then_task`, `cancel_subtree`). The subtree query repeats until it finds no row
//! that is not locked yet (design D3): a child inserted under a descendant while the locks were
//! taken is missing from the first result, and the next query sees it once its transaction
//! committed. Only then the preconditions are checked, under the locks.

use df_core::{Principal, RunState, TaskId, TaskKey, TaskKind, TaskStatus};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::notify::{Notification, publish};
use crate::pool::DbError;
use crate::runs::state_list;

pub mod purge;

/// Why a task was deleted: by a board member by hand, or by the retention scan (design D10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletePolicy {
    /// A board member deleted the task from its page.
    Manual,
    /// The retention scan deleted the task; `period_days` is the effective period of the
    /// task's project and `source` where that period comes from.
    Retention {
        period_days: u32,
        source: PeriodSource,
    },
}

impl DeletePolicy {
    /// The `policy` value of the `task.delete` audit details.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Retention { .. } => "retention",
        }
    }
}

/// Where the effective retention period of a deleted task comes from (design D10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodSource {
    Instance,
    Project,
}

impl PeriodSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Instance => "instance",
            Self::Project => "project",
        }
    }
}

/// Why a delete request was rejected (spec "Deletable tasks"): the reason names the blocking
/// task or run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeletePrecondition {
    #[error("it is already deleted")]
    AlreadyDeleted,
    #[error("task `{0}` is not closed")]
    OpenTask(TaskKey),
    #[error("chat `{0}` is not archived")]
    ChatNotArchived(TaskKey),
    #[error("run {1} of task `{0}` is not finished")]
    ActiveRun(TaskKey, i64),
}

/// The key of the task `task_id` when it was deleted; `None` when it lives or is unknown.
pub async fn deleted_key(
    executor: impl sqlx::PgExecutor<'_>,
    task_id: TaskId,
) -> Result<Option<TaskKey>, DbError> {
    let row = sqlx::query!(
        r#"SELECT key, deleted_at IS NOT NULL AS "deleted!" FROM tasks WHERE id = $1"#,
        task_id.as_uuid()
    )
    .fetch_optional(executor)
    .await?;
    Ok(match row {
        Some(row) if row.deleted => Some(row.key.parse()?),
        _ => None,
    })
}

/// Locks the task row `FOR SHARE` and returns its key; [`DbError::TaskDeleted`] when the task
/// was deleted. A writer that must not store content for a deleted task takes this lock in the
/// same transaction as its write, so the delete either commits first (and the write is refused)
/// or waits for the write (and the tombstone clears what was written). `FOR SHARE` serializes
/// with the tombstone's `FOR UPDATE` without blocking other readers (`task-retention` D9).
pub async fn lock_live_task(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<TaskKey, DbError> {
    let row = sqlx::query!(
        r#"SELECT key, deleted_at IS NOT NULL AS "deleted!" FROM tasks WHERE id = $1 FOR SHARE"#,
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("task `{task_id}` not found")))?;
    if row.deleted {
        return Err(DbError::TaskDeleted(row.key.parse()?));
    }
    Ok(row.key.parse()?)
}

/// A task of the subtree as the locking query reads it.
#[derive(Debug)]
struct SubtreeRow {
    id: Uuid,
    key: String,
    status: String,
    kind: String,
    archived: bool,
    deleted: bool,
    hold: bool,
    closed_at: Option<jiff_sqlx::Timestamp>,
    project_key: String,
    depth: i32,
}

/// Deletes the task `key` and its whole subtree in the caller's transaction: every task of the
/// subtree that is not deleted yet gets a tombstone (design D1), one `task.delete` audit entry
/// (design D10) and a `task_changed` notification. Returns the keys of the tombstoned tasks.
///
/// The preconditions of spec "Deletable tasks" are checked for the whole subtree under the row
/// locks: the task itself is not deleted yet, and every task below it that is not deleted yet
/// is closed (`completed`, `cancelled` or `failed`; a chat: archived) and has no non-terminal
/// run. A violation is [`DbError::NotDeletable`] naming the blocking task or run; the transaction
/// is left to the caller (it rolls back).
pub async fn delete_task(
    tx: &mut Transaction<'_, Postgres>,
    key: &TaskKey,
    principal: &Principal,
    policy: DeletePolicy,
) -> Result<Vec<TaskKey>, DbError> {
    let rows = lock_subtree(tx, key).await?;
    check_deletable(tx, key, &rows).await?;
    tombstone(tx, key, principal, policy, &rows).await
}

/// Locks the run rows and then the task rows of the subtree of `key`, repeating the subtree
/// query until it returns no row that is not locked yet (design D3). Returns the subtree rows
/// as the last query read them; every row is locked by this transaction.
async fn lock_subtree(
    tx: &mut Transaction<'_, Postgres>,
    key: &TaskKey,
) -> Result<Vec<SubtreeRow>, DbError> {
    let mut locked: std::collections::HashSet<Uuid> = std::collections::HashSet::new();
    loop {
        let rows = subtree_rows(tx, key).await?;
        if rows.is_empty() {
            return Err(DbError::NotFound(format!("task `{key}` not found")));
        }
        let new: Vec<Uuid> = rows
            .iter()
            .map(|row| row.id)
            .filter(|id| !locked.contains(id))
            .collect();
        if new.is_empty() {
            return Ok(rows);
        }
        // The global lock order: run rows first, then task rows, both in id order.
        sqlx::query!(
            r#"SELECT 1 AS "locked!" FROM runs WHERE task_id = ANY($1) ORDER BY id FOR UPDATE"#,
            &new
        )
        .fetch_all(&mut **tx)
        .await?;
        sqlx::query!(
            r#"SELECT 1 AS "locked!" FROM tasks WHERE id = ANY($1) ORDER BY id FOR UPDATE"#,
            &new
        )
        .fetch_all(&mut **tx)
        .await?;
        locked.extend(new);
    }
}

/// The task `key` and its descendants at any depth, in id order, with the facts the
/// preconditions and the tombstone need. The recursion follows `parent_id`, across projects
/// like `cancel_subtree` (a delegated task is a descendant of its parent task).
async fn subtree_rows(conn: &mut PgConnection, key: &TaskKey) -> Result<Vec<SubtreeRow>, DbError> {
    Ok(sqlx::query_as!(
        SubtreeRow,
        r#"WITH RECURSIVE sub AS (
             SELECT t.id, t.key, t.status, t.kind,
                    t.archived_at IS NOT NULL AS archived,
                    t.deleted_at IS NOT NULL AS deleted,
                    t.retention_hold AS hold,
                    t.closed_at,
                    p.key AS project_key, 0 AS depth
             FROM tasks t JOIN projects p ON p.id = t.project_id
             WHERE t.key = $1
             UNION ALL
             SELECT t.id, t.key, t.status, t.kind,
                    t.archived_at IS NOT NULL, t.deleted_at IS NOT NULL,
                    t.retention_hold, t.closed_at,
                    p.key, s.depth + 1
             FROM tasks t
             JOIN sub s ON t.parent_id = s.id
             JOIN projects p ON p.id = t.project_id
         )
         SELECT id AS "id!", key AS "key!", status AS "status!", kind AS "kind!",
                archived AS "archived!", deleted AS "deleted!", hold AS "hold!",
                closed_at, project_key AS "project_key!", depth AS "depth!"
         FROM sub ORDER BY id"#,
        key.to_string()
    )
    .fetch_all(conn)
    .await?)
}

/// Checks the preconditions of spec "Deletable tasks" for the whole subtree, in id order: the
/// task the deletion starts from is not deleted yet, and every task below it that is not
/// deleted yet is closed and has no non-terminal run. The caller holds the row locks, so the
/// check holds against concurrent changes: a reopen either committed before the locks were
/// taken (and is seen here) or waits for them and sees `deleted_at` after the commit.
async fn check_deletable(
    conn: &mut PgConnection,
    key: &TaskKey,
    rows: &[SubtreeRow],
) -> Result<(), DbError> {
    if let Some(reason) = first_precondition(conn, key, rows).await? {
        return Err(DbError::NotDeletable {
            key: key.clone(),
            reason,
        });
    }
    Ok(())
}

/// The first reason the subtree read by `rows` is not deletable, in id order: the task the
/// deletion starts from (the depth-0 row) is already deleted, or a task that is not deleted yet
/// is not closed (a chat: not archived) or has a non-terminal run. `None` when the whole
/// subtree is deletable.
async fn first_precondition(
    conn: &mut PgConnection,
    key: &TaskKey,
    rows: &[SubtreeRow],
) -> Result<Option<DeletePrecondition>, DbError> {
    let start = rows
        .iter()
        .find(|row| row.depth == 0)
        .ok_or_else(|| DbError::InvalidData(format!("task `{key}` not found")))?;
    if start.deleted {
        return Ok(Some(DeletePrecondition::AlreadyDeleted));
    }
    for row in rows.iter().filter(|row| !row.deleted) {
        let task_key: TaskKey = row.key.parse()?;
        let kind: TaskKind = row.kind.parse()?;
        let closed = if kind == TaskKind::Chat {
            row.archived
        } else {
            row.status.parse::<TaskStatus>()?.is_done()
        };
        if !closed {
            let reason = if kind == TaskKind::Chat {
                DeletePrecondition::ChatNotArchived(task_key)
            } else {
                DeletePrecondition::OpenTask(task_key)
            };
            return Ok(Some(reason));
        }
        if let Some(number) = blocking_run(conn, row.id).await? {
            return Ok(Some(DeletePrecondition::ActiveRun(task_key, number)));
        }
    }
    Ok(None)
}

/// Why the delete action of the task `key` is disabled in the UI (spec "Deletable tasks").
/// Advisory: it reads without row locks, so the delete endpoint checks again under the locks
/// ([`delete_task`]); a blocker that appears meanwhile is refused there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletionBlocker {
    /// The refused precondition, naming the blocking task or run.
    pub precondition: DeletePrecondition,
    /// The status of the blocking task, for the tooltip ("DF-21 is still running"); `None` for
    /// a task that is already deleted.
    pub status: Option<TaskStatus>,
}

/// The reason the delete action of the task `key` would be refused, as the UI shows it; `None`
/// when the task is deletable. An unknown key is [`DbError::NotFound`].
pub async fn deletion_blocker(
    pool: &PgPool,
    key: &TaskKey,
) -> Result<Option<DeletionBlocker>, DbError> {
    let mut conn = pool.acquire().await?;
    let rows = subtree_rows(&mut conn, key).await?;
    if rows.is_empty() {
        return Err(DbError::NotFound(format!("task `{key}` not found")));
    }
    let Some(precondition) = first_precondition(&mut conn, key, &rows).await? else {
        return Ok(None);
    };
    let blocking_key = match &precondition {
        DeletePrecondition::AlreadyDeleted => None,
        DeletePrecondition::OpenTask(key)
        | DeletePrecondition::ChatNotArchived(key)
        | DeletePrecondition::ActiveRun(key, _) => Some(key),
    };
    let status = blocking_key.and_then(|key| {
        rows.iter()
            .find(|row| row.key == key.to_string())
            .and_then(|row| row.status.parse().ok())
    });
    Ok(Some(DeletionBlocker {
        precondition,
        status,
    }))
}

/// The number of the task's first non-terminal run, if any.
async fn blocking_run(conn: &mut PgConnection, task_id: Uuid) -> Result<Option<i64>, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT number FROM runs
         WHERE task_id = $1 AND state <> ALL($2) ORDER BY number LIMIT 1"#,
        task_id,
        &state_list(RunState::TERMINAL)
    )
    .fetch_optional(conn)
    .await?)
}

/// The details of a `task.delete` audit entry (design D10).
#[derive(serde::Serialize)]
struct DeleteAuditDetails<'a> {
    kind: &'a str,
    project: &'a str,
    policy: &'a str,
    /// Retention deletions only: the effective period and its source.
    #[serde(skip_serializing_if = "Option::is_none")]
    period_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a str>,
    /// Subtasks only: the key of the task the deletion started from (design D7).
    #[serde(skip_serializing_if = "Option::is_none")]
    deleted_with: Option<String>,
}

/// Writes the tombstone of every task of the subtree that is not deleted yet (design D1): the
/// long texts of the task and its runs are cleared, `deleted_at` and `deleted_by` are set, one
/// `task.delete` audit entry is written per task (design D10) and `task_changed` is published.
/// Returns the keys of the tombstoned tasks.
async fn tombstone(
    tx: &mut Transaction<'_, Postgres>,
    key: &TaskKey,
    principal: &Principal,
    policy: DeletePolicy,
    rows: &[SubtreeRow],
) -> Result<Vec<TaskKey>, DbError> {
    let deleted_by = serde_json::to_value(principal)?;
    let mut deleted = Vec::new();
    for row in rows.iter().filter(|row| !row.deleted) {
        let task_id = TaskId::from_uuid(row.id);
        let task_key: TaskKey = row.key.parse()?;
        sqlx::query!(
            r#"UPDATE tasks SET deleted_at = now(), deleted_by = $2,
               description = '', completion_summary = '', status_line = '',
               pr_body = NULL, harness_session_id = ''
             WHERE id = $1"#,
            row.id,
            &deleted_by
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!(
            r#"UPDATE runs SET detail = '', completion_summary = '',
               harness_session_id = '', pod_ip = NULL
             WHERE task_id = $1"#,
            row.id
        )
        .execute(&mut **tx)
        .await?;
        let (period_days, source) = match policy {
            DeletePolicy::Manual => (None, None),
            DeletePolicy::Retention {
                period_days,
                source,
            } => (Some(period_days), Some(source.as_str())),
        };
        let details = DeleteAuditDetails {
            kind: row.kind.as_str(),
            project: row.project_key.as_str(),
            policy: policy.as_str(),
            period_days,
            source,
            deleted_with: (row.depth > 0).then(|| key.to_string()),
        };
        let entry = NewAuditEntry::new(
            principal.clone(),
            Vec::new(),
            "task.delete",
            "task",
            task_key.to_string(),
        )
        .with_details(&details)?;
        write_audit_entry(&mut **tx, &entry).await?;
        publish(&mut **tx, &Notification::TaskChanged { task_id }).await?;
        deleted.push(task_key);
    }
    Ok(deleted)
}

/// The retention status of a task for its page (design D8): whether automatic retention applies
/// to its tree, the due date of the tree and who holds the Keep exemption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionStatus {
    /// Automatic retention applies: the tree has an effective period and its parentless task
    /// is closed and not deleted.
    pub applies: bool,
    /// The date the tree is due (the parentless task's closed time plus the effective period,
    /// with the grace of a change); `None` when retention does not apply or the tree is not
    /// deletable (a task of it is not closed or has a non-terminal run).
    pub due_at: Option<Timestamp>,
    /// This task itself holds the Keep exemption.
    pub held: bool,
    /// Another task of the tree holds the Keep exemption; its key. `None` when no task of the
    /// tree is kept or this task itself is the holder.
    pub held_by: Option<TaskKey>,
}

/// The retention status of the task `task_id` for its page (design D8). The due date is the
/// tree's, computed from its parentless task (design D7): a subtask shows the date its tree is
/// due. Advisory, without row locks.
pub async fn retention_status(pool: &PgPool, task_id: TaskId) -> Result<RetentionStatus, DbError> {
    let mut conn = pool.acquire().await?;
    // The parentless task of the tree (design D7): the ancestor without a parent task — not the
    // glossary's top-level task, which also counts a subtask of a chat. The walk-up follows
    // every parent — a subtask of a chat and a delegated task are deleted with their parent's
    // tree, so their tree is that of the parentless ancestor.
    let parentless = sqlx::query_as!(
        ParentlessRow,
        r#"
        WITH RECURSIVE up AS (
            SELECT t.id, t.key, t.parent_id, 0 AS depth
            FROM tasks t WHERE t.id = $1
            UNION ALL
            SELECT p.id, p.key, p.parent_id, up.depth + 1
            FROM tasks p JOIN up ON p.id = up.parent_id
        )
        SELECT id AS "id!", key AS "key!" FROM up ORDER BY depth DESC LIMIT 1
        "#,
        task_id.as_uuid()
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("task `{task_id}` not found")))?;
    let parentless_id = TaskId::from_uuid(parentless.id);
    let parentless_key: TaskKey = parentless.key.parse()?;
    let rows = subtree_rows(&mut conn, &parentless_key).await?;
    // The depth-0 row: the parentless task itself, as the subtree read sees it.
    let Some(start) = rows.iter().find(|row| row.depth == 0) else {
        return Err(DbError::InvalidData(format!(
            "task `{parentless_key}` not found"
        )));
    };
    let facts = period_facts(&mut conn, parentless_id).await?;
    let period = effective_period(&facts);
    let applies = !start.deleted && start.closed_at.is_some() && period.is_some();
    // The preview shows a due date only for a tree that would be deleted: every task of it
    // closed and without a non-terminal run (spec "Deletable tasks", "Automatic deletion").
    let deletable = first_precondition(&mut conn, &parentless_key, &rows)
        .await?
        .is_none();
    let due_at = match (applies && deletable, start.closed_at) {
        (true, Some(closed_at)) => df_core::task_retention::due_date(
            closed_at.into(),
            period.map(|(days, _source)| days),
            facts.instance_changed_at.map(Into::into),
            facts.project_changed_at.map(Into::into),
        ),
        _ => None,
    };
    // The Keep exemption: this task's own row, or the task of the tree that holds it.
    let held = rows
        .iter()
        .find(|row| row.id == task_id.as_uuid())
        .is_some_and(|row| row.hold);
    let held_by = if held {
        None
    } else {
        rows.iter()
            .find(|row| row.hold)
            .map(|row| row.key.parse())
            .transpose()?
    };
    Ok(RetentionStatus {
        applies,
        due_at,
        held,
        held_by,
    })
}

/// The row of the walk-up query of [`retention_status`]: the ancestor of the task without a
/// parent task.
struct ParentlessRow {
    id: Uuid,
    key: String,
}

/// A due tree as [`due_trees`] returns it: the parentless task the scan tombstones, with the
/// effective period and its source for the audit entry (design D10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueTree {
    pub task_id: TaskId,
    pub key: TaskKey,
    pub period_days: u32,
    pub source: PeriodSource,
}

/// The retention period facts of a task: its project's period and changed-at time, and the
/// instance's (design D3).
#[derive(Clone)]
struct PeriodFacts {
    project_days: Option<i32>,
    project_changed_at: Option<jiff_sqlx::Timestamp>,
    instance_days: i32,
    instance_changed_at: Option<jiff_sqlx::Timestamp>,
}

/// The period facts of the task `task_id`; an error for an unknown task.
async fn period_facts(conn: &mut PgConnection, task_id: TaskId) -> Result<PeriodFacts, DbError> {
    let row = sqlx::query_as!(
        PeriodFacts,
        r#"SELECT p.task_retention_days AS project_days,
                  p.task_retention_changed_at AS project_changed_at,
                  i.delete_after_days AS "instance_days!",
                  i.changed_at AS instance_changed_at
           FROM tasks t
           JOIN projects p ON p.id = t.project_id
           CROSS JOIN instance_retention i
           WHERE t.id = $1"#,
        task_id.as_uuid()
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("task `{task_id}` not found")))?;
    Ok(row)
}

/// The effective period and its source from the facts; `None` when retention never deletes the
/// project's tasks (design D3, [`df_core::task_retention::effective_period_days`]).
fn effective_period(facts: &PeriodFacts) -> Option<(u32, PeriodSource)> {
    let project_days = facts
        .project_days
        .map(|days| u32::try_from(days).unwrap_or(0));
    let instance_days = u32::try_from(facts.instance_days).unwrap_or(0);
    let days = df_core::task_retention::effective_period_days(project_days, instance_days)?;
    let source = match facts.project_days {
        Some(days) if days > 0 => PeriodSource::Project,
        _ => PeriodSource::Instance,
    };
    Some((days, source))
}

/// The due evaluation of a subtree read by `rows`: the effective period and its source when the
/// tree is due at `now`, not kept and deletable; `None` when any check fails (design D3, D7,
/// D8). The caller holds the row locks for an authoritative check, or none for the advisory
/// selection of [`due_trees`].
async fn due_evaluation(
    conn: &mut PgConnection,
    key: &TaskKey,
    rows: &[SubtreeRow],
    now: Timestamp,
) -> Result<Option<(u32, PeriodSource)>, DbError> {
    let Some(start) = rows.iter().find(|row| row.depth == 0) else {
        return Ok(None);
    };
    if start.deleted || rows.iter().any(|row| row.hold) {
        // Deleted meanwhile, or a task in the tree is kept: a kept task keeps its whole tree.
        return Ok(None);
    }
    let facts = period_facts(conn, TaskId::from_uuid(start.id)).await?;
    let Some((period_days, source)) = effective_period(&facts) else {
        return Ok(None);
    };
    let Some(closed_at) = start.closed_at.map(Into::into) else {
        return Ok(None);
    };
    // The due rule of design D3 (`df_core::task_retention::due_date`).
    let due_at = df_core::task_retention::due_date(
        closed_at,
        Some(period_days),
        facts.instance_changed_at.map(Into::into),
        facts.project_changed_at.map(Into::into),
    );
    if due_at.is_none_or(|due_at| due_at > now) {
        return Ok(None);
    }
    match check_deletable(conn, key, rows).await {
        Ok(()) => Ok(Some((period_days, source))),
        Err(DbError::NotDeletable { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether retention is on anywhere (design D5 step 1): the instance period is set or a project
/// has its own period. When it is on nowhere, the scan selects no due tasks at all.
pub async fn retention_on_anywhere(pool: &PgPool) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM instance_retention WHERE delete_after_days > 0)
              OR EXISTS (SELECT 1 FROM projects WHERE task_retention_days > 0) AS "enabled!""#
    )
    .fetch_one(pool)
    .await?)
}

/// The due trees at `now`: the parentless tasks whose whole tree the retention scan deletes
/// (design D3, D5 step 1, D7). A tree is due when its parentless task is due — closed at least
/// the effective period of its project ago, past the grace of a period change — no task in the
/// tree is kept, and every task in it is deletable. The selection is advisory: [`delete_due_task`]
/// checks again under the row locks. A subtask is never due on its own: only parentless tasks
/// (`parent_id IS NULL`) are candidates (design D7); a subtask of a chat or a delegated task is
/// deleted with its parent's tree.
pub async fn due_trees(pool: &PgPool, now: Timestamp) -> Result<Vec<DueTree>, DbError> {
    let mut conn = pool.acquire().await?;
    let candidates = sqlx::query_as!(
        CandidateRow,
        r#"SELECT t.id AS "id!", t.key AS "key!"
           FROM tasks t
           WHERE t.deleted_at IS NULL
             AND t.closed_at IS NOT NULL
             AND t.parent_id IS NULL
           ORDER BY t.closed_at, t.id"#
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut due = Vec::new();
    for candidate in candidates {
        // One failing candidate must not stop the scan (spec "Purge in batches"): log it and go
        // on with the next.
        let evaluated = async {
            let key: TaskKey = candidate.key.parse()?;
            let rows = subtree_rows(&mut conn, &key).await?;
            let evaluation = due_evaluation(&mut conn, &key, &rows, now).await?;
            Ok::<_, DbError>((key, evaluation))
        }
        .await;
        match evaluated {
            Ok((key, Some((period_days, source)))) => due.push(DueTree {
                task_id: TaskId::from_uuid(candidate.id),
                key,
                period_days,
                source,
            }),
            Ok((_key, None)) => {}
            Err(error) => {
                tracing::error!(
                    error = %error,
                    candidate = %candidate.key,
                    "failed to evaluate a due-tree candidate; skipped"
                );
            }
        }
    }
    Ok(due)
}

/// The row of the candidate query of [`due_trees`].
struct CandidateRow {
    id: Uuid,
    key: String,
}

/// Sets or clears the Keep exemption of the task `task_id` (design D8), audited as
/// `task.retention_hold` with the new value (design D10). A kept task keeps its whole tree from
/// automatic deletion; a manual delete ignores the hold. A deleted task refuses the change.
pub async fn set_retention_hold(
    pool: &PgPool,
    task_id: TaskId,
    hold: bool,
    actor: &Principal,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let key = lock_live_task(&mut tx, task_id).await?;
    sqlx::query!(
        "UPDATE tasks SET retention_hold = $2 WHERE id = $1",
        task_id.as_uuid(),
        hold
    )
    .execute(&mut *tx)
    .await?;
    let entry = NewAuditEntry::new(
        actor.clone(),
        Vec::new(),
        "task.retention_hold",
        "task",
        key.to_string(),
    )
    .with_details(&serde_json::json!({ "hold": hold }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    publish(&mut *tx, &Notification::TaskChanged { task_id }).await?;
    tx.commit().await?;
    Ok(())
}

/// The retention period facts of a project for its settings page (design D3, D8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectRetention {
    /// The project's own period: `None` = the instance default, `Some(0)` = never, `Some(n)` =
    /// n days.
    pub project_days: Option<u32>,
    /// The instance period in days (`0` = off).
    pub instance_days: u32,
    /// The effective period and its source; `None` when retention never deletes the project's
    /// tasks.
    pub effective: Option<(u32, PeriodSource)>,
}

/// The period facts of a project, read by its key.
struct ProjectPeriodRow {
    id: Uuid,
    project_days: Option<i32>,
    project_changed_at: Option<jiff_sqlx::Timestamp>,
    instance_days: i32,
    instance_changed_at: Option<jiff_sqlx::Timestamp>,
}

/// The period facts of the project `project_key` with its id; an error for an unknown project.
/// `for_update` locks the project row against a concurrent change of its period.
async fn project_period_facts(
    conn: &mut PgConnection,
    project_key: &str,
    for_update: bool,
) -> Result<(Uuid, PeriodFacts), DbError> {
    let row = if for_update {
        sqlx::query_as!(
            ProjectPeriodRow,
            r#"SELECT p.id AS "id!", p.task_retention_days AS project_days,
                      p.task_retention_changed_at AS project_changed_at,
                      i.delete_after_days AS "instance_days!",
                      i.changed_at AS instance_changed_at
               FROM projects p CROSS JOIN instance_retention i
               WHERE p.key = $1
               FOR UPDATE OF p"#,
            project_key
        )
        .fetch_optional(&mut *conn)
        .await?
    } else {
        sqlx::query_as!(
            ProjectPeriodRow,
            r#"SELECT p.id AS "id!", p.task_retention_days AS project_days,
                      p.task_retention_changed_at AS project_changed_at,
                      i.delete_after_days AS "instance_days!",
                      i.changed_at AS instance_changed_at
               FROM projects p CROSS JOIN instance_retention i
               WHERE p.key = $1"#,
            project_key
        )
        .fetch_optional(&mut *conn)
        .await?
    };
    let row = row.ok_or_else(|| DbError::NotFound(format!("project `{project_key}` not found")))?;
    Ok((
        row.id,
        PeriodFacts {
            project_days: row.project_days,
            project_changed_at: row.project_changed_at,
            instance_days: row.instance_days,
            instance_changed_at: row.instance_changed_at,
        },
    ))
}

/// The retention period facts of the project `project_key` for its settings page (design D3,
/// D8); an error for an unknown project.
pub async fn project_retention(
    pool: &PgPool,
    project_key: &str,
) -> Result<ProjectRetention, DbError> {
    let mut conn = pool.acquire().await?;
    let (_id, facts) = project_period_facts(&mut conn, project_key, false).await?;
    Ok(ProjectRetention {
        project_days: facts
            .project_days
            .map(|days| u32::try_from(days).unwrap_or(0)),
        instance_days: u32::try_from(facts.instance_days).unwrap_or(0),
        effective: effective_period(&facts),
    })
}

/// Sets the project's own retention period (design D3, D8): `None` = the instance default,
/// `Some(0)` = never, `Some(n)` = n days. The changed-at time moves to now only when the change
/// turns retention on or shortens the effective period (the grace of a change, design D3); a
/// change that only lengthens the period or turns it off stores the value without touching the
/// time. The change is audited as a project settings change with before and after (design D10);
/// an unchanged value writes nothing. Returns the new facts.
pub async fn set_project_period(
    pool: &PgPool,
    project_key: &str,
    days: Option<u32>,
    actor: &Principal,
) -> Result<ProjectRetention, DbError> {
    let mut tx = pool.begin().await?;
    let (project_id, facts) = project_period_facts(&mut tx, project_key, true).await?;
    let store = days.map(|days| i32::try_from(days).unwrap_or(i32::MAX));
    if store == facts.project_days {
        tx.commit().await?;
        return project_retention(pool, project_key).await;
    }
    let before = effective_period(&facts);
    let after = effective_period(&PeriodFacts {
        project_days: store,
        ..facts.clone()
    });
    let starts_grace = df_core::task_retention::change_starts_grace(
        before.map(|(days, _source)| days),
        after.map(|(days, _source)| days),
    );
    let changed_at = if starts_grace {
        Some(Timestamp::now().to_sqlx())
    } else {
        facts.project_changed_at
    };
    sqlx::query!(
        "UPDATE projects SET task_retention_days = $2, task_retention_changed_at = $3 WHERE id = $1",
        project_id,
        store,
        changed_at
    )
    .execute(&mut *tx)
    .await?;
    let entry = NewAuditEntry::new(
        actor.clone(),
        Vec::new(),
        "project.update",
        "project",
        project_key,
    )
    .with_details(&serde_json::json!({
        "id": project_id,
        "before": { "task_retention_days": facts.project_days },
        "after": { "task_retention_days": store }
    }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    tx.commit().await?;
    project_retention(pool, project_key).await
}

/// A parentless candidate of the due lists of a project: closed, not deleted, with its closed
/// time and whether it is a chat.
struct DueCandidate {
    key: String,
    title: String,
    closed_at: jiff_sqlx::Timestamp,
    is_chat: bool,
}

/// The parentless candidates of the project `project_key` for the due lists (design D7, D8):
/// tasks without a parent task (`parent_id IS NULL`); a subtask of a chat or a delegated task
/// is listed with its parent's tree, not on its own.
async fn due_candidates(
    conn: &mut PgConnection,
    project_key: &str,
) -> Result<Vec<DueCandidate>, DbError> {
    Ok(sqlx::query_as!(
        DueCandidate,
        r#"SELECT t.key AS "key!", t.title AS "title!",
                  t.closed_at AS "closed_at!", t.kind = 'chat' AS "is_chat!"
           FROM tasks t JOIN projects p ON p.id = t.project_id
           WHERE p.key = $1
             AND t.deleted_at IS NULL
             AND t.closed_at IS NOT NULL
             AND t.parent_id IS NULL
           ORDER BY t.closed_at, t.id"#,
        project_key
    )
    .fetch_all(&mut *conn)
    .await?)
}

/// A tree due within the next 7 days, as the project settings list it (design D8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueSoonTree {
    pub key: TaskKey,
    pub title: String,
    /// The parentless task is a chat; its row links to the chat page.
    pub is_chat: bool,
    /// The date the tree is due (with the grace of a change).
    pub due_at: Timestamp,
}

/// The trees of the project `project_key` due in the next 7 days, by their parentless task
/// (design D8): the parentless task is closed and not deleted, the tree has an effective period,
/// no task in it is kept, every task in it is deletable (spec "Deletable tasks"), and the due
/// date (with the grace of a change) is at most 7 days away. Advisory, without row locks.
pub async fn due_soon_trees(
    pool: &PgPool,
    project_key: &str,
    now: Timestamp,
) -> Result<Vec<DueSoonTree>, DbError> {
    let mut conn = pool.acquire().await?;
    let (_id, facts) = project_period_facts(&mut conn, project_key, false).await?;
    let Some((period_days, _source)) = effective_period(&facts) else {
        return Ok(Vec::new());
    };
    let mut due = Vec::new();
    for candidate in due_candidates(&mut conn, project_key).await? {
        let key: TaskKey = candidate.key.parse()?;
        let rows = subtree_rows(&mut conn, &key).await?;
        if rows.iter().any(|row| row.hold) {
            // A kept task keeps its whole tree from automatic deletion.
            continue;
        }
        if first_precondition(&mut conn, &key, &rows).await?.is_some() {
            // A tree with an open task or a non-terminal run is not deletable: it is not due.
            continue;
        }
        let Some(due_at) = df_core::task_retention::due_date(
            candidate.closed_at.into(),
            Some(period_days),
            facts.instance_changed_at.map(Into::into),
            facts.project_changed_at.map(Into::into),
        ) else {
            continue;
        };
        if due_at <= now + df_core::task_retention::DUE_SOON_WINDOW {
            due.push(DueSoonTree {
                key,
                title: candidate.title,
                is_chat: candidate.is_chat,
                due_at,
            });
        }
    }
    Ok(due)
}

/// How many trees of the project `project_key` become due through a change of its own period to
/// `days` (the save confirmation, design D8): the change starts the grace, and under the new
/// period the tree is due at the end of the grace (`now` + 7 days) while under the current one
/// it is not due within the next 7 days. Kept and deleted trees never become due; a change that
/// starts no grace makes nothing newly due.
pub async fn count_newly_due(
    pool: &PgPool,
    project_key: &str,
    days: Option<u32>,
    now: Timestamp,
) -> Result<usize, DbError> {
    let mut conn = pool.acquire().await?;
    let (_id, facts) = project_period_facts(&mut conn, project_key, false).await?;
    let store = days.map(|days| i32::try_from(days).unwrap_or(i32::MAX));
    let before = effective_period(&facts);
    let after = effective_period(&PeriodFacts {
        project_days: store,
        ..facts.clone()
    });
    if !df_core::task_retention::change_starts_grace(
        before.map(|(days, _source)| days),
        after.map(|(days, _source)| days),
    ) {
        return Ok(0);
    }
    let Some((new_days, _source)) = after else {
        return Ok(0);
    };
    let mut count = 0;
    for candidate in due_candidates(&mut conn, project_key).await? {
        let key: TaskKey = candidate.key.parse()?;
        let rows = subtree_rows(&mut conn, &key).await?;
        if rows.iter().any(|row| row.hold) {
            continue;
        }
        let closed_at: Timestamp = candidate.closed_at.into();
        let old_due = df_core::task_retention::due_date(
            closed_at,
            before.map(|(days, _source)| days),
            facts.instance_changed_at.map(Into::into),
            facts.project_changed_at.map(Into::into),
        );
        // The change starts the grace: the project's changed-at time becomes now.
        let new_due = df_core::task_retention::due_date(
            closed_at,
            Some(new_days),
            facts.instance_changed_at.map(Into::into),
            Some(now),
        );
        if new_due.is_some_and(|due| due <= now + df_core::task_retention::DUE_SOON_WINDOW)
            && old_due.is_none_or(|due| due > now + df_core::task_retention::DUE_SOON_WINDOW)
        {
            count += 1;
        }
    }
    Ok(count)
}

/// The retention scan's tombstone of one tree (design D5 step 1): locks the subtree like
/// [`delete_task`], then checks again under the row locks that the tree is still due — the
/// effective period and the grace may have changed since the selection — that no task in it is
/// kept (a Keep that committed after the selection wins, design D8) and that the whole tree is
/// deletable. Returns `false` when any check fails; the scan tries the tree again next time.
pub async fn delete_due_task(
    tx: &mut Transaction<'_, Postgres>,
    key: &TaskKey,
    now: Timestamp,
    principal: &Principal,
) -> Result<bool, DbError> {
    let rows = lock_subtree(tx, key).await?;
    let Some((period_days, source)) = due_evaluation(tx, key, &rows, now).await? else {
        return Ok(false);
    };
    tombstone(
        tx,
        key,
        principal,
        DeletePolicy::Retention {
            period_days,
            source,
        },
        &rows,
    )
    .await?;
    Ok(true)
}

/// Brings `instance_retention` in step with the configured `delete_after_days` at leader start
/// (design D3): stores the configured value, sets `changed_at` only when the change turns
/// retention on or shortens it (a lengthening or turning off stores the value without touching
/// the time), and audits `instance.task_retention` with before and after (design D10). Returns
/// whether the stored value changed.
pub async fn sync_instance_period(
    pool: &PgPool,
    delete_after_days: u32,
    actor: &Principal,
) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query!(
        r#"SELECT delete_after_days, changed_at FROM instance_retention WHERE id = true FOR UPDATE"#
    )
    .fetch_one(&mut *tx)
    .await?;
    let before = u32::try_from(row.delete_after_days).unwrap_or(0);
    if before == delete_after_days {
        return Ok(false);
    }
    // The grace starts only when the change turns retention on or shortens it (D3); the
    // comparison is over the effective periods, as in df_core::task_retention.
    let starts_grace = df_core::task_retention::change_starts_grace(
        df_core::task_retention::effective_period_days(None, before),
        df_core::task_retention::effective_period_days(None, delete_after_days),
    );
    let changed_at = if starts_grace {
        Some(Timestamp::now().to_sqlx())
    } else {
        row.changed_at
    };
    sqlx::query!(
        "UPDATE instance_retention SET delete_after_days = $1, changed_at = $2 WHERE id = true",
        i32::try_from(delete_after_days).unwrap_or(i32::MAX),
        changed_at
    )
    .execute(&mut *tx)
    .await?;
    let entry = NewAuditEntry::new(
        actor.clone(),
        Vec::new(),
        "instance.task_retention",
        "instance",
        "task_retention",
    )
    .with_details(&serde_json::json!({ "before": before, "after": delete_after_days }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests;
