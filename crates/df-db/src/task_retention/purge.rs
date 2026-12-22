//! The purge of a deleted task (change `task-retention`, design D5 step 2): the content tables
//! of design D2 are emptied in idempotent steps, each in its own transaction, so a stop or a
//! leader change resumes at the next scan. The scan of `df_orchestrator::TaskRetention` calls
//! these steps; the volume sits between them (design D5), and `blobs` stays untouched until the
//! contract release (design D6).

use df_core::{TaskId, TaskKey};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::ToSqlx;
use sqlx::PgPool;
use std::future::Future;

use crate::blob_store::{BlobKey, BlobStore, PgBlobStore};
use crate::pool::DbError;

/// The minimum age of a deletion before its task is purged (D5): an export that started before
/// the deletion ("Export first") finishes meanwhile, and a live export lease holds the task
/// anyway (D11).
pub const PURGE_DELAY: SignedDuration = SignedDuration::from_mins(15);

/// The age after which the sweep removes a stored blob key no row references (D13): it protects
/// a writer between its put and its metadata commit, which are milliseconds apart.
pub const SWEEP_AFTER: SignedDuration = SignedDuration::from_hours(24);

/// The rows of one purge batch (D5).
pub const BATCH_SIZE: i64 = 1000;

/// How long the scan keeps a lease row after its export ended before removing it (D11).
pub const LEASE_END_KEPT: SignedDuration = SignedDuration::from_hours(1);

/// A deleted task waiting for its purge, oldest deletion first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurgeCandidate {
    pub task_id: TaskId,
    pub key: TaskKey,
}

/// What a purge removed, for the log line of the scan (D10: the purge writes no audit entry).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PurgeCounts {
    pub transcript_items: u64,
    pub tool_calls: u64,
    pub usage_records: u64,
    pub messages: u64,
    pub summaries: u64,
    pub artifacts: u64,
    pub session_states: u64,
    pub mcp_calls: u64,
    pub agent_requests: u64,
    pub git_pushes: u64,
    pub run_skills: u64,
    pub run_memory_context: u64,
    pub egress_rules: u64,
}

/// The tasks whose purge is due at `now` (D5 step 2): deleted at least [`PURGE_DELAY`] ago, not
/// purged yet and without a live export lease (D11), oldest first. The selection is advisory;
/// [`claim_purge`] checks again under the task row lock.
pub async fn purge_candidates(
    pool: &PgPool,
    now: Timestamp,
) -> Result<Vec<PurgeCandidate>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id, key FROM tasks t
           WHERE t.deleted_at <= $1 AND t.purged_at IS NULL
             AND NOT EXISTS (SELECT 1 FROM task_export_leases l
                             WHERE l.task_id = t.id AND l.expires_at > $2
                               AND l.finished_at IS NULL AND l.failed_at IS NULL)
           ORDER BY t.deleted_at, t.id"#,
        (now - PURGE_DELAY).to_sqlx(),
        now.to_sqlx()
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(PurgeCandidate {
                task_id: TaskId::from_uuid(row.id),
                key: row.key.parse()?,
            })
        })
        .collect()
}

