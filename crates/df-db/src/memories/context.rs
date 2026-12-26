//! The memory block a run got at its first `Assign` (`specs/agent-memory/spec.md`, "Memory block
//! fixed per run"; design D5, D14): rendered once, stored with the ids and counts of what is in
//! it, and answered unchanged on every later call and to a concurrent first call.

use std::collections::HashMap;

use df_core::RunId;
use df_core::memory::MemoryId;
use df_core::memory::block::{BlockMemory, render};
use df_proto::transcript::v1::{FactoryActivity, MemoryLoaded, factory_activity};
use sqlx::PgExecutor;
use uuid::Uuid;

use super::{MemoryRow, RunMemoryChange, Visibility, run_changes_of_runs, visible};
use crate::pool::DbError;
use crate::transcript::{ItemWriter, factory_event, lock_run_and_task};

/// Source key of the run's memory-loaded event: it is stored once per run.
const MEMORY_LOADED_KEY: &str = "memory-loaded";

/// What the run got: the block (empty when it got none) and the setting it started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunMemoryContext {
    pub block: String,
    /// The memories in the block.
    pub memory_ids: Vec<MemoryId>,
    /// The project's memory switch at the run's first `Assign`.
    pub memory_on: bool,
    pub pinned: u32,
    pub indexed: u32,
    pub left_out: u32,
}

struct ContextRecord {
    block: String,
    memory_ids: Vec<i64>,
    memory_on: bool,
    pinned: i32,
    indexed: i32,
    left_out: i32,
}

impl From<ContextRecord> for RunMemoryContext {
    fn from(record: ContextRecord) -> Self {
        let count = |n: i32| u32::try_from(n).unwrap_or_default();
        Self {
            block: record.block,
            memory_ids: record.memory_ids.into_iter().map(MemoryId::new).collect(),
            memory_on: record.memory_on,
            pinned: count(record.pinned),
            indexed: count(record.indexed),
            left_out: count(record.left_out),
        }
    }
}

/// The stored record of `run`, if it already got its first `Assign`.
pub async fn run_memory_context(
    executor: impl PgExecutor<'_>,
    run: RunId,
) -> Result<Option<RunMemoryContext>, DbError> {
    Ok(sqlx::query_as!(
        ContextRecord,
        r#"SELECT block, memory_ids, memory_on, pinned, indexed, left_out
           FROM run_memory_context WHERE run_id = $1"#,
        run.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    .map(RunMemoryContext::from))
}

/// What the "Memory" section of a run shows: what the run got at its start and what it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunMemory {
    pub pinned: u32,
    pub indexed: u32,
    pub left_out: u32,
    /// The run got a memory block (it is stored and can be shown).
    pub has_block: bool,
    /// The memories the run created, replaced or deleted.
    pub changes: Vec<RunMemoryChange>,
}

/// The counts of a stored record, without the block text the run list does not show.
struct ContextCountsRecord {
    run_id: Uuid,
    pinned: i32,
    indexed: i32,
    left_out: i32,
    has_block: bool,
}

/// The memory sections of the runs of `run_ids`, by run id; a run that got no record and changed
/// nothing has no entry, which shows no section.
pub async fn run_memories_of_runs(
    executor: impl PgExecutor<'_> + Copy,
    run_ids: &[Uuid],
) -> Result<HashMap<Uuid, RunMemory>, DbError> {
    let records = sqlx::query_as!(
        ContextCountsRecord,
        r#"SELECT run_id AS "run_id!", pinned, indexed, left_out, block <> '' AS "has_block!"
           FROM run_memory_context WHERE run_id = ANY($1)"#,
        run_ids
    )
    .fetch_all(executor)
    .await?;
    let mut changes = run_changes_of_runs(executor, run_ids).await?;
    let count = |n: i32| u32::try_from(n).unwrap_or_default();
    let mut memories: HashMap<Uuid, RunMemory> = HashMap::new();
    for record in records {
        memories.insert(
            record.run_id,
            RunMemory {
                pinned: count(record.pinned),
                indexed: count(record.indexed),
                left_out: count(record.left_out),
                has_block: record.has_block,
                changes: changes.remove(&record.run_id).unwrap_or_default(),
            },
        );
    }
    for (run_id, run_changes) in changes {
        memories.insert(
            run_id,
            RunMemory {
                pinned: 0,
                indexed: 0,
                left_out: 0,
                has_block: false,
                changes: run_changes,
            },
        );
    }
    Ok(memories)
}

