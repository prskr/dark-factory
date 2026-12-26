//! Task management persistence operations (`specs/task-management/spec.md`).

use df_core::forge::PullRequestStates;
use df_core::task_transition::{DoneBy, StopScope, TaskEvent, TaskSnapshot, transition};
use df_core::task_waits::{DependencyProblem, unsatisfiable};
use df_core::{
    DependencyKind, ExistingBranch, FALLBACK_TITLE, PersonaId, Principal, ProjectId, ProjectKey,
    PromptId, RunId, RunState, TITLE_MAX_CHARS, TaskId, TaskKey, TaskKind, TaskStatus, TitleSource,
    is_chat_key, is_satisfied, placeholder_title, sanitize_title, system_reason, title_too_long,
};
use df_proto::prost::Message;
use df_proto::transcript::v1::{ContentBlock, WebhookReceived, content_block};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::notify::{Notification, publish};
use crate::pool::DbError;
use crate::runs::state_list;
pub use crate::task_events::{
    MARK_DRAFT_KIND, MarkDraftJob, PR_SYNC_KIND, PrSyncJob, clock_under_task_lock,
    queue_message_tx, text_block,
};
use crate::task_events::{apply_task_event, execute_effects, open_branch_holder};
pub(crate) use crate::task_events::{branch_violation, insert_message};
use crate::task_events::{lock_runs_then_task, request_stop_tx};

/// Parameters for creating a new task.
#[derive(Debug, Clone)]
pub struct NewTask {
    pub project_id: ProjectId,
    pub persona_id: PersonaId,
    /// Title given by the creator; without one the first sentence of the description is used.
    pub title: Option<String>,
    pub description: String,
    pub issue_number: Option<i64>,
    /// Who creates the task: a board member, or the agent of the creating task.
    pub created_by: Principal,
    /// The task that creates this one; `None` for a task created in the UI.
    pub parent_id: Option<TaskId>,
    /// Tasks of the project this one waits for before its first start.
    pub depends_on: Vec<NewDependency>,
}

/// Where a new task commits and which PR it starts with (`task-branches`). The default is the
/// task's own `factory/task/<KEY>` branch without a PR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskPlacement {
    /// A validated existing branch; `None` stores `factory/task/<KEY>`.
    pub branch: Option<ExistingBranch>,
    /// The open PR of the existing branch the task attaches to.
    pub attached_pr: Option<AttachedPr>,
    /// The task of the project whose branch the new task starts from (`task-tree`). It must not
    /// be Done, failed or cancelled; [`DbError::InvalidBaseTask`] otherwise.
    pub base_task: Option<TaskKey>,
    /// A read-only subtask: a read-only workspace, no branch. It needs `base_task`
    /// ([`DbError::InvalidData`] otherwise), which must have a writable workspace.
    pub read_only: bool,
    /// The delegation limits of the creating agent, checked in the creation's transaction with
    /// the parent as the creating task; [`DbError::DelegationLimit`] when exceeded.
    pub limits: Option<df_core::config::TasksConfig>,
}

/// An open PR a new task is attached to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedPr {
    pub number: i64,
    pub url: String,
    pub base: String,
}

/// A dependency of a new task on another task of the project, named by key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDependency {
    pub key: TaskKey,
    pub kind: DependencyKind,
}

/// Stored task record from `tasks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRow {
    pub id: TaskId,
    pub project_id: ProjectId,
    pub number: u64,
    pub key: TaskKey,
    pub title: String,
    pub title_source: TitleSource,
    pub description: String,
    pub persona_id: PersonaId,
    pub issue_number: Option<i64>,
    pub status: TaskStatus,
    pub status_line: String,
    pub pr_number: Option<i64>,
    pub pr_url: Option<String>,
    pub pr_title: Option<String>,
    pub pr_body: Option<String>,
    pub diverged: bool,
    pub harness_session_id: String,
    pub created_by: Principal,
    pub parent_id: Option<TaskId>,
    /// The task whose branch this one starts from and whose PR it targets; fixed at creation.
    pub base_task_id: Option<TaskId>,
    /// The branch the task commits to (`factory/task/<KEY>` unless it started on an existing one).
    pub branch: String,
    /// The base of the PR the task is attached to, when it differs from the project's.
    pub base_branch: Option<String>,
    /// The PR was opened outside the factory; the factory never changes it.
    pub pr_attached: bool,
    /// Whether the workspace is read-only: no volume, no push, no WIP branch. Every chat and every
    /// read-only subtask.
    pub read_only_workspace: bool,
    /// When a chat was archived; always `None` for a task.
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl TaskRow {
    /// Whether this is a task or a chat; the key says.
    pub fn kind(&self) -> TaskKind {
        if self.key.is_chat() {
            TaskKind::Chat
        } else {
            TaskKind::Task
        }
    }

    /// Whether this is a read-only subtask: a task with a read-only workspace.
    pub fn is_read_only_subtask(&self) -> bool {
        self.kind().is_read_only_subtask(self.read_only_workspace)
    }

    /// Whether the task started on an existing branch rather than its own `factory/task/<KEY>`.
    pub fn on_existing_branch(&self) -> bool {
        on_existing_branch(&self.key, &self.branch)
    }
}

/// Whether a task with `key` that commits to `branch` started on an existing branch rather than
/// its own `factory/task/<KEY>`; a chat has no own branch, so never.
pub(crate) fn on_existing_branch(key: &TaskKey, branch: &str) -> bool {
    key.task_branch().is_some_and(|own| branch != own)
}

/// Stored prompt / message record from `task_messages`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskMessageRow {
    pub id: PromptId,
    pub task_id: TaskId,
    pub author: Principal,
    pub content: Vec<ContentBlock>,
    pub queued_at: Timestamp,
    pub delivered_run_id: Option<RunId>,
    pub delivered_at: Option<Timestamp>,
    /// Set when the message was handed to the run's runtime; held-back messages are `None`.
    pub forwarded_at: Option<Timestamp>,
    /// The structured event of a webhook message, shown instead of its hidden text.
    #[serde(default)]
    pub forge_event: Option<WebhookReceived>,
}