/// Claims the purge of `task_id` (D5 step 2, D11): under the task row lock, checks again that
/// the task is deleted long enough ago, not purged yet and has no live export lease, and sets
/// `purge_started_at`. Returns `false` when any check fails; a lease that committed first wins,
/// and a lease renewal refuses a task with `purge_started_at` set. A claimed purge that stopped
/// is claimed again at the next scan: every step is idempotent.
pub async fn claim_purge(pool: &PgPool, task_id: TaskId, now: Timestamp) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query!(
        "SELECT deleted_at, purged_at FROM tasks WHERE id = $1 FOR UPDATE",
        task_id.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let deleted_long_enough = row
        .deleted_at
        .map(Into::into)
        .is_some_and(|at: Timestamp| at <= now - PURGE_DELAY);
    if !deleted_long_enough || row.purged_at.is_some() {
        return Ok(false);
    }
    let live_lease = sqlx::query_scalar!(
        r#"SELECT 1 AS "one!" FROM task_export_leases
           WHERE task_id = $1 AND expires_at > $2 AND finished_at IS NULL AND failed_at IS NULL
           LIMIT 1"#,
        task_id.as_uuid(),
        now.to_sqlx()
    )
    .fetch_optional(&mut *tx)
    .await?;
    if live_lease.is_some() {
        return Ok(false);
    }
    sqlx::query!(
        "UPDATE tasks SET purge_started_at = $2 WHERE id = $1",
        task_id.as_uuid(),
        now.to_sqlx()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// Purges the content of the claimed task `task_id` (D5 step 2, D2): the growing tables in
/// batches of [`BATCH_SIZE`], then the artifacts and the session snapshot (content before the
/// rows that hold their keys), then the tables with a few rows per task or run, one transaction
/// each. `stopping` is checked between batches and steps; the counts of what was removed so far
/// are returned either way, and the next scan resumes where this one stopped. The volume, the
/// blob references and `purged_at` are the caller's steps, in this order (D5).
#[expect(
    clippy::field_reassign_with_default,
    reason = "the steps run in a fixed order and return the counts so far when stopping"
)]
pub async fn purge_content(
    pool: &PgPool,
    task_id: TaskId,
    stopping: impl Fn() -> bool,
) -> Result<PurgeCounts, DbError> {
    // The stored content goes through the same `BlobStore` seam the writers use, so a later
    // object store (DF-208) sees these deletes too.
    let store = PgBlobStore::new(pool.clone());
    let mut counts = PurgeCounts::default();
    counts.transcript_items = purge_transcript_items(pool, task_id, &stopping).await?;
    if stopping() {
        return Ok(counts);
    }
    counts.tool_calls = purge_tool_calls(pool, task_id, &stopping).await?;
    if stopping() {
        return Ok(counts);
    }
    counts.usage_records = purge_model_usage(pool, task_id, &stopping).await?;
    if stopping() {
        return Ok(counts);
    }
    counts.artifacts = purge_artifacts(&store, pool, task_id).await?;
    counts.session_states = purge_session_state(&store, pool, task_id).await?;
    if stopping() {
        return Ok(counts);
    }
    counts.messages = delete_messages(pool, task_id).await?;
    counts.summaries = delete_summaries(pool, task_id).await?;
    counts.mcp_calls = delete_run_rows_mcp_calls(pool, task_id).await?;
    counts.agent_requests = delete_agent_requests(pool, task_id).await?;
    counts.git_pushes = delete_run_rows_git_pushes(pool, task_id).await?;
    counts.run_skills = delete_run_rows_run_skills(pool, task_id).await?;
    counts.run_memory_context = delete_run_rows_run_memory_context(pool, task_id).await?;
    counts.egress_rules = delete_egress_rules(pool, task_id).await?;
    Ok(counts)
}

/// Removes the rows of one content table in batches of [`BATCH_SIZE`], each batch in its own
/// transaction, until a batch removes fewer than [`BATCH_SIZE`] rows. `stopping` is checked
/// between batches; the count removed so far is returned either way, and the next scan resumes
/// where this one stopped.
async fn purge_in_batches<F, Fut>(
    pool: &PgPool,
    stopping: &impl Fn() -> bool,
    mut batch: F,
) -> Result<u64, DbError>
where
    F: FnMut(PgPool) -> Fut,
    Fut: Future<Output = Result<u64, DbError>>,
{
    let mut total = 0;
    loop {
        if stopping() {
            return Ok(total);
        }
        let deleted = batch(pool.clone()).await?;
        total += deleted;
        if deleted < BATCH_SIZE as u64 {
            return Ok(total);
        }
    }
}

/// `transcript_items` of the task in batches of [`BATCH_SIZE`], each in its own transaction.
pub async fn purge_transcript_items(
    pool: &PgPool,
    task_id: TaskId,
    stopping: impl Fn() -> bool,
) -> Result<u64, DbError> {
    purge_in_batches(pool, &stopping, move |pool: PgPool| async move {
        Ok(sqlx::query!(
            r#"DELETE FROM transcript_items WHERE id IN
                   (SELECT id FROM transcript_items WHERE task_id = $1 LIMIT $2)"#,
            task_id.as_uuid(),
            BATCH_SIZE
        )
        .execute(&pool)
        .await?
        .rows_affected())
    })
    .await
}

/// `tool_calls` of the task's runs in batches of [`BATCH_SIZE`], each in its own transaction.
pub async fn purge_tool_calls(
    pool: &PgPool,
    task_id: TaskId,
    stopping: impl Fn() -> bool,
) -> Result<u64, DbError> {
    purge_in_batches(pool, &stopping, move |pool: PgPool| async move {
        Ok(sqlx::query!(
            r#"DELETE FROM tool_calls WHERE call_id IN
                   (SELECT tc.call_id FROM tool_calls tc JOIN runs r ON r.id = tc.run_id
                    WHERE r.task_id = $1 LIMIT $2)"#,
            task_id.as_uuid(),
            BATCH_SIZE
        )
        .execute(&pool)
        .await?
        .rows_affected())
    })
    .await
}