/// The record of `run`: the stored one, or, at the first call, the block of the run's project and
/// persona scopes (empty while memory is off), stored in the same transaction as the run's
/// memory-loaded transcript event when the block is not empty.
pub async fn ensure_run_memory_context(
    pool: &sqlx::PgPool,
    run: RunId,
) -> Result<RunMemoryContext, DbError> {
    if let Some(stored) = run_memory_context(pool, run).await? {
        return Ok(stored);
    }
    let mut tx = pool.begin().await?;
    let scope = sqlx::query!(
        r#"SELECT t.id AS task_id, t.project_id, t.persona_id, p.key AS project_key,
                  p.memory_enabled
           FROM runs r JOIN tasks t ON t.id = r.task_id JOIN projects p ON p.id = t.project_id
           WHERE r.id = $1"#,
        run.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::InvalidData(format!("run {run} does not exist")))?;
    let task = df_core::TaskId::from_uuid(scope.task_id);
    // The run row first, so two concurrent first calls queue and the second one reads the first's
    // record.
    let lock = lock_run_and_task(&mut tx, run, task).await?;
    if let Some(stored) = run_memory_context(&mut *tx, run).await? {
        return Ok(stored);
    }
    let block = if scope.memory_enabled {
        let rows = visible(
            &mut *tx,
            Visibility {
                project: df_core::ProjectId::from_uuid(scope.project_id),
                persona: df_core::PersonaId::from_uuid(scope.persona_id),
            },
        )
        .await?;
        let memories: Vec<BlockMemory> = rows.iter().map(block_memory).collect();
        render(&scope.project_key, &memories)
    } else {
        df_core::memory::block::MemoryBlock::default()
    };
    let ids: Vec<i64> = block.ids.iter().map(|id| id.get()).collect();
    let count = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    let inserted = sqlx::query!(
        r#"
        INSERT INTO run_memory_context (run_id, block, memory_ids, memory_on, pinned, indexed, left_out)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (run_id) DO NOTHING
        "#,
        run.as_uuid(),
        block.text,
        &ids,
        scope.memory_enabled,
        count(block.pinned),
        count(block.indexed),
        count(block.left_out)
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if inserted && !block.text.is_empty() {
        let mut writer = ItemWriter::new(&lock);
        let event = factory_event(FactoryActivity {
            kind: Some(factory_activity::Kind::MemoryLoaded(MemoryLoaded {
                pinned: block.pinned,
                indexed: block.indexed,
                left_out: block.left_out,
            })),
        });
        writer
            .append_control(&mut tx, MEMORY_LOADED_KEY, &event)
            .await?;
        writer.finish(&mut tx).await?;
    }
    let stored = run_memory_context(&mut *tx, run).await?.ok_or_else(|| {
        DbError::InvalidData(format!("the memory record of run {run} is missing"))
    })?;
    tx.commit().await?;
    Ok(stored)
}

fn block_memory(row: &MemoryRow) -> BlockMemory {
    BlockMemory {
        id: row.id,
        scope: row.scope,
        persona: row.persona_name.clone(),
        summary: row.summary.clone(),
        content: row.content.clone(),
        pinned: row.pinned,
        changed_at: row.updated_at,
        last: row.updated_by.author(),
        creator: row.created_by.author(),
    }
}