impl TaskMessageRow {
    /// Whether a board member may still edit or remove the message.
    pub fn is_editable(&self) -> bool {
        self.delivered_at.is_none()
            && self.forwarded_at.is_none()
            && matches!(self.author, Principal::Human { .. })
    }
}

/// Formats the initial assignment prompt text. `title` is the title given by a person; without
/// one the prompt asks the persona to set a title with `set_task_title`.
pub fn format_assignment_prompt(title: Option<&str>, description: &str) -> Vec<ContentBlock> {
    assignment_blocks(title, description, title.is_none())
}

/// [`format_assignment_prompt`] with the request for a title only if `ask_for_title`: not when
/// the minion makes the title.
fn assignment_blocks(
    title: Option<&str>,
    description: &str,
    ask_for_title: bool,
) -> Vec<ContentBlock> {
    let description = description.trim();
    let text = match title {
        Some(title) if description.is_empty() => format!("# {title}"),
        Some(title) => format!("# {title}\n\n{description}"),
        None => description.to_string(),
    };
    let mut blocks = Vec::new();
    if !text.is_empty() {
        blocks.push(text_block(text, false));
    }
    if ask_for_title {
        blocks.push(text_block(self::ask_for_title(), true));
    }
    blocks
}

/// Creates a project-scoped task with gap-free numbering (`projects.next_task_number` row lock)
/// and queues the initial `task.assigned` prompt in the same transaction.
///
/// Publishes `task_changed` and `task_message_queued` notifications transactionally.
pub async fn create_task(
    pool: &PgPool,
    input: NewTask,
) -> Result<(TaskRow, TaskMessageRow), DbError> {
    create_task_on(pool, input, TaskPlacement::default()).await
}

/// [`create_task`] on an existing branch, possibly attached to its PR. A branch held by another
/// open task of the project is [`DbError::BranchHeld`] naming the holder.
pub async fn create_task_on(
    pool: &PgPool,
    input: NewTask,
    placement: TaskPlacement,
) -> Result<(TaskRow, TaskMessageRow), DbError> {
    let mut tx = pool.begin().await?;
    let created = create_task_on_tx(&mut tx, input, placement).await?;
    tx.commit().await?;
    Ok(created)
}

/// [`create_task`] inside the caller's transaction; the notifications go out on commit.
pub async fn create_task_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: NewTask,
) -> Result<(TaskRow, TaskMessageRow), DbError> {
    create_task_on_tx(tx, input, TaskPlacement::default()).await
}

/// [`create_task_on`] inside the caller's transaction.
pub async fn create_task_on_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: NewTask,
    placement: TaskPlacement,
) -> Result<(TaskRow, TaskMessageRow), DbError> {
    // The project row lock of the allocation serializes creations; the check names the holder.
    let (task_key, _) = allocate_task_key(tx, input.project_id, TaskKind::Task).await?;
    // Design D7: lock the parent, the base task and the dependency targets in one statement
    // ordered by id, like a closing or a cancelling does. Locking them one after another in
    // another order could deadlock with such a transaction, and PostgreSQL would abort one
    // side. The rows are matched by key where the creation names a key (the base task and the
    // targets) and by id for the parent; the checks below read the rows under these locks.
    lock_creation_tasks(tx, &input, &placement).await?;
    // A deleted parent takes no new subtasks: the parent row is locked FOR SHARE above, so the
    // delete either commits first (and the creation is refused with `TaskDeleted`) or waits for
    // the creation and sees the new child in its subtree query (`task-retention` D9). This also
    // covers a `create_task` call claimed before the deletion.
    if let Some(parent) = input.parent_id {
        let row = sqlx::query!(
            r#"SELECT key, deleted_at IS NOT NULL AS "deleted!" FROM tasks WHERE id = $1"#,
            parent.as_uuid()
        )
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(row) = row
            && row.deleted
        {
            return Err(DbError::TaskDeleted(row.key.parse()?));
        }
    }
    if let Some(branch) = &placement.branch
        && let Some(holder) =
            open_branch_holder(tx, input.project_id, branch.as_str(), None).await?
    {
        return Err(DbError::BranchHeld { task: Some(holder) });
    }
    if placement.read_only && placement.base_task.is_none() {
        return Err(DbError::InvalidData(
            "a read-only subtask needs a base task".into(),
        ));
    }
    let base_task_id = match &placement.base_task {
        Some(key) => Some(tree::resolve_base_task(tx, input.project_id, key).await?),
        None => None,
    };
    if let (Some(limits), Some(parent)) = (placement.limits, input.parent_id) {
        tree::check_limits(tx, parent, limits).await?;
    }
    let resolved = resolve_dependencies(tx, &input).await?;
    let user_title = input.title.as_deref().and_then(sanitize_title);
    let snapshot = TaskSnapshot {
        unsatisfied_dependencies: resolved.unsatisfied_count,
        ..TaskSnapshot::new_task()
    };
    let created = transition(&snapshot, TaskEvent::Created)
        .map_err(|rejected| DbError::Conflict(rejected.to_string()))?;
    let task_row = insert_task(
        tx,
        &input,
        &placement,
        task_key,
        user_title.as_deref(),
        created.status,
        base_task_id,
    )
    .await?;
    for (target, kind) in resolved.targets {
        sqlx::query!(
            "INSERT INTO task_dependencies (task_id, depends_on_task_id, kind) VALUES ($1, $2, $3)",
            task_row.id.as_uuid(),
            target,
            kind.as_str(),
        )
        .execute(&mut **tx)
        .await?;
    }
    let message_row = enqueue_assignment_prompt(
        tx,
        task_row.id,
        user_title.as_deref(),
        &task_row.description,
    )
    .await?;

    // `Created` has effects on this task only, so there is no work for other tasks.
    let followups = execute_effects(
        tx,
        task_row.id,
        &created,
        &Principal::system("task.created"),
    )
    .await?;
    debug_assert!(followups.is_empty(), "Created yields no follow-up work");
    // The Subtasks tab and the progress chip of the parent show the new subtask.
    if let Some(parent) = input.parent_id {
        publish(&mut **tx, &Notification::TaskChanged { task_id: parent }).await?;
    }
    Ok((task_row, message_row))
}