/// `model_usage` of the task (run and minion rows) in batches of [`BATCH_SIZE`]: per batch, in
/// one transaction, the sums go into `model_usage_totals` and exactly those rows are deleted
/// (D4). A retry after a crash finds only rows that were not summed yet, so totals are never
/// counted twice. The batch rows are locked `FOR UPDATE SKIP LOCKED`, so two scans that purge
/// the same task concurrently take disjoint batches.
pub async fn purge_model_usage(
    pool: &PgPool,
    task_id: TaskId,
    stopping: impl Fn() -> bool,
) -> Result<u64, DbError> {
    purge_in_batches(pool, &stopping, move |pool: PgPool| async move {
        sum_and_delete_usage_batch(&pool, task_id).await
    })
    .await
}

/// One batch of [`purge_model_usage`]: lock the batch rows, sum them into `model_usage_totals`
/// and delete exactly them, in one transaction. Returns the number of deleted rows.
async fn sum_and_delete_usage_batch(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    let mut tx = pool.begin().await?;
    let ids = sqlx::query_scalar!(
        r#"SELECT request_id FROM model_usage
           WHERE run_id IN (SELECT id FROM runs WHERE task_id = $1)
              OR (caller_kind = 'minion' AND task_id = $1)
           ORDER BY request_id LIMIT $2
           FOR UPDATE SKIP LOCKED"#,
        task_id.as_uuid(),
        BATCH_SIZE
    )
    .fetch_all(&mut *tx)
    .await?;
    if ids.is_empty() {
        return Ok(0);
    }
    sqlx::query!(
        r#"INSERT INTO model_usage_totals
             (task_id, run_id, minion_job, model, wire_api, requests, unknown_requests,
              input_tokens, output_tokens, cache_read_tokens, cache_write_tokens)
           SELECT $1, u.run_id, u.minion_job, COALESCE(u.model, ''), u.wire_api,
                  count(*), count(*) FILTER (WHERE NOT u.usage_known),
                  sum(u.input_tokens), sum(u.output_tokens),
                  sum(u.cache_read_tokens), sum(u.cache_write_tokens)
           FROM model_usage u
           WHERE u.request_id = ANY($2)
           GROUP BY u.run_id, u.minion_job, COALESCE(u.model, ''), u.wire_api
           ON CONFLICT (task_id, run_id, minion_job, model, wire_api) DO UPDATE SET
             requests = model_usage_totals.requests + EXCLUDED.requests,
             unknown_requests = model_usage_totals.unknown_requests + EXCLUDED.unknown_requests,
             input_tokens = model_usage_totals.input_tokens + EXCLUDED.input_tokens,
             output_tokens = model_usage_totals.output_tokens + EXCLUDED.output_tokens,
             cache_read_tokens = model_usage_totals.cache_read_tokens + EXCLUDED.cache_read_tokens,
             cache_write_tokens = model_usage_totals.cache_write_tokens + EXCLUDED.cache_write_tokens"#,
        task_id.as_uuid(),
        &ids
    )
    .execute(&mut *tx)
    .await?;
    let deleted = sqlx::query!("DELETE FROM model_usage WHERE request_id = ANY($1)", &ids)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    tx.commit().await?;
    Ok(deleted)
}

