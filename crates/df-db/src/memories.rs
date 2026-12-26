//! Agent memory: the memories of a project, their history and the rules of every write
//! (`specs/agent-memory/spec.md`, iter6-agent-memory design D1, D2, D6, D8, D12).
//!
//! Every write is one transaction that locks the memory (and for a create the scope, and for an
//! agent the run), checks the rules, changes the memory, adds a row to its history
//! (`memory_changes`) and writes the audit entry. A rejected write changes and audits nothing.
//! Lock order: memory, scope, run.

use df_core::memory::{
    Author, MemoryId, MemoryReason, MemoryScope, MemoryText, PERSONA_SCOPE_LIMIT,
    PROJECT_SCOPE_LIMIT, RUN_WRITE_LIMIT,
};
use df_core::{PersonaId, Principal, ProjectId, RunId, TaskId, UserId};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use thiserror::Error;
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::Actor;
use crate::pool::DbError;

mod context;
mod read;
mod undo;

pub use context::{
    RunMemory, RunMemoryContext, ensure_run_memory_context, run_memories_of_runs,
    run_memory_context,
};
pub use read::{
    AuthorFilter, ChangeAction, MemoryChange, MemoryFilter, ScopeFilter, Visibility,
    deleted_task_ids, get, history, list, recall_ids, recall_search, visible,
};
pub use undo::{
    ChangeLabel, RunInfo, RunMemoryChange, SkipReason, UndoEntry, UndoOutcome, UndoReport,
    run_changes, run_changes_of_runs, run_info, undo_run,
};

/// Who wrote a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProvenanceKind {
    Agent,
    Human,
}

impl ProvenanceKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Human => "human",
        }
    }
}

/// The creation or a change of a memory: for an agent its persona, task and run, for a human the
/// user, with the names the readers show. A reference is `None` once its row is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub kind: ProvenanceKind,
    #[serde(default)]
    pub persona_id: Option<Uuid>,
    #[serde(default)]
    pub persona_name: Option<String>,
    #[serde(default)]
    pub task_id: Option<Uuid>,
    #[serde(default)]
    pub task_key: Option<String>,
    /// Whether the task is a task or a chat, for the link of the task.
    #[serde(default)]
    pub task_kind: Option<df_core::TaskKind>,
    #[serde(default)]
    pub run_id: Option<Uuid>,
    #[serde(default)]
    pub run_number: Option<i64>,
    #[serde(default)]
    pub user_id: Option<Uuid>,
    #[serde(default)]
    pub user_name: Option<String>,
    /// The task was deleted; filled at read time, never stored (`task-retention` 7.3).
    #[serde(default, skip_serializing)]
    pub task_deleted: bool,
}

impl Provenance {
    /// The author as the block, `recall` and the UI name it.
    pub fn author(&self) -> Author {
        match self.kind {
            ProvenanceKind::Agent => Author::Agent {
                persona: self.persona_name.clone(),
                task: self.task_key.clone(),
                run: self.run_number,
            },
            ProvenanceKind::Human => Author::Human {
                name: self.user_name.clone(),
            },
        }
    }
}

/// A memory with the names of its scope and provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRow {
    pub id: MemoryId,
    pub project_id: ProjectId,
    pub project_key: String,
    pub scope: MemoryScope,
    pub persona_id: Option<PersonaId>,
    pub persona_name: Option<String>,
    pub summary: String,
    pub content: String,
    pub pinned: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub created_by: Provenance,
    pub updated_by: Provenance,
}

impl MemoryRow {
    /// Pinned, or created or last changed by a human: agents cannot replace or forget it.
    pub fn protected(&self) -> bool {
        self.pinned
            || self.created_by.kind == ProvenanceKind::Human
            || self.updated_by.kind == ProvenanceKind::Human
    }