/// Locks the parent, the base task and the dependency targets of a creation in one statement,
/// ordered by id (design D7). A concurrent closing or cancelling locks task rows by id
/// (`FOR UPDATE`); locking the same rows one after another in another order could deadlock with
/// it. The parent is matched by id, the base task and the targets by key in the creation's
/// project; an unknown key simply matches no row and is rejected by the checks below.
async fn lock_creation_tasks(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: &NewTask,
    placement: &TaskPlacement,
) -> Result<(), DbError> {
    let mut keys: Vec<String> = input.depends_on.iter().map(|d| d.key.to_string()).collect();
    if let Some(base) = &placement.base_task {
        keys.push(base.to_string());
    }
    sqlx::query!(
        r#"SELECT 1 AS "locked!" FROM tasks t
           WHERE t.id = $1 OR (t.project_id = $2 AND t.key = ANY($3))
           ORDER BY t.id FOR SHARE"#,
        input.parent_id.map(|id| id.as_uuid()),
        input.project_id.as_uuid(),
        &keys,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(())
}

/// A dependency target as [`resolve_dependencies`] reads it.
struct TargetRow {
    id: Uuid,
    key: String,
    first_completed_at: Option<jiff_sqlx::Timestamp>,
    first_done_at: Option<jiff_sqlx::Timestamp>,
}

/// The dependencies of a new task, resolved: the target rows and how many are unsatisfied.
struct ResolvedDependencies {
    targets: Vec<(Uuid, DependencyKind)>,
    unsatisfied_count: u32,
}

/// Resolves the dependency keys of `input` in its project and counts the unsatisfied ones. The
/// targets are locked FOR SHARE by the creation's combined lock (`lock_creation_tasks`, design
/// D7): a target's event locks its row `FOR UPDATE` before it releases its dependents, so either
/// this creation commits first and the release sees the new dependent, or the event commits
/// first and this read sees its `first_completed_at` (design D3).
async fn resolve_dependencies(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: &NewTask,
) -> Result<ResolvedDependencies, DbError> {
    let mut seen = std::collections::HashSet::new();
    if let Some(twice) = input.depends_on.iter().find(|d| !seen.insert(&d.key)) {
        return Err(DbError::InvalidDependency {
            key: twice.key.to_string(),
            problem: DependencyProblem::Twice,
        });
    }
    let keys: Vec<String> = input.depends_on.iter().map(|d| d.key.to_string()).collect();
    let rows = sqlx::query_as!(
        TargetRow,
        "SELECT id, key, first_completed_at, first_done_at FROM tasks
         WHERE project_id = $1 AND key = ANY($2) ORDER BY id",
        input.project_id.as_uuid(),
        &keys,
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut resolved = ResolvedDependencies {
        targets: Vec::new(),
        unsatisfied_count: 0,
    };
    let mut unsatisfied = Vec::new();
    for dependency in &input.depends_on {
        let key = dependency.key.to_string();
        let Some(target) = rows.iter().find(|row| row.key == key) else {
            return Err(DbError::InvalidDependency {
                key,
                problem: DependencyProblem::Unknown,
            });
        };
        resolved.targets.push((target.id, dependency.kind));
        if !is_satisfied(
            dependency.kind,
            target.first_completed_at.map(Into::into),
            target.first_done_at.map(Into::into),
        ) {
            resolved.unsatisfied_count += 1;
            unsatisfied.push(target);
        }
    }
    if !unsatisfied.is_empty() {
        refuse_unsatisfiable(tx, input, &unsatisfied).await?;
    }
    Ok(resolved)
}

/// One dependency of a task in `awaiting_dependencies`, with the satisfaction facts of its target.
struct WaitDependencyRow {
    waiter: Uuid,
    waited_for: Uuid,
    kind: String,
    first_completed_at: Option<jiff_sqlx::Timestamp>,
    first_done_at: Option<jiff_sqlx::Timestamp>,
}

/// Refuses an unsatisfied dependency whose target can never be satisfied (design D1): a chat, the
/// new task's parent task, a task above it, or a task that waits, directly or through other tasks,
/// for the parent or a task above it.
async fn refuse_unsatisfiable(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: &NewTask,
    unsatisfied: &[&TargetRow],
) -> Result<(), DbError> {
    let above = above_chain(tx, input.parent_id).await?;
    let waits = wait_edges(tx, input.project_id).await?;
    for target in unsatisfied {
        if let Some(problem) = unsatisfiable(
            TaskId::from_uuid(target.id),
            is_chat_key(&target.key),
            &above,
            &waits,
        ) {
            return Err(DbError::InvalidDependency {
                key: target.key.clone(),
                problem,
            });
        }
    }
    Ok(())
}

/// The parent task of a new task and the tasks above it, parent first (design D1). Empty when the
/// new task has no parent: then nothing waits for the new task.
async fn above_chain(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    parent: Option<TaskId>,
) -> Result<Vec<TaskId>, DbError> {
    let Some(parent) = parent else {
        return Ok(Vec::new());
    };
    let ids = sqlx::query_scalar!(
        r#"WITH RECURSIVE chain AS (
             SELECT id, parent_id FROM tasks WHERE id = $1
             UNION ALL
             SELECT t.id, t.parent_id FROM chain c JOIN tasks t ON t.id = c.parent_id
           )
           SELECT id AS "id!" FROM chain"#,
        parent.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().map(TaskId::from_uuid).collect())
}

/// The wait edges of the project (design D1) as pairs `(waiter, waited_for)`: a task in
/// `awaiting_dependencies` waits for the targets of its unsatisfied dependencies, and a task waits
/// for each of its subtasks that is not `in_review`, `completed`, `failed` or `cancelled`.
async fn wait_edges(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    project_id: ProjectId,
) -> Result<Vec<(TaskId, TaskId)>, DbError> {
    let dependency_rows = sqlx::query_as!(
        WaitDependencyRow,
        "SELECT d.task_id AS waiter, d.depends_on_task_id AS waited_for, d.kind,
                t.first_completed_at, t.first_done_at
         FROM task_dependencies d
         JOIN tasks w ON w.id = d.task_id
         JOIN tasks t ON t.id = d.depends_on_task_id
         WHERE w.project_id = $1 AND w.status = 'awaiting_dependencies'",
        project_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut edges = Vec::new();
    for row in dependency_rows {
        let kind: DependencyKind = row.kind.parse()?;
        if !is_satisfied(
            kind,
            row.first_completed_at.map(Into::into),
            row.first_done_at.map(Into::into),
        ) {
            edges.push((
                TaskId::from_uuid(row.waiter),
                TaskId::from_uuid(row.waited_for),
            ));
        }
    }
    let subtask_rows = sqlx::query!(
        "SELECT parent_id AS \"parent_id!\", id FROM tasks
         WHERE project_id = $1 AND parent_id IS NOT NULL AND status <> ALL($2)",
        project_id.as_uuid(),
        &crate::task_views::status_list(TaskStatus::SUBTASK_FINISHED)
    )
    .fetch_all(&mut **tx)
    .await?;
    edges.extend(
        subtask_rows
            .into_iter()
            .map(|row| (TaskId::from_uuid(row.parent_id), TaskId::from_uuid(row.id))),
    );
    Ok(edges)
}

/// Locks the project row and allocates the next gap-free task number. Returns the task key and
/// the number.
pub(crate) async fn allocate_task_key(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    project_id: ProjectId,
    kind: TaskKind,
) -> Result<(TaskKey, i64), DbError> {
    let project_alloc = sqlx::query!(
        r#"
        UPDATE projects
        SET next_task_number = next_task_number + 1,
            updated_at = now()
        WHERE id = $1
        RETURNING key, next_task_number - 1 AS "allocated_number!"
        "#,
        project_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("project `{project_id}` not found")))?;

    let project_key =
        ProjectKey::new(project_alloc.key).map_err(|e| DbError::InvalidData(e.to_string()))?;
    let number = u64::try_from(project_alloc.allocated_number)
        .map_err(|_negative| DbError::InvalidData("negative task number".into()))?;
    let task_key = match kind {
        TaskKind::Task => TaskKey::new(project_key, number),
        TaskKind::Chat => TaskKey::chat(project_key, number),
    }
    .map_err(|e| DbError::InvalidData(e.to_string()))?;
    Ok((task_key, project_alloc.allocated_number))
}

/// Inserts the queued task. Without a usable `user_title` the title is a placeholder derived from
/// the description.
pub(crate) async fn insert_task(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: &NewTask,
    placement: &TaskPlacement,
    task_key: TaskKey,
    user_title: Option<&str>,
    status: TaskStatus,
    base_task_id: Option<TaskId>,
) -> Result<TaskRow, DbError> {
    let allocated_number = i64::try_from(task_key.number())
        .map_err(|_overflow| DbError::InvalidData("task number out of range".into()))?;
    // A chat and a read-only subtask have no branch: the empty string, which the open-branch index
    // skips.
    let branch = if placement.read_only {
        String::new()
    } else {
        placement.branch.as_ref().map_or_else(
            || task_key.task_branch().unwrap_or_default(),
            |branch| branch.as_str().to_owned(),
        )
    };
    let attached = placement.attached_pr.as_ref();
    // A title the creating agent chose is an agent title, which a generated or edited one replaces.
    let given_source = if matches!(input.created_by, Principal::Agent { .. }) {
        TitleSource::Agent
    } else {
        TitleSource::User
    };
    let (title, title_source) = match user_title {
        Some(title) => (title.to_string(), given_source),
        None => (
            placeholder_title(&input.description).unwrap_or_else(|| FALLBACK_TITLE.to_string()),
            TitleSource::Placeholder,
        ),
    };
    let task_id = TaskId::new();
    let key_str = task_key.to_string();
    // The workspace of a chat and of a read-only subtask is read-only (the schema checks that a
    // chat's is).
    let task_key_is_chat = task_key.is_chat();
    let read_only = task_key_is_chat || placement.read_only;
    let created_by = serde_json::to_value(&input.created_by)?;

    let row = sqlx::query!(
        r#"
        INSERT INTO tasks (
            id, project_id, number, key, title, title_source, description,
            persona_id, issue_number, status, created_by, parent_id, base_task_id,
            branch, base_branch, pr_number, pr_url, pr_attached, kind, read_only_workspace
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                $19, $20)
        RETURNING
            id, project_id, number, key, title, title_source, description,
            persona_id, issue_number, status, status_line,
            pr_number, pr_url, pr_title, pr_body,
            diverged, harness_session_id, created_at, updated_at
        "#,
        task_id.as_uuid(),
        input.project_id.as_uuid(),
        allocated_number,
        key_str,
        title,
        title_source.as_str(),
        input.description,
        input.persona_id.as_uuid(),
        input.issue_number,
        status.as_str(),
        created_by,
        input.parent_id.map(|id| id.as_uuid()),
        base_task_id.map(|id| id.as_uuid()),
        branch,
        attached.map(|pr| pr.base.as_str()),
        attached.map(|pr| pr.number),
        attached.map(|pr| pr.url.as_str()),
        attached.is_some(),
        if task_key_is_chat { "chat" } else { "task" },
        read_only
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(branch_violation)?;

    Ok(TaskRow {
        id: TaskId::from_uuid(row.id),
        project_id: ProjectId::from_uuid(row.project_id),
        number: task_key.number(),
        key: task_key,
        title: row.title,
        title_source,
        description: row.description,
        persona_id: PersonaId::from_uuid(row.persona_id),
        issue_number: row.issue_number,
        status,
        status_line: row.status_line,
        pr_number: row.pr_number,
        pr_url: row.pr_url,
        pr_title: row.pr_title,
        pr_body: row.pr_body,
        diverged: row.diverged,
        harness_session_id: row.harness_session_id,
        created_by: input.created_by.clone(),
        parent_id: input.parent_id,
        base_task_id,
        branch,
        base_branch: attached.map(|pr| pr.base.clone()),
        pr_attached: attached.is_some(),
        read_only_workspace: read_only,
        archived_at: None,
        created_at: row.created_at.into(),
        updated_at: row.updated_at.into(),
    })
}

/// Locks the task row (after the run row, the global order) and returns whether it is an archived
/// chat; `false` for an unknown task.
pub(crate) async fn lock_task_archived(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT archived_at IS NOT NULL AS "archived!" FROM tasks WHERE id = $1 FOR UPDATE"#,
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(false))
}

/// Queues the initial `task.assigned` prompt of a new task.
async fn enqueue_assignment_prompt(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
    user_title: Option<&str>,
    description: &str,
) -> Result<TaskMessageRow, DbError> {
    let author = Principal::system(system_reason::TASK_ASSIGNED);
    // The minion or the agent makes the title: exactly one of the two.
    let by_minion =
        crate::minion::enqueue_title_job(tx, task_id, user_title.is_some(), description).await?;
    let ask = user_title.is_none() && !by_minion;
    let content = assignment_blocks(user_title, description, ask);
    insert_message(tx, task_id, author, content, None).await
}

/// Queues a message on a task.
///
/// If the task has an active run that is not `finalizing` (running, or idle in `awaiting_input`),
/// the status becomes `running` and the run picks the message up. Otherwise (`waiting`,
/// `in_review`, `failed`, `completed`, `rate_limited`, `limit_reached`, or a run that is ending)
/// it becomes `queued` and the scheduler starts a new run once the old one ended
/// (`iter1-run-orchestration` spec: *"the task is `rate_limited` and no new run starts until a
/// message is queued"*). The `UPDATE` locks the task row, which serializes with the run's phase
/// updates and its end.
pub async fn queue_message(
    pool: &PgPool,
    task_id: TaskId,
    author: Principal,
    content: Vec<ContentBlock>,
) -> Result<TaskMessageRow, DbError> {
    let mut tx = pool.begin().await?;
    let row = queue_message_tx(&mut tx, task_id, author, content, None).await?;
    tx.commit().await?;
    Ok(row)
}

/// Text of the prompt a resumed run starts with when nothing else is queued.
pub const RESUME_PROMPT: &str = "Continue the task where the previous run stopped.";

/// Queues [`RESUME_PROMPT`] (author `system`, reason `run.resumed`) for a task whose run starts
/// from its resume time, unless the task has an undelivered message to continue with. Unlike
/// [`queue_message_tx`] it leaves status, resume time and resume count to the caller. Returns
/// whether a prompt was queued.
pub async fn queue_resume_prompt_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
) -> Result<bool, DbError> {
    let author = serde_json::to_value(Principal::system(system_reason::RUN_RESUMED))?;
    let content = serde_json::to_value(vec![text_block(RESUME_PROMPT.into(), false)])?;
    let inserted = sqlx::query!(
        "INSERT INTO task_messages (id, task_id, author, content)
         SELECT $1, $2, $3, $4
         WHERE NOT EXISTS (
             SELECT 1 FROM task_messages
             WHERE task_id = $2 AND undelivered
         )",
        PromptId::new().as_uuid(),
        task_id.as_uuid(),
        author,
        content,
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok(inserted > 0)
}

/// Marks a queued prompt of `task_id` as delivered by `run_id` when its `UserMessage` event is
/// persisted. Idempotent: returns `true` if a row of that task existed for `prompt_id`; a prompt
/// of another task is left alone.
pub async fn mark_prompt_delivered(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    prompt_id: PromptId,
    run_id: RunId,
) -> Result<bool, DbError> {
    let result = sqlx::query!(
        r#"
        UPDATE task_messages
        SET delivered_run_id = COALESCE(delivered_run_id, $2),
            delivered_at = COALESCE(delivered_at, now())
        WHERE id = $1 AND task_id = $3
        "#,
        prompt_id.as_uuid(),
        run_id.as_uuid(),
        task_id.as_uuid()
    )
    .execute(executor)
    .await?;

    Ok(result.rows_affected() > 0)
}

/// The task `key` of `project_id` if `parent` is its parent task.
pub async fn child_task_id(
    executor: impl PgExecutor<'_>,
    project_id: ProjectId,
    key: &TaskKey,
    parent: TaskId,
) -> Result<Option<TaskId>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT id FROM tasks WHERE project_id = $1 AND key = $2 AND parent_id = $3",
        project_id.as_uuid(),
        key.to_string(),
        parent.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    .map(TaskId::from_uuid))
}

