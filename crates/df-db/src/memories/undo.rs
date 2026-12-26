//! What a run changed in memory, and undo of it (`specs/agent-memory/spec.md`, "Undo a run's
//! memory changes", design D10).
//!
//! Per memory the run touched, undo goes back to its state before the run's first change: delete
//! it if the run created it, otherwise restore summary and content, re-creating it with its id and
//! creation provenance if the run deleted it. A memory with a change by anyone else after the
//! run's first change is skipped, decided by the change records and never by comparing content.
//! Each memory is its own transaction under the memory's lock, so no write can slip in between
//! the skip check and the revert.

use std::collections::HashMap;
use std::fmt;

use df_core::RunId;
use df_core::memory::{Author, MemoryId, MemoryScope, MemoryText, clean_display_name};
use jiff_sqlx::ToSqlx;
use sqlx::types::Json;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::ChangeAction;
use super::{
    MemoryRow, MemoryWriteError, Provenance, Snapshot, Writer, apply_delete, apply_text, audit,
    board_member, ensure_room, existing, lock_memory, lock_scope, record,
};
use crate::catalog::Actor;
use crate::pool::DbError;

/// What a run did to a memory, as the run view and the run filter label it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeLabel {
    /// The run created it (also when it changed it afterwards).
    Created,
    Replaced,
    /// The run deleted it.
    Deleted,
}

/// A memory a run created, replaced or deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunMemoryChange {
    pub memory: MemoryId,
    pub label: ChangeLabel,
    /// The last summary the memory had after the run's changes (before them for a delete).
    pub summary: String,
    /// The first history row of the run for this memory.
    first_change: i64,
}

struct RunChangeRecord {
    run_id: Uuid,
    memory_id: i64,
    first_change: i64,
    actions: Vec<String>,
    summary: Option<String>,
}

impl RunChangeRecord {
    /// The change with the label its actions give it.
    fn into_change(self) -> Result<RunMemoryChange, DbError> {
        let actions = self
            .actions
            .iter()
            .map(|action| action.parse::<ChangeAction>())
            .collect::<Result<Vec<_>, _>>()?;
        let label = if actions.contains(&ChangeAction::Create) {
            ChangeLabel::Created
        } else if actions.last() == Some(&ChangeAction::Delete) {
            ChangeLabel::Deleted
        } else {
            ChangeLabel::Replaced
        };
        Ok(RunMemoryChange {
            memory: MemoryId::new(self.memory_id),
            label,
            summary: self.summary.unwrap_or_default(),
            first_change: self.first_change,
        })
    }
}

/// The memories the runs of `run_ids` created, replaced or deleted, by run id, each run's in the
/// order of its first change.
pub async fn run_changes_of_runs(
    executor: impl PgExecutor<'_>,
    run_ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<RunMemoryChange>>, DbError> {
    let mut changes: HashMap<Uuid, Vec<RunMemoryChange>> = HashMap::new();
    for record in sqlx::query_as!(
        RunChangeRecord,
        r#"
        SELECT run_id AS "run_id!", memory_id AS "memory_id!", min(id) AS "first_change!",
               array_agg(action ORDER BY id) AS "actions!",
               (array_agg(COALESCE(after ->> 'summary', before ->> 'summary') ORDER BY id DESC))[1]
                   AS summary
        FROM memory_changes
        WHERE run_id = ANY($1) AND action IN ('create', 'update', 'delete')
        GROUP BY run_id, memory_id
        ORDER BY run_id, min(id)
        "#,
        run_ids
    )
    .fetch_all(executor)
    .await?
    {
        changes
            .entry(record.run_id)
            .or_default()
            .push(record.into_change()?);
    }
    Ok(changes)
}

/// The memories `run` created, replaced or deleted, in the order of its first change.
pub async fn run_changes(
    executor: impl PgExecutor<'_>,
    run: RunId,
) -> Result<Vec<RunMemoryChange>, DbError> {
    Ok(run_changes_of_runs(executor, &[run.as_uuid()])
        .await?
        .remove(&run.as_uuid())
        .unwrap_or_default())
}

/// A run as the Memory tab names it: its task, number and persona.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunInfo {
    pub task_key: String,
    pub task_kind: df_core::TaskKind,
    pub number: i64,
    pub persona_name: String,
}