    /// The author line: the last changer, and the creator when someone else created it.
    pub fn author_line(&self) -> String {
        df_core::memory::AuthorLine::new(&self.updated_by.author(), &self.created_by.author())
            .to_string()
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            summary: self.summary.clone(),
            content: self.content.clone(),
            pinned: self.pinned,
            scope: self.scope,
            persona_id: self.persona_id.map(|p| p.as_uuid()),
            persona_name: self.persona_name.clone(),
            created_at: self.created_at,
            created_by: self.created_by.clone(),
            updated_at: self.updated_at,
            updated_by: self.updated_by.clone(),
        }
    }
}

/// A memory as the history stores it before and after a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub summary: String,
    pub content: String,
    pub pinned: bool,
    pub scope: MemoryScope,
    pub persona_id: Option<Uuid>,
    #[serde(default)]
    pub persona_name: Option<String>,
    pub created_at: Timestamp,
    pub created_by: Provenance,
    pub updated_at: Timestamp,
    pub updated_by: Provenance,
}

/// A memory to create. `persona` is the persona of a persona-scope memory.
#[derive(Debug, Clone, Copy)]
pub struct NewMemory<'a> {
    pub project: ProjectId,
    pub persona: Option<PersonaId>,
    pub text: &'a MemoryText,
    pub pinned: bool,
}

/// Why a memory write is refused; nothing is stored then.
#[derive(Debug, Error)]
pub enum MemoryWriteError {
    /// Unknown id, or a memory outside the scopes of the agent (the same answer).
    #[error("memory {0} was not found")]
    NotFound(MemoryId),
    #[error("memory {0} is protected; ask a human to change it")]
    Protected(MemoryId),
    #[error(
        "the {scope} scope holds {limit} memories, the most it can; replace or forget a memory first"
    )]
    ScopeFull { scope: MemoryScope, limit: i64 },
    #[error("a run can make at most {0} memory writes; the rest has to wait for the next run")]
    RunLimit(i64),
    #[error("memory is off for this project")]
    MemoryOff,
    #[error("{0}")]
    Forbidden(&'static str),
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for MemoryWriteError {
    fn from(error: sqlx::Error) -> Self {
        Self::Db(error.into())
    }
}

impl From<serde_json::Error> for MemoryWriteError {
    fn from(error: serde_json::Error) -> Self {
        Self::Db(error.into())
    }
}

/// Who writes: an agent of a run, or a board member.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Writer {
    Agent {
        persona: PersonaId,
        task: TaskId,
        run: RunId,
    },
    Human {
        user: UserId,
    },
}

/// The columns of a provenance group in the order the SQL binds them.
pub(crate) struct Group {
    kind: &'static str,
    persona: Option<Uuid>,
    task: Option<Uuid>,
    run: Option<Uuid>,
    user: Option<Uuid>,
}

impl Writer {
    fn of(principal: &Principal) -> Result<Self, MemoryWriteError> {
        match principal {
            Principal::Agent {
                persona_id,
                run_id: Some(run),
                task_id,
                ..
            } => Ok(Self::Agent {
                persona: *persona_id,
                task: *task_id,
                run: *run,
            }),
            Principal::Human { user_id, .. } => Ok(Self::Human { user: *user_id }),
            _ => Err(MemoryWriteError::Forbidden(
                "only the agent of a run and board members write memories",
            )),
        }
    }

    fn group(self) -> Group {
        match self {
            Self::Agent { persona, task, run } => Group {
                kind: ProvenanceKind::Agent.as_str(),
                persona: Some(persona.as_uuid()),
                task: Some(task.as_uuid()),
                run: Some(run.as_uuid()),
                user: None,
            },
            Self::Human { user } => Group {
                kind: ProvenanceKind::Human.as_str(),
                persona: None,
                task: None,
                run: None,
                user: Some(user.as_uuid()),
            },
        }
    }
}