/// Whether a message of the task was queued after `at`, delivered or not.
pub async fn has_message_queued_after(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    at: Timestamp,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM task_messages WHERE task_id = $1 AND queued_at > $2) AS "queued!""#,
        task_id.as_uuid(),
        at.to_sqlx()
    )
    .fetch_one(executor)
    .await?)
}

/// Fetches a task by its [`TaskId`].
pub async fn get_task(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
) -> Result<Option<TaskRow>, DbError> {
    let row = sqlx::query!(
        r#"
        SELECT
            id, project_id, number, key, title, title_source, description,
            persona_id, issue_number, status, status_line,
            pr_number, pr_url, pr_title, pr_body,
            diverged, harness_session_id, created_by, parent_id, base_task_id,
            branch, base_branch, pr_attached, read_only_workspace, archived_at, created_at,
            updated_at
        FROM tasks
        WHERE id = $1
        "#,
        task_id.as_uuid()
    )
    .fetch_optional(executor)
    .await?;

    row.map(|r| {
        let number = u64::try_from(r.number)
            .ok()
            .filter(|&n| n >= 1)
            .ok_or_else(|| {
                DbError::InvalidData(format!("non-positive task number `{}`", r.number))
            })?;
        let key: TaskKey = r.key.parse()?;
        if key.number() != number {
            return Err(DbError::InvalidData(format!(
                "task number `{number}` does not match key `{key}`"
            )));
        }
        Ok(TaskRow {
            id: TaskId::from_uuid(r.id),
            project_id: ProjectId::from_uuid(r.project_id),
            number,
            key,
            title: r.title,
            title_source: r.title_source.parse()?,
            description: r.description,
            persona_id: PersonaId::from_uuid(r.persona_id),
            issue_number: r.issue_number,
            status: r.status.parse()?,
            status_line: r.status_line,
            pr_number: r.pr_number,
            pr_url: r.pr_url,
            pr_title: r.pr_title,
            pr_body: r.pr_body,
            diverged: r.diverged,
            harness_session_id: r.harness_session_id,
            created_by: serde_json::from_value(r.created_by)?,
            parent_id: r.parent_id.map(TaskId::from_uuid),
            base_task_id: r.base_task_id.map(TaskId::from_uuid),
            branch: r.branch,
            base_branch: r.base_branch,
            pr_attached: r.pr_attached,
            read_only_workspace: r.read_only_workspace,
            archived_at: r.archived_at.map(Into::into),
            created_at: r.created_at.into(),
            updated_at: r.updated_at.into(),
        })
    })
    .transpose()
}

