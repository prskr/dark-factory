//! The harness session of a task with a read-only workspace (`read-only-workspace-emptydir`
//! design D6, D7): the runtime packs its session files at the end of a run, the next run of the
//! task gets them back. The archive is opaque here; every query takes a task id and none reads
//! the task key.

use df_core::harness::SESSION_STATE_MAX_BYTES;
use df_core::{RunId, TaskId};
use sqlx::{PgConnection, PgExecutor};

use crate::pool::DbError;
use crate::transcript::KIND_TURN_STARTED;

#[cfg(test)]
mod migration_tests;
#[cfg(test)]
mod tests;

/// The stored session state of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSessionState {
    /// The run that reported it.
    pub run_id: RunId,
    /// The harness session the files belong to.
    pub harness_session_id: String,
    /// Zstd-compressed tar archive of the session files.
    pub data: Vec<u8>,
}

/// Stores `data` as the session state of `task_id`, replacing the previous one.
pub async fn store(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    run_id: RunId,
    harness_session_id: &str,
    data: &[u8],
) -> Result<(), DbError> {
    let size = i32::try_from(data.len())
        .map_err(|_overflow| DbError::InvalidData("session state too large".into()))?;
    sqlx::query!(
        "INSERT INTO task_session_states (task_id, run_id, harness_session_id, data, size_bytes, updated_at)
         VALUES ($1, $2, $3, $4, $5, now())
         ON CONFLICT (task_id) DO UPDATE
         SET run_id = EXCLUDED.run_id, harness_session_id = EXCLUDED.harness_session_id,
             data = EXCLUDED.data, size_bytes = EXCLUDED.size_bytes, updated_at = EXCLUDED.updated_at",
        task_id.as_uuid(),
        run_id.as_uuid(),
        harness_session_id,
        data,
        size
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Deletes the session state of `task_id`, if any.
pub async fn delete(executor: impl PgExecutor<'_>, task_id: TaskId) -> Result<(), DbError> {
    sqlx::query!(
        "DELETE FROM task_session_states WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Applies what a run that ended reported about its session files (`RunReport.session_state`,
/// design D5, D6) to the stored state of its task. Only the report of a run with a read-only
/// workspace counts:
/// - `None` (unset): the session was not touched, the stored state stays;
/// - an empty archive, or one above [`SESSION_STATE_MAX_BYTES`] (with a warning): the stored state
///   is deleted, so the next run starts a new session with the summary;
/// - otherwise the archive replaces the stored state.
pub async fn record_report(
    connection: &mut PgConnection,
    task_id: TaskId,
    run_id: RunId,
    harness_session_id: &str,
    reported: Option<&[u8]>,
) -> Result<(), DbError> {
    let Some(archive) = reported else {
        return Ok(());
    };
    let read_only = sqlx::query_scalar!(
        "SELECT read_only_workspace FROM tasks WHERE id = $1",
        task_id.as_uuid()
    )
    .fetch_optional(&mut *connection)
    .await?
    .unwrap_or(false);
    if !read_only {
        return Ok(());
    }
    if archive.is_empty() {
        return delete(&mut *connection, task_id).await;
    }
    if archive.len() > SESSION_STATE_MAX_BYTES {
        tracing::warn!(
            task_id = %task_id,
            run_id = %run_id,
            size_bytes = archive.len(),
            "the session state is over the limit and is dropped"
        );
        return delete(&mut *connection, task_id).await;
    }
    store(
        &mut *connection,
        task_id,
        run_id,
        harness_session_id,
        archive,
    )
    .await
}

/// The session state that the run `run_number` of `task_id` gets in its `Assign` (design D7): the
/// stored one, unless an earlier run than `run_number` that is newer than the state started a turn
/// (a persisted `turn_started` event). Such a run was lost before it reported its files, so the
/// state misses its turns and the run starts a new session with the summary.
pub async fn for_assign(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
    run_number: i64,
) -> Result<Option<StoredSessionState>, DbError> {
    let row = sqlx::query!(
        r#"
        SELECT s.run_id, s.harness_session_id, s.data
        FROM task_session_states s
        JOIN runs reported ON reported.id = s.run_id
        WHERE s.task_id = $1
          AND NOT EXISTS (
              SELECT 1 FROM runs later
              WHERE later.task_id = s.task_id
                AND later.number > reported.number AND later.number < $2
                AND EXISTS (SELECT 1 FROM transcript_events e
                            WHERE e.run_id = later.id AND e.kind = $3))
        "#,
        task_id.as_uuid(),
        run_number,
        KIND_TURN_STARTED
    )
    .fetch_optional(executor)
    .await?;
    Ok(row.map(|row| StoredSessionState {
        run_id: RunId::from_uuid(row.run_id),
        harness_session_id: row.harness_session_id,
        data: row.data,
    }))
}