/// The task, number and persona of `run`, if it exists.
pub async fn run_info(
    executor: impl PgExecutor<'_>,
    run: RunId,
) -> Result<Option<RunInfo>, DbError> {
    let Some(row) = sqlx::query!(
        r#"SELECT t.key, t.kind, r.number, p.display_name
           FROM runs r
           JOIN tasks t ON t.id = r.task_id
           JOIN personas p ON p.id = t.persona_id
           WHERE r.id = $1"#,
        run.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(RunInfo {
        task_key: row.key,
        task_kind: row.kind.parse()?,
        number: row.number,
        persona_name: row.display_name,
    }))
}

/// Why undo left a memory as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// Someone else changed it after the run's first change; the latest such actor.
    ChangedLater(Author),
    /// A re-creation would exceed the limit of the scope.
    ScopeFull {
        scope: MemoryScope,
        persona: Option<String>,
        limit: i64,
    },
    /// The persona of a persona-scope memory is deleted.
    PersonaDeleted,
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChangedLater(by) => write!(f, "changed later by {by}"),
            Self::ScopeFull {
                persona: Some(persona),
                limit,
                ..
            } => write!(
                f,
                "scope full, persona {} holds {limit} memories",
                clean_display_name(persona)
            ),
            Self::ScopeFull { scope, limit, .. } => {
                write!(f, "scope full, {scope} holds {limit} memories")
            }
            Self::PersonaDeleted => f.write_str("the persona of the memory is deleted"),
        }
    }
}

/// What undo did to one memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoOutcome {
    Undone,
    Skipped(SkipReason),
}

/// One memory of the run in the result of an undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoEntry {
    pub memory: MemoryId,
    pub summary: String,
    pub outcome: UndoOutcome,
}

/// The result of an undo, in the order of the run's first changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoReport {
    pub entries: Vec<UndoEntry>,
}

impl UndoReport {
    pub fn undone(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.outcome == UndoOutcome::Undone)
            .count()
    }

    pub fn skipped(&self) -> usize {
        self.entries.len() - self.undone()
    }
}

/// Undoes the memory changes of `run`; `actor` is the board member, who becomes the last changer
/// of every memory it touches.
pub async fn undo_run(
    pool: &PgPool,
    actor: Actor<'_>,
    run: RunId,
) -> Result<UndoReport, MemoryWriteError> {
    let writer = board_member(actor)?;
    let mut report = UndoReport::default();
    for change in run_changes(pool, run).await? {
        let outcome = undo_one(pool, actor, writer, run, &change).await?;
        report.entries.push(UndoEntry {
            memory: change.memory,
            summary: change.summary,
            outcome,
        });
    }
    Ok(report)
}

async fn undo_one(
    pool: &PgPool,
    actor: Actor<'_>,
    writer: Writer,
    run: RunId,
    change: &RunMemoryChange,
) -> Result<UndoOutcome, MemoryWriteError> {
    let mut tx = pool.begin().await?;
    lock_memory(&mut tx, change.memory).await?;
    if let Some(by) = changed_later_by(&mut tx, run, change).await? {
        return Ok(UndoOutcome::Skipped(SkipReason::ChangedLater(by.author())));
    }
    let before = sqlx::query_scalar!(
        r#"SELECT before AS "before: Json<Snapshot>" FROM memory_changes WHERE id = $1"#,
        change.first_change
    )
    .fetch_one(&mut *tx)
    .await?
    .map(|json| json.0);
    let current = match existing(&mut tx, change.memory).await {
        Ok(row) => Some(row),
        Err(MemoryWriteError::NotFound(_)) => None,
        Err(other) => return Err(other),
    };
    let outcome = match (before, current) {
        // The run created it: gone is what it was before.
        (None, Some(row)) => {
            apply_delete(&mut tx, actor, writer, &row, None).await?;
            UndoOutcome::Undone
        }
        (None, None) => UndoOutcome::Undone,
        (Some(before), Some(row)) => {
            restore(&mut tx, actor, writer, &row, &before).await?;
            UndoOutcome::Undone
        }
        (Some(before), None) => {
            match recreate(&mut tx, actor, writer, change.memory, &before).await? {
                Some(skipped) => UndoOutcome::Skipped(skipped),
                None => UndoOutcome::Undone,
            }
        }
    };
    if matches!(outcome, UndoOutcome::Undone) {
        tx.commit().await?;
    }
    Ok(outcome)
}