/// The artifacts of the task: their stored content through the blob store, then the rows that
/// held the keys (D5). A missing key counts as deleted, so a retry repeats the step safely; a
/// row of the previous release carries its content in the row and goes with it.
async fn purge_artifacts(
    store: &PgBlobStore,
    pool: &PgPool,
    task_id: TaskId,
) -> Result<u64, DbError> {
    let keys = sqlx::query_scalar!(
        "SELECT blob_key FROM task_artifacts WHERE task_id = $1 AND blob_key IS NOT NULL",
        task_id.as_uuid()
    )
    .fetch_all(pool)
    .await?;
    for path in keys.into_iter().flatten() {
        let key = BlobKey::parse(&path)?;
        store.delete(&key).await?;
    }
    Ok(sqlx::query!(
        "DELETE FROM task_artifacts WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The session snapshot of the task: the stored archive through the blob store, then the row
/// that held its key (D5). A missing key counts as deleted.
async fn purge_session_state(
    store: &PgBlobStore,
    pool: &PgPool,
    task_id: TaskId,
) -> Result<u64, DbError> {
    let key = sqlx::query_scalar!(
        "SELECT blob_key FROM task_session_states WHERE task_id = $1",
        task_id.as_uuid()
    )
    .fetch_optional(pool)
    .await?
    .flatten();
    if let Some(path) = key {
        store.delete(&BlobKey::parse(&path)?).await?;
    }
    Ok(sqlx::query!(
        "DELETE FROM task_session_states WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The queued and delivered messages of the task (D2), in one transaction.
async fn delete_messages(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        "DELETE FROM task_messages WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The minion summary text of the task (D2), in one transaction.
async fn delete_summaries(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        "DELETE FROM task_summaries WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The MCP call records of the task's runs (D2), in one transaction.
async fn delete_run_rows_mcp_calls(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        r#"DELETE FROM mcp_calls WHERE run_id IN
               (SELECT id FROM runs WHERE task_id = $1)"#,
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The agent requests of the task and their push check exceptions (D2), in one transaction.
async fn delete_agent_requests(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query!(
        "DELETE FROM push_check_exceptions WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(&mut *tx)
    .await?;
    let deleted = sqlx::query!(
        "DELETE FROM agent_requests WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(deleted)
}

/// The Git push records of the task's runs (D2), in one transaction.
async fn delete_run_rows_git_pushes(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        r#"DELETE FROM git_pushes WHERE run_id IN
               (SELECT id FROM runs WHERE task_id = $1)"#,
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The rendered skill files of the task's runs (D2), in one transaction.
async fn delete_run_rows_run_skills(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        r#"DELETE FROM run_skills WHERE run_id IN
               (SELECT id FROM runs WHERE task_id = $1)"#,
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The per-run memory copies of the task's runs (D2), in one transaction.
async fn delete_run_rows_run_memory_context(
    pool: &PgPool,
    task_id: TaskId,
) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        r#"DELETE FROM run_memory_context WHERE run_id IN
               (SELECT id FROM runs WHERE task_id = $1)"#,
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The task-scoped egress rules of the task (D2), in one transaction.
async fn delete_egress_rules(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        "DELETE FROM egress_allowlist WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// The blob references of the task (D6). Unreferenced `blobs` stay until the contract release,
/// so this release deletes no blob.
pub async fn purge_blob_refs(pool: &PgPool, task_id: TaskId) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        "DELETE FROM blob_refs WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// Marks the task purged (D5 step 2, last step): `purged_at` is set and the task leaves the
/// candidate selection.
pub async fn mark_purged(pool: &PgPool, task_id: TaskId, now: Timestamp) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE tasks SET purged_at = $2 WHERE id = $1",
        task_id.as_uuid(),
        now.to_sqlx()
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Removes the export lease rows the scan no longer needs (D11): expired ones and ones whose
/// export ended more than [`LEASE_END_KEPT`] ago. Returns the number of removed rows.
pub async fn remove_expired_leases(pool: &PgPool, now: Timestamp) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        r#"DELETE FROM task_export_leases
               WHERE expires_at <= $1 OR finished_at <= $2 OR failed_at <= $2"#,
        now.to_sqlx(),
        (now - LEASE_END_KEPT).to_sqlx()
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// Sweeps the stored blob keys no row references and whose `created_at` is more than
/// [`SWEEP_AFTER`] old, for live and deleted tasks alike (D5 step 3, D13): a writer that crashed
/// after its put (live task) and a put that landed after the purge (deleted task). Key by key
/// under a `FOR UPDATE` lock with a re-check, so a writer that committed its metadata row
/// meanwhile keeps its content; the metadata transaction of a write locks its new key
/// `FOR SHARE`, so a key the sweep removed fails that commit instead. Returns the number of
/// swept keys.
pub async fn sweep_stored_blobs(pool: &PgPool, now: Timestamp) -> Result<u64, DbError> {
    // Advisory selection; every key is re-checked under its row lock below.
    let keys = sqlx::query_scalar!(
        r#"SELECT sb.key FROM stored_blobs sb
           WHERE sb.created_at < $1
             AND NOT EXISTS (SELECT 1 FROM task_artifacts a WHERE a.blob_key = sb.key)
             AND NOT EXISTS (SELECT 1 FROM task_session_states s WHERE s.blob_key = sb.key)
           ORDER BY sb.created_at, sb.key"#,
        (now - SWEEP_AFTER).to_sqlx()
    )
    .fetch_all(pool)
    .await?;
    let mut swept = 0;
    for path in keys {
        let mut tx = pool.begin().await?;
        let locked = sqlx::query_scalar!(
            "SELECT key FROM stored_blobs WHERE key = $1 FOR UPDATE",
            &path
        )
        .fetch_optional(&mut *tx)
        .await?;
        if locked.is_none() {
            continue;
        }
        let referenced = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM task_artifacts WHERE blob_key = $1)
                  OR EXISTS (SELECT 1 FROM task_session_states WHERE blob_key = $1) AS "referenced!""#,
            &path
        )
        .fetch_one(&mut *tx)
        .await?;
        if referenced {
            continue;
        }
        sqlx::query!("DELETE FROM stored_blobs WHERE key = $1", &path)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        swept += 1;
    }
    Ok(swept)
}