/// A `task_messages` row as the queries return it.
struct MessageRecord {
    id: Uuid,
    task_id: Uuid,
    author: serde_json::Value,
    content: serde_json::Value,
    queued_at: Timestamp,
    delivered_run_id: Option<Uuid>,
    delivered_at: Option<jiff_sqlx::Timestamp>,
    forwarded_at: Option<jiff_sqlx::Timestamp>,
    forge_event: Option<Vec<u8>>,
}

impl TryFrom<MessageRecord> for TaskMessageRow {
    type Error = DbError;

    fn try_from(r: MessageRecord) -> Result<Self, DbError> {
        Ok(Self {
            id: PromptId::from_uuid(r.id),
            task_id: TaskId::from_uuid(r.task_id),
            author: serde_json::from_value(r.author)?,
            content: serde_json::from_value(r.content)?,
            queued_at: r.queued_at,
            delivered_run_id: r.delivered_run_id.map(RunId::from_uuid),
            delivered_at: r.delivered_at.map(Into::into),
            forwarded_at: r.forwarded_at.map(Into::into),
            forge_event: r
                .forge_event
                .as_deref()
                .map(decode_forge_event)
                .transpose()?,
        })
    }
}

fn decode_forge_event(bytes: &[u8]) -> Result<WebhookReceived, DbError> {
    WebhookReceived::decode(bytes)
        .map_err(|error| DbError::InvalidData(format!("stored webhook event: {error}")))
}