/// A new memory, or an existing one with a changed pin.
pub async fn create(
    pool: &PgPool,
    actor: Actor<'_>,
    new: &NewMemory<'_>,
) -> Result<MemoryRow, MemoryWriteError> {
    let writer = Writer::of(actor.principal)?;
    let mut tx = pool.begin().await?;
    if let Writer::Agent { persona, task, .. } = writer {
        let project = agent_project(&mut tx, task).await?;
        if new.project != project || new.persona.is_some_and(|p| p != persona) {
            return Err(MemoryWriteError::Forbidden(
                "an agent writes to the project scope of its run's project and to its own persona scope",
            ));
        }
        ensure_memory_on(&mut tx, project).await?;
    }
    lock_scope(&mut tx, new.project, new.persona).await?;
    ensure_room(&mut tx, new.project, new.persona).await?;
    ensure_run_budget(&mut tx, writer).await?;
    let id = insert_new(&mut tx, writer, new).await?;
    let created = existing(&mut tx, id).await?;
    record(
        &mut tx,
        writer,
        &created,
        (ChangeAction::Create, None, Some(created.snapshot())),
    )
    .await?;
    audit(
        &mut tx,
        actor,
        "memory.create",
        &created,
        json!({"summary": created.summary, "content": created.content}),
    )
    .await?;
    let created = if new.pinned {
        apply_pin(&mut tx, actor, writer, &created, true).await?
    } else {
        created
    };
    tx.commit().await?;
    Ok(created)
}

/// Replaces summary and content of memory `id`. An agent may do it for an unprotected memory of
/// its scopes only; the scope never changes.
pub async fn replace(
    pool: &PgPool,
    actor: Actor<'_>,
    id: MemoryId,
    text: &MemoryText,
) -> Result<MemoryRow, MemoryWriteError> {
    let writer = Writer::of(actor.principal)?;
    let mut tx = pool.begin().await?;
    lock_memory(&mut tx, id).await?;
    let before = writable(&mut tx, writer, id).await?;
    let after = apply_text(&mut tx, actor, writer, &before, text).await?;
    tx.commit().await?;
    Ok(after)
}