/// The latest change of the memory after the run's first one that another actor made.
async fn changed_later_by(
    tx: &mut Transaction<'_, Postgres>,
    run: RunId,
    change: &RunMemoryChange,
) -> Result<Option<Provenance>, MemoryWriteError> {
    Ok(sqlx::query_scalar!(
        r#"
        SELECT actor AS "actor!: Json<Provenance>" FROM memory_change_rows
        WHERE memory_id = $1 AND id > $2 AND run_id IS DISTINCT FROM $3
        ORDER BY id DESC LIMIT 1
        "#,
        change.memory.get(),
        change.first_change,
        run.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?
    .map(|json| json.0))
}

/// Sets summary and content of `row` back to `before`'s. It is a change by the board member also
/// when the text is the same, so the memory is protected afterwards.
async fn restore(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    writer: Writer,
    row: &MemoryRow,
    before: &Snapshot,
) -> Result<(), MemoryWriteError> {
    let text = MemoryText::parse(&before.summary, &before.content)
        .map_err(|e| DbError::InvalidData(format!("the stored memory is not valid: {e}")))?;
    apply_text(tx, actor, writer, row, &text).await?;
    Ok(())
}

/// Creates the deleted memory again with its id and creation provenance; the board member is
/// the last changer. `Some` is the reason it is not.
async fn recreate(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    writer: Writer,
    id: MemoryId,
    before: &Snapshot,
) -> Result<Option<SkipReason>, MemoryWriteError> {
    let persona = before.persona_id.map(df_core::PersonaId::from_uuid);
    if let Some(persona) = persona {
        let exists = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM personas WHERE id = $1) AS "exists!""#,
            persona.as_uuid()
        )
        .fetch_one(&mut **tx)
        .await?;
        if !exists {
            return Ok(Some(SkipReason::PersonaDeleted));
        }
    }
    let project = project_of(tx, id).await?;
    lock_scope(tx, project, persona).await?;
    match ensure_room(tx, project, persona).await {
        Ok(()) => {}
        Err(MemoryWriteError::ScopeFull { scope, limit }) => {
            return Ok(Some(SkipReason::ScopeFull {
                scope,
                persona: before.persona_name.clone(),
                limit,
            }));
        }
        Err(other) => return Err(other),
    }
    let created = &before.created_by;
    let by = writer.group();
    sqlx::query!(
        r#"
        INSERT INTO memories
            (id, project_id, persona_id, summary, content, pinned, created_at,
             created_by_kind, created_by_persona_id, created_by_task_id, created_by_run_id,
             created_by_user_id,
             updated_by_kind, updated_by_user_id)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                (SELECT id FROM personas WHERE id = $9), (SELECT id FROM tasks WHERE id = $10),
                (SELECT id FROM runs WHERE id = $11), (SELECT id FROM users WHERE id = $12),
                $13, $14)
        "#,
        id.get(),
        project.as_uuid(),
        persona.map(|p| p.as_uuid()),
        before.summary,
        before.content,
        before.pinned,
        before.created_at.to_sqlx(),
        created.kind.as_str(),
        created.persona_id,
        created.task_id,
        created.run_id,
        created.user_id,
        by.kind,
        by.user
    )
    .execute(&mut **tx)
    .await?;
    let row = existing(tx, id).await?;
    record(
        tx,
        writer,
        &row,
        (ChangeAction::Create, None, Some(row.snapshot())),
    )
    .await?;
    audit(
        tx,
        actor,
        "memory.create",
        &row,
        serde_json::json!({"summary": row.summary, "content": row.content}),
    )
    .await?;
    Ok(None)
}

/// The project a memory's history belongs to.
async fn project_of(
    tx: &mut Transaction<'_, Postgres>,
    id: MemoryId,
) -> Result<df_core::ProjectId, MemoryWriteError> {
    sqlx::query_scalar!(
        "SELECT project_id FROM memory_changes WHERE memory_id = $1 ORDER BY id LIMIT 1",
        id.get()
    )
    .fetch_optional(&mut **tx)
    .await?
    .map(df_core::ProjectId::from_uuid)
    .ok_or(MemoryWriteError::NotFound(id))
}