/// The structured webhook event stored with the message `prompt_id` of `task_id` if `run_id` is
/// the run that delivered it first; `None` for every other message and for a message that an
/// earlier run delivered already.
pub async fn message_forge_event(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    prompt_id: PromptId,
    run_id: RunId,
) -> Result<Option<WebhookReceived>, DbError> {
    sqlx::query_scalar!(
        "SELECT forge_event FROM task_messages
         WHERE id = $1 AND task_id = $2 AND delivered_run_id = $3",
        prompt_id.as_uuid(),
        task_id.as_uuid(),
        run_id.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    .flatten()
    .as_deref()
    .map(decode_forge_event)
    .transpose()
}

/// Lists all undelivered prompts for `task_id` in queue order.
pub async fn list_undelivered_messages(
    pool: &PgPool,
    task_id: TaskId,
) -> Result<Vec<TaskMessageRow>, DbError> {
    let rows = sqlx::query_as!(
        MessageRecord,
        r#"
        SELECT id, task_id, author, content, queued_at, delivered_run_id, delivered_at,
               forwarded_at, forge_event
        FROM task_messages
        WHERE task_id = $1 AND undelivered
        ORDER BY queued_at ASC, id ASC
        "#,
        task_id.as_uuid()
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

/// Marks the held-back undelivered messages of `task_id` as forwarded and returns them in queue
/// order. Contends with [`edit_queued_message`] and [`remove_queued_message`] on the row, so a
/// message is either claimed or edited, never both.
///
/// A message of the parent's agent waits for the parent's turn while the parent is at work
/// (`parent_at_work`), unless the run of the subtask is still `preparing`: a run that starts
/// gets all its messages (`run-orchestration`, "Messages of the parent's agent wait in an open
/// run"). Every other message passes.
pub async fn claim_held_back_messages(
    pool: &PgPool,
    task_id: TaskId,
) -> Result<Vec<TaskMessageRow>, DbError> {
    let rows = sqlx::query_as!(
        MessageRecord,
        r#"
        UPDATE task_messages SET forwarded_at = now()
        WHERE task_id = $1 AND held_back
          -- An archived chat takes no prompt, whatever run is alive: the message waits for the
          -- unarchive (decided in this statement, so a concurrent archive cannot be missed).
          AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.id = $1 AND t.archived_at IS NOT NULL)
          AND NOT (
              parent_at_work($1)
              AND parent_agent_message(author, $1)
              AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.task_id = $1 AND r.state = 'preparing')
          )
        RETURNING id, task_id, author, content, queued_at, delivered_run_id, delivered_at,
                  forwarded_at, forge_event
        "#,
        task_id.as_uuid()
    )
    .fetch_all(pool)
    .await?;
    let mut messages = rows
        .into_iter()
        .map(TryInto::try_into)
        .collect::<Result<Vec<TaskMessageRow>, _>>()?;
    messages.sort_by_key(|m| (m.queued_at, m.id.as_uuid()));
    Ok(messages)
}

/// Replaces the text of a queued message that is still held back (human author, neither
/// forwarded nor delivered; the same rule as [`TaskMessageRow::is_editable`]). The prompt id and
/// queue position stay. Audited as `message.edit`.
pub async fn edit_queued_message(
    pool: &PgPool,
    task_id: TaskId,
    prompt_id: PromptId,
    text: &str,
    actor: Principal,
) -> Result<(), DbError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(DbError::InvalidData("message is empty".into()));
    }
    let mut tx = pool.begin().await?;
    let old = sqlx::query_scalar!(
        r#"
        SELECT content FROM task_messages
        WHERE id = $1 AND task_id = $2 AND held_back AND author->>'kind' = 'human'
        FOR UPDATE
        "#,
        prompt_id.as_uuid(),
        task_id.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(not_editable)?;
    let new = serde_json::to_value(vec![text_block(text.into(), false)])?;
    sqlx::query!(
        "UPDATE task_messages SET content = $2 WHERE id = $1",
        prompt_id.as_uuid(),
        new
    )
    .execute(&mut *tx)
    .await?;
    let entry = NewAuditEntry::new(
        actor,
        Vec::new(),
        "message.edit",
        "task_message",
        prompt_id.to_string(),
    )
    .with_details(&serde_json::json!({
        "task_id": task_id,
        "old_text": plain_text(old)?,
        "new_text": text,
    }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    publish(&mut *tx, &Notification::TaskMessageChanged { task_id }).await?;
    tx.commit().await?;
    Ok(())
}

/// Deletes a queued message that is still held back (the rule of [`edit_queued_message`]). A
/// `queued` task left without undelivered message returns to `waiting`. Audited as
/// `message.remove`.
pub async fn remove_queued_message(
    pool: &PgPool,
    task_id: TaskId,
    prompt_id: PromptId,
    actor: Principal,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    // Same lock order as `queue_message`: every later statement sees a message it committed.
    sqlx::query!(
        "SELECT 1 AS locked FROM tasks WHERE id = $1 FOR UPDATE",
        task_id.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?;
    let old = sqlx::query_scalar!(
        r#"
        DELETE FROM task_messages
        WHERE id = $1 AND task_id = $2 AND held_back AND author->>'kind' = 'human'
        RETURNING content
        "#,
        prompt_id.as_uuid(),
        task_id.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(not_editable)?;
    let entry = NewAuditEntry::new(
        actor.clone(),
        Vec::new(),
        "message.remove",
        "task_message",
        prompt_id.to_string(),
    )
    .with_details(&serde_json::json!({ "task_id": task_id, "text": plain_text(old)? }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    publish(&mut *tx, &Notification::TaskMessageChanged { task_id }).await?;
    apply_task_event(&mut tx, task_id, TaskEvent::MessageWithdrawn, &actor).await?;
    tx.commit().await?;
    Ok(())
}

fn not_editable() -> DbError {
    DbError::Conflict("the message was already received or cannot be changed".into())
}

/// Concatenated text blocks of stored message content, for audit details.
fn plain_text(content: serde_json::Value) -> Result<String, DbError> {
    let blocks: Vec<ContentBlock> = serde_json::from_value(content)?;
    Ok(blocks
        .iter()
        .filter_map(|b| match &b.kind {
            Some(content_block::Kind::Text(t)) => Some(t.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Sets a task's title to the sanitized `title` if `source` may replace the current title's
/// source (`TitleSource::may_replace`; the rule lives in the `WHERE` so concurrent writers cannot
/// violate it). Returns whether the title changed and publishes `task_changed` if it did.
pub async fn set_task_title(
    pool: &PgPool,
    task_id: TaskId,
    title: &str,
    source: TitleSource,
) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    // A deleted task is not renamed (`task-retention` D9); the lock serializes with the delete.
    crate::task_retention::lock_live_task(&mut tx, task_id).await?;
    let changed = set_title_in(&mut tx, task_id, title, source).await?;
    tx.commit().await?;
    Ok(changed)
}

/// A board member renames a task: the title is stored with source `user`, the change is audited
/// as `task.rename` with the old and new title and `task_changed` is published.
pub async fn rename_task(
    pool: &PgPool,
    task_id: TaskId,
    actor: Principal,
    title: &str,
) -> Result<(), DbError> {
    if title_too_long(title) {
        return Err(DbError::InvalidData(format!(
            "title is longer than {TITLE_MAX_CHARS} characters"
        )));
    }
    let mut tx = pool.begin().await?;
    let row = sqlx::query!(
        r#"SELECT title, key, deleted_at IS NOT NULL AS "deleted!" FROM tasks WHERE id = $1 FOR UPDATE"#,
        task_id.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("task `{task_id}` not found")))?;
    // A deleted task is not renamed (`task-retention` D9).
    if row.deleted {
        return Err(DbError::TaskDeleted(row.key.parse()?));
    }
    let old = row.title;
    set_title_in(&mut tx, task_id, title, TitleSource::User).await?;
    let new = sanitize_title(title).unwrap_or_default();
    let entry = NewAuditEntry::new(
        actor,
        Vec::new(),
        "task.rename",
        "task",
        task_id.to_string(),
    )
    .with_details(&serde_json::json!({ "old_title": old, "new_title": new }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    tx.commit().await?;
    Ok(())
}

/// A board member marks a task done: it becomes `completed`, an idle run (`awaiting_input`)
/// becomes `finalizing` so the replica holding its stream cancels it (no prompt reaches it from
/// here on), the change is audited as `task.done` and `task_changed` and `run_changed` are
/// published. Pending agent requests of the task are closed (`task-completed`). Its subtasks are
/// closed with it (`task-tree` "Closing subtasks with their parent", the walk of
/// [`closing::plan_closing`]). Tasks that are `queued`, `running` or already `completed` are
/// rejected with [`DbError::Conflict`].
///
/// `states` holds the forge's answers by pull request number, read before the transaction
/// (design D7, step 2). Without `confirmed` the closing first computes what it would do: when it
/// would cancel subtasks or the forge gave no answer about one, nothing is written and
/// [`DbError::ConfirmClosing`] lists what the confirmation dialog of "Mark done" shows
/// (design D8). With `confirmed` the current state decides and no second question is asked.
pub async fn mark_task_done(
    pool: &PgPool,
    task_id: TaskId,
    states: &PullRequestStates,
    confirmed: bool,
    actor: Principal,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let tree = tree::lock_subtree(&mut tx, task_id).await?;
    let plan = closing::plan_closing(
        &mut tx,
        task_id,
        tree,
        TaskEvent::MarkedDone(DoneBy::Board),
        states,
    )
    .await?;
    // Apply everything for real: the root's event refuses a task that can't be marked done
    // (`Conflict`) before any confirmation is decided, and a transaction that is rolled back
    // below writes nothing — PostgreSQL notifications are transactional too.
    closing::apply_plan(&mut tx, &plan, &actor).await?;
    if !confirmed && (!plan.cancelled.is_empty() || !plan.unknown.is_empty()) {
        return Err(DbError::ConfirmClosing {
            cancelled: plan.cancelled,
            unknown: plan.unknown,
        });
    }
    tx.commit().await?;
    Ok(())
}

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
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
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
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
    login: &str,
    actor: &Principal,
    states: &PullRequestStates,
) -> Result<bool, DbError> {
    // The subtree lock comes first (design D7): the run rows of the root and its descendants
    // ordered by id, then their task rows, so a run end of a descendant cannot deadlock with
    // the closing.
    let tree = tree::lock_subtree(tx, task_id).await?;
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

/// A board member stops the active run of a task (design D1). The run gets the stop marker; a
/// connected run (`preparing`, `running`, `awaiting_input`) also becomes `finalizing`, which makes
/// the replica holding its stream send `Cancel`. A run that is not connected yet is torn down by
/// the scheduler, which follows `run_changed`. The task becomes `waiting` when the run reports.
/// Audited as `run.stop`. Stopping a stopped run changes nothing; a task without an active run
/// is rejected with [`DbError::Conflict`].
pub async fn stop_run(pool: &PgPool, task_id: TaskId, actor: Principal) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    lock_runs_then_task(&mut tx, task_id).await?;
    if let Some(run_id) = request_stop_tx(&mut tx, task_id, StopScope::ActiveOnly).await? {
        let entry = NewAuditEntry::new(actor, Vec::new(), "run.stop", "run", run_id.to_string())
            .with_details(&serde_json::json!({ "task_id": task_id }))?;
        write_audit_entry(&mut *tx, &entry).await?;
    } else if !has_active_run(&mut tx, task_id).await? {
        return Err(DbError::Conflict("the task has no active run".into()));
    }
    tx.commit().await?;
    Ok(())
}

/// A board member interrupts the running turn of the task's active run: audits `run.interrupt`
/// and notifies `Notification::RunInterrupt` with the actor's name and the open turn's id, which
/// the replica holding the run's stream turns into `Interrupt`. Nothing is stored, so only a
/// `running` run whose last persisted turn event is a `TurnStarted` qualifies (the run stays
/// `running` after `TurnEnded` while the runtime pushes); anything else is
/// [`DbError::NoTurnRunning`] and changes nothing.
pub async fn interrupt_turn(
    pool: &PgPool,
    task_id: TaskId,
    actor: Principal,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    lock_runs_then_task(&mut tx, task_id).await?;
    let run = sqlx::query_scalar!(
        "SELECT id FROM runs WHERE task_id = $1 AND state = 'running'",
        task_id.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?;
    let run_id = RunId::from_uuid(run.ok_or(DbError::NoTurnRunning)?);
    // The run stays `running` after `TurnEnded` while the runtime pushes: only a turn that is
    // open (its `TurnStarted` is the last turn event) can be interrupted, and only that one.
    let turn_id = open_turn_id(&mut tx, run_id)
        .await?
        .ok_or(DbError::NoTurnRunning)?;
    let by = actor.display_name().to_string();
    let entry = NewAuditEntry::new(
        actor,
        Vec::new(),
        "run.interrupt",
        "run",
        run_id.to_string(),
    )
    .with_details(&serde_json::json!({ "task_id": task_id }))?;
    write_audit_entry(&mut *tx, &entry).await?;
    publish(
        &mut *tx,
        &Notification::RunInterrupt {
            run_id,
            by,
            turn_id,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The `turn_id` of the run's last persisted turn event if that is a `TurnStarted`.
async fn open_turn_id(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run_id: RunId,
) -> Result<Option<String>, DbError> {
    let last = sqlx::query!(
        r#"SELECT kind, turn_id FROM transcript_items
         WHERE run_id = $1 AND kind IN ('turn_started', 'turn_ended')
         ORDER BY id DESC LIMIT 1"#,
        run_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(match last {
        Some(last) if last.kind == "turn_started" => Some(last.turn_id).filter(|id| !id.is_empty()),
        _ => None,
    })
}

/// A board member cancels a task (design D2): one transaction sets `cancelled`, discards the
/// undelivered messages, closes the pending requests (`task-cancelled`), stops the active run
/// as in [`stop_run`] and audits `task.cancel`. The same happens to each descendant that is not
/// `completed`, `failed` or `cancelled` (`task-tree` "Cancelling a subtree", `tree::cancel_subtree`).
/// A `completed` or `cancelled` task is rejected with [`DbError::Conflict`]. The PR and the issue
/// are not touched.
pub async fn cancel_task(pool: &PgPool, task_id: TaskId, actor: Principal) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    tree::cancel_subtree(&mut tx, task_id, &actor).await?;
    tx.commit().await?;
    Ok(())
}

/// Records what a run that ended reported for its task: the harness session (kept if empty) and
/// whether the task branch diverged (sticky).
pub(crate) async fn record_run_report(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    harness_session_id: &str,
    diverged: bool,
) -> Result<(), DbError> {
    sqlx::query!(
        r#"
        UPDATE tasks SET
            harness_session_id = CASE WHEN $2 <> '' THEN $2 ELSE harness_session_id END,
            diverged = diverged OR $3, updated_at = now()
        WHERE id = $1
        "#,
        task_id.as_uuid(),
        harness_session_id,
        diverged
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub(crate) async fn has_active_run(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM runs
         WHERE task_id = $1 AND state <> ALL($2)) AS "active!""#,
        task_id.as_uuid(),
        &state_list(RunState::TERMINAL),
    )
    .fetch_one(&mut **tx)
    .await?)
}

/// Asks a persona to name a task that has no title from a person.
pub(crate) fn ask_for_title() -> String {
    format!(
        "Before you start, call the `set_task_title` tool with a short title (at most {TITLE_MAX_CHARS} characters) for this task."
    )
}

async fn set_title_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
    title: &str,
    source: TitleSource,
) -> Result<bool, DbError> {
    let title = sanitize_title(title).ok_or_else(|| DbError::InvalidData("empty title".into()))?;
    let changed = sqlx::query!(
        "UPDATE tasks SET title = $2, title_source = $3, updated_at = now()
         WHERE id = $1 AND CASE $3
             WHEN 'user' THEN TRUE
             WHEN 'generated' THEN title_source IN ('placeholder', 'agent')
             WHEN 'agent' THEN title_source = 'placeholder'
             ELSE FALSE
         END",
        task_id.as_uuid(),
        &title,
        source.as_str(),
    )
    .execute(&mut **tx)
    .await?
    .rows_affected()
        > 0;
    if changed {
        publish(&mut **tx, &Notification::TaskChanged { task_id }).await?;
    }
    Ok(changed)
}

mod closing;
mod tree;
pub use closing::{ClosingCancel, ClosingCancelReason};
pub use tree::{
    BaseTask, DelegationLimit, OpenSubtask, SubtaskToMerge, base_branch, base_task,
    lock_task_status, merge_closing_pending, open_subtasks, pr_numbers_to_ask, subtask_to_merge,
};

#[cfg(test)]
pub(crate) mod tests;