/// Deletes memory `id`; `reason` is recorded in the history and the audit entry. An agent may do
/// it for an unprotected memory of its scopes only.
pub async fn delete(
    pool: &PgPool,
    actor: Actor<'_>,
    id: MemoryId,
    reason: Option<&MemoryReason>,
) -> Result<(), MemoryWriteError> {
    let writer = Writer::of(actor.principal)?;
    let mut tx = pool.begin().await?;
    lock_memory(&mut tx, id).await?;
    let before = writable(&mut tx, writer, id).await?;
    apply_delete(
        &mut tx,
        actor,
        writer,
        &before,
        reason.map(MemoryReason::as_str),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Pins or unpins memory `id`. Only board members do.
pub async fn set_pinned(
    pool: &PgPool,
    actor: Actor<'_>,
    id: MemoryId,
    pinned: bool,
) -> Result<MemoryRow, MemoryWriteError> {
    let writer = board_member(actor)?;
    let mut tx = pool.begin().await?;
    lock_memory(&mut tx, id).await?;
    let before = existing(&mut tx, id).await?;
    let after = apply_pin(&mut tx, actor, writer, &before, pinned).await?;
    tx.commit().await?;
    Ok(after)
}

/// A board member's save of the edit form: new summary and content, and the pin, in one
/// transaction. A change of both writes an update and a pin entry; nothing changed writes
/// nothing.
pub async fn edit(
    pool: &PgPool,
    actor: Actor<'_>,
    id: MemoryId,
    text: &MemoryText,
    pinned: bool,
) -> Result<MemoryRow, MemoryWriteError> {
    let writer = board_member(actor)?;
    let mut tx = pool.begin().await?;
    lock_memory(&mut tx, id).await?;
    let mut row = existing(&mut tx, id).await?;
    if row.summary != text.summary() || row.content != text.content() {
        row = apply_text(&mut tx, actor, writer, &row, text).await?;
    }
    if row.pinned != pinned {
        row = apply_pin(&mut tx, actor, writer, &row, pinned).await?;
    }
    tx.commit().await?;
    Ok(row)
}

fn board_member(actor: Actor<'_>) -> Result<Writer, MemoryWriteError> {
    match Writer::of(actor.principal)? {
        writer @ Writer::Human { .. } => Ok(writer),
        Writer::Agent { .. } => Err(MemoryWriteError::Forbidden(
            "only board members pin memories and edit them in the UI",
        )),
    }
}

/// Turns memory on or off for the project; board members only. Audited as `project.update`.
pub async fn set_memory_enabled(
    pool: &PgPool,
    actor: Actor<'_>,
    project: ProjectId,
    enabled: bool,
) -> Result<(), MemoryWriteError> {
    board_member(actor)?;
    let mut tx = pool.begin().await?;
    let row = sqlx::query!(
        r#"
        UPDATE projects p SET memory_enabled = $2, updated_at = now()
        FROM (SELECT id, memory_enabled FROM projects WHERE id = $1 FOR UPDATE) old
        WHERE p.id = old.id
        RETURNING p.key, old.memory_enabled AS "was!"
        "#,
        project.as_uuid(),
        enabled
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = row.filter(|row| row.was != enabled) {
        let entry = NewAuditEntry::new(
            actor.principal.clone(),
            actor.roles.to_vec(),
            "project.update",
            "project",
            row.key,
        )
        .with_details(&json!({
            "before": {"memory_enabled": row.was},
            "after": {"memory_enabled": enabled},
        }))?;
        write_audit_entry(&mut *tx, &entry).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Whether memory is on for the project.
pub async fn memory_enabled(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT memory_enabled FROM projects WHERE id = $1",
        project.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    .unwrap_or(false))
}

// Locks and checks.

pub(crate) async fn lock_memory(
    tx: &mut Transaction<'_, Postgres>,
    id: MemoryId,
) -> Result<(), DbError> {
    advisory_lock(tx, format!("memory:{id}")).await
}

pub(crate) async fn lock_scope(
    tx: &mut Transaction<'_, Postgres>,
    project: ProjectId,
    persona: Option<PersonaId>,
) -> Result<(), DbError> {
    let scope = persona.map_or_else(|| "project".to_owned(), |p| p.to_string());
    advisory_lock(tx, format!("memory-scope:{project}:{scope}")).await
}

async fn advisory_lock(tx: &mut Transaction<'_, Postgres>, key: String) -> Result<(), DbError> {
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))", key)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The project of the task of an agent's run.
async fn agent_project(
    tx: &mut Transaction<'_, Postgres>,
    task: TaskId,
) -> Result<ProjectId, MemoryWriteError> {
    sqlx::query_scalar!("SELECT project_id FROM tasks WHERE id = $1", task.as_uuid())
        .fetch_optional(&mut **tx)
        .await?
        .map(ProjectId::from_uuid)
        .ok_or(MemoryWriteError::Forbidden(
            "the task of the run does not exist",
        ))
}

async fn ensure_memory_on(
    tx: &mut Transaction<'_, Postgres>,
    project: ProjectId,
) -> Result<(), MemoryWriteError> {
    if memory_enabled(&mut **tx, project).await? {
        Ok(())
    } else {
        Err(MemoryWriteError::MemoryOff)
    }
}

/// Fails when the scope holds its limit. The caller holds the lock of the scope.
pub(crate) async fn ensure_room(
    tx: &mut Transaction<'_, Postgres>,
    project: ProjectId,
    persona: Option<PersonaId>,
) -> Result<(), MemoryWriteError> {
    let held = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM memories
           WHERE project_id = $1 AND persona_id IS NOT DISTINCT FROM $2"#,
        project.as_uuid(),
        persona.map(|p| p.as_uuid())
    )
    .fetch_one(&mut **tx)
    .await?;
    let (scope, limit) = scope_limit(persona);
    if held >= limit {
        return Err(MemoryWriteError::ScopeFull { scope, limit });
    }
    Ok(())
}

pub(crate) const fn scope_limit(persona: Option<PersonaId>) -> (MemoryScope, i64) {
    if persona.is_some() {
        (MemoryScope::Persona, PERSONA_SCOPE_LIMIT)
    } else {
        (MemoryScope::Project, PROJECT_SCOPE_LIMIT)
    }
}

/// Fails when the agent's run made [`RUN_WRITE_LIMIT`] successful writes. Rejected calls leave no
/// history row, so they do not count.
async fn ensure_run_budget(
    tx: &mut Transaction<'_, Postgres>,
    writer: Writer,
) -> Result<(), MemoryWriteError> {
    let Writer::Agent { run, .. } = writer else {
        return Ok(());
    };
    advisory_lock(tx, format!("memory-run:{run}")).await?;
    let written = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM memory_changes
           WHERE run_id = $1 AND action IN ('create', 'update', 'delete')"#,
        run.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    if written >= RUN_WRITE_LIMIT {
        return Err(MemoryWriteError::RunLimit(RUN_WRITE_LIMIT));
    }
    Ok(())
}

/// The memory `id`, which must exist. The caller holds its lock.
pub(crate) async fn existing(
    tx: &mut Transaction<'_, Postgres>,
    id: MemoryId,
) -> Result<MemoryRow, MemoryWriteError> {
    get(&mut **tx, id)
        .await?
        .ok_or(MemoryWriteError::NotFound(id))
}

/// The memory `id` as `writer` may change it: an agent only in its scopes, and only if it is not
/// protected, while memory is on and its run has writes left.
async fn writable(
    tx: &mut Transaction<'_, Postgres>,
    writer: Writer,
    id: MemoryId,
) -> Result<MemoryRow, MemoryWriteError> {
    let Writer::Agent { persona, task, .. } = writer else {
        return existing(tx, id).await;
    };
    let project = agent_project(tx, task).await?;
    ensure_memory_on(tx, project).await?;
    ensure_run_budget(tx, writer).await?;
    let row = existing(tx, id).await?;
    let in_scope = row.project_id == project && row.persona_id.is_none_or(|owner| owner == persona);
    if !in_scope {
        return Err(MemoryWriteError::NotFound(id));
    }
    if row.protected() {
        return Err(MemoryWriteError::Protected(id));
    }
    Ok(row)
}

// Changes: each updates the memory, then writes its history row and its audit entry.

async fn insert_new(
    tx: &mut Transaction<'_, Postgres>,
    writer: Writer,
    new: &NewMemory<'_>,
) -> Result<MemoryId, MemoryWriteError> {
    let by = writer.group();
    let id = sqlx::query_scalar!(
        r#"
        INSERT INTO memories
            (project_id, persona_id, summary, content,
             created_by_kind, created_by_persona_id, created_by_task_id, created_by_run_id,
             created_by_user_id,
             updated_by_kind, updated_by_persona_id, updated_by_task_id, updated_by_run_id,
             updated_by_user_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $5, $6, $7, $8, $9)
        RETURNING id
        "#,
        new.project.as_uuid(),
        new.persona.map(|p| p.as_uuid()),
        new.text.summary(),
        new.text.content(),
        by.kind,
        by.persona,
        by.task,
        by.run,
        by.user
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(MemoryId::new(id))
}

pub(crate) async fn apply_text(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    writer: Writer,
    before: &MemoryRow,
    text: &MemoryText,
) -> Result<MemoryRow, MemoryWriteError> {
    let by = writer.group();
    sqlx::query!(
        r#"
        UPDATE memories
        SET summary = $2, content = $3, updated_at = now(),
            updated_by_kind = $4, updated_by_persona_id = $5, updated_by_task_id = $6,
            updated_by_run_id = $7, updated_by_user_id = $8
        WHERE id = $1
        "#,
        before.id.get(),
        text.summary(),
        text.content(),
        by.kind,
        by.persona,
        by.task,
        by.run,
        by.user
    )
    .execute(&mut **tx)
    .await?;
    let after = existing(tx, before.id).await?;
    record(
        tx,
        writer,
        &after,
        (
            ChangeAction::Update,
            Some(before.snapshot()),
            Some(after.snapshot()),
        ),
    )
    .await?;
    audit(
        tx,
        actor,
        "memory.update",
        &after,
        json!({
            "before": {"summary": before.summary, "content": before.content},
            "after": {"summary": after.summary, "content": after.content},
        }),
    )
    .await?;
    Ok(after)
}

async fn apply_pin(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    writer: Writer,
    before: &MemoryRow,
    pinned: bool,
) -> Result<MemoryRow, MemoryWriteError> {
    if before.pinned == pinned {
        return Ok(before.clone());
    }
    sqlx::query!(
        "UPDATE memories SET pinned = $2 WHERE id = $1",
        before.id.get(),
        pinned
    )
    .execute(&mut **tx)
    .await?;
    let after = existing(tx, before.id).await?;
    let (action, name) = if pinned {
        (ChangeAction::Pin, "memory.pin")
    } else {
        (ChangeAction::Unpin, "memory.unpin")
    };
    record(
        tx,
        writer,
        &after,
        (action, Some(before.snapshot()), Some(after.snapshot())),
    )
    .await?;
    audit(tx, actor, name, &after, json!({})).await?;
    Ok(after)
}

pub(crate) async fn apply_delete(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    writer: Writer,
    before: &MemoryRow,
    reason: Option<&str>,
) -> Result<(), MemoryWriteError> {
    sqlx::query!("DELETE FROM memories WHERE id = $1", before.id.get())
        .execute(&mut **tx)
        .await?;
    let by = writer.group();
    insert_change(
        tx,
        before,
        &by,
        (ChangeAction::Delete, Some(before.snapshot()), None),
        reason,
    )
    .await?;
    let mut details = json!({"summary": before.summary, "content": before.content});
    if let (Some(reason), Some(object)) = (reason, details.as_object_mut()) {
        object.insert("reason".into(), json!(reason));
    }
    audit(tx, actor, "memory.delete", before, details).await
}

/// Adds the history row of a change of `row`'s memory by `writer`.
async fn record(
    tx: &mut Transaction<'_, Postgres>,
    writer: Writer,
    row: &MemoryRow,
    change: (ChangeAction, Option<Snapshot>, Option<Snapshot>),
) -> Result<(), MemoryWriteError> {
    insert_change(tx, row, &writer.group(), change, None).await
}

async fn insert_change(
    tx: &mut Transaction<'_, Postgres>,
    row: &MemoryRow,
    by: &Group,
    (action, before, after): (ChangeAction, Option<Snapshot>, Option<Snapshot>),
    reason: Option<&str>,
) -> Result<(), MemoryWriteError> {
    let before = before.map(|s| serde_json::to_value(&s)).transpose()?;
    let after = after.map(|s| serde_json::to_value(&s)).transpose()?;
    sqlx::query!(
        r#"
        INSERT INTO memory_changes
            (project_id, memory_id, action, before, after, actor_kind, persona_id, task_id,
             run_id, user_id, reason)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        "#,
        row.project_id.as_uuid(),
        row.id.get(),
        action.as_str(),
        before,
        after,
        by.kind,
        by.persona,
        by.task,
        by.run,
        by.user,
        reason
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Writes the audit entry of `action` for `row`: resource `memory`, the memory id as resource id,
/// project key and scope (with persona) in the details next to `extra`.
pub(crate) async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    action: &str,
    row: &MemoryRow,
    extra: Value,
) -> Result<(), MemoryWriteError> {
    let mut details = json!({"project": row.project_key, "scope": row.scope.as_str()});
    if let (Some(persona), Some(object)) = (&row.persona_name, details.as_object_mut()) {
        object.insert("persona".into(), json!(persona));
    }
    if let (Some(extra), Some(object)) = (extra.as_object(), details.as_object_mut()) {
        object.extend(extra.clone());
    }
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        action,
        "memory",
        row.id.to_string(),
    )
    .with_details(&details)?;
    write_audit_entry(&mut **tx, &entry).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
