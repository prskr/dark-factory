//! The harness session of a task with a read-only workspace (`read-only-workspace-emptydir`
//! design D6, D7): the runtime packs its session files at the end of a run, the next run of the
//! task gets them back. The archive is opaque here; every query takes a task id and none reads
//! the task key.
//!
//! The archive lives behind the `BlobStore` seam (change `task-retention`, design D13): a row
//! written now carries a `blob_key` and no `data`; a row written by the previous release carries
//! only `data` and stays readable.

use df_core::harness::SESSION_STATE_MAX_BYTES;
use df_core::{RunId, TaskId};
use sqlx::{PgConnection, PgPool};

use crate::blob_store::{BlobKey, BlobStore, PgBlobStore, WriteRefusal};
use crate::pool::DbError;
use crate::transcript::{KIND_TURN_STARTED, lock_run_and_task};

#[cfg(test)]
mod blob_key_migration_tests;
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
///
/// The write order of design D13: put the archive under a fresh key, then the metadata
/// transaction (the run and task row locks serialize concurrent writers of one task), then delete
/// the replaced key. A failure after the put leaves an unreferenced key for the sweep, never a
/// row without content.
pub async fn store(
    pool: &PgPool,
    task_id: TaskId,
    run_id: RunId,
    harness_session_id: &str,
    data: &[u8],
) -> Result<(), DbError> {
    store_with(
        &PgBlobStore::new(pool.clone()),
        pool,
        task_id,
        run_id,
        harness_session_id,
        data,
    )
    .await
}

/// [`store`] on a given blob store, so a test can sweep a key between the put and the metadata
/// transaction.
async fn store_with<S: BlobStore>(
    store: &S,
    pool: &PgPool,
    task_id: TaskId,
    run_id: RunId,
    harness_session_id: &str,
    data: &[u8],
) -> Result<(), DbError> {
    let size = i32::try_from(data.len())
        .map_err(|_overflow| DbError::InvalidData("session state too large".into()))?;
    crate::blob_store::write_through(
        store,
        pool,
        task_id,
        data,
        || BlobKey::session_state(task_id),
        move |key: BlobKey| async move {
            let mut tx = pool.begin().await?;
            let replaced = async {
                lock_run_and_task(&mut tx, run_id, task_id).await?;
                write_state_row(&mut tx, task_id, run_id, harness_session_id, size, &key).await
            }
            .await?;
            tx.commit().await?;
            Ok(((), replaced))
        },
        |error| match error {
            DbError::TaskDeleted(_) => WriteRefusal::TaskDeleted,
            DbError::BlobKeyGone(_) => WriteRefusal::KeyGone,
            _ => WriteRefusal::Other,
        },
    )
    .await?;
    Ok(())
}

/// Deletes the session state of `task_id`, if any, and its stored archive through the
/// `BlobStore` seam, so a later object store (DF-208) sees the delete too.
pub async fn delete(pool: &PgPool, task_id: TaskId) -> Result<(), DbError> {
    let store = PgBlobStore::new(pool.clone());
    let mut tx = pool.begin().await?;
    let replaced = delete_state_row(&mut tx, task_id).await?;
    tx.commit().await?;
    if let Some(old) = replaced {
        store.delete(&old).await?;
    }
    Ok(())
}

/// The metadata step of a store: the current key under the row lock, then the row with the new
/// key and no `data`. Returns the replaced key, if any.
async fn write_state_row(
    connection: &mut PgConnection,
    task_id: TaskId,
    run_id: RunId,
    harness_session_id: &str,
    size: i32,
    key: &BlobKey,
) -> Result<Option<BlobKey>, DbError> {
    // The new key under a `FOR SHARE` lock (design D13, step 2): the sweep of unreferenced keys
    // serializes on the same row, so a key it removed fails the write instead of leaving a
    // metadata row without content. A put inside this same transaction is always seen.
    let present = sqlx::query_scalar!(
        "SELECT key FROM stored_blobs WHERE key = $1 FOR SHARE",
        key.as_str()
    )
    .fetch_optional(&mut *connection)
    .await?;
    if present.is_none() {
        return Err(DbError::BlobKeyGone(key.as_str().to_owned()));
    }
    let replaced = sqlx::query_scalar!(
        "SELECT blob_key FROM task_session_states WHERE task_id = $1 FOR UPDATE",
        task_id.as_uuid()
    )
    .fetch_optional(&mut *connection)
    .await?
    .flatten()
    .map(|path| BlobKey::parse(&path).map_err(DbError::from))
    .transpose()?;
    sqlx::query!(
        "INSERT INTO task_session_states (task_id, run_id, harness_session_id, data, size_bytes, blob_key, updated_at)
         VALUES ($1, $2, $3, NULL, $4, $5, now())
         ON CONFLICT (task_id) DO UPDATE
         SET run_id = EXCLUDED.run_id, harness_session_id = EXCLUDED.harness_session_id,
             data = EXCLUDED.data, size_bytes = EXCLUDED.size_bytes, blob_key = EXCLUDED.blob_key,
             updated_at = EXCLUDED.updated_at",
        task_id.as_uuid(),
        run_id.as_uuid(),
        harness_session_id,
        size,
        key.as_str()
    )
    .execute(&mut *connection)
    .await?;
    Ok(replaced)
}

/// The delete step: the current key under the row lock, then the row gone. Returns the key of the
/// removed archive, if any.
async fn delete_state_row(
    connection: &mut PgConnection,
    task_id: TaskId,
) -> Result<Option<BlobKey>, DbError> {
    let replaced = sqlx::query_scalar!(
        "SELECT blob_key FROM task_session_states WHERE task_id = $1 FOR UPDATE",
        task_id.as_uuid()
    )
    .fetch_optional(&mut *connection)
    .await?
    .flatten()
    .map(|path| BlobKey::parse(&path).map_err(DbError::from))
    .transpose()?;
    sqlx::query!(
        "DELETE FROM task_session_states WHERE task_id = $1",
        task_id.as_uuid()
    )
    .execute(&mut *connection)
    .await?;
    Ok(replaced)
}

/// Applies what a run that ended reported about its session files (`RunReport.session_state`,
/// design D5, D6) to the stored state of its task. Only the report of a run with a read-only
/// workspace counts:
/// - `None` (unset): the session was not touched, the stored state stays;
/// - an empty archive, or one above [`SESSION_STATE_MAX_BYTES`] (with a warning): the stored state
///   is deleted, so the next run starts a new session with the summary;
/// - otherwise the archive replaces the stored state.
///
/// The caller holds the run and task row locks (the run-ended path takes them before applying the
/// report), so concurrent reports of one task serialize; the put, the metadata write and the
/// delete of the replaced key are atomic with the caller's transaction.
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
        return delete_in(connection, task_id).await;
    }
    if archive.len() > SESSION_STATE_MAX_BYTES {
        tracing::warn!(
            task_id = %task_id,
            run_id = %run_id,
            size_bytes = archive.len(),
            "the session state is over the limit and is dropped"
        );
        return delete_in(connection, task_id).await;
    }
    store_in(connection, task_id, run_id, harness_session_id, archive).await
}

/// The store of [`record_report`] inside the caller's transaction.
async fn store_in(
    connection: &mut PgConnection,
    task_id: TaskId,
    run_id: RunId,
    harness_session_id: &str,
    data: &[u8],
) -> Result<(), DbError> {
    let size = i32::try_from(data.len())
        .map_err(|_overflow| DbError::InvalidData("session state too large".into()))?;
    let key = BlobKey::session_state(task_id);
    crate::blob_store::put(&mut *connection, &key, data).await?;
    let replaced = write_state_row(
        &mut *connection,
        task_id,
        run_id,
        harness_session_id,
        size,
        &key,
    )
    .await?;
    if let Some(old) = replaced
        && old != key
    {
        crate::blob_store::delete(&mut *connection, &old).await?;
    }
    Ok(())
}

/// The delete of [`record_report`] inside the caller's transaction.
async fn delete_in(connection: &mut PgConnection, task_id: TaskId) -> Result<(), DbError> {
    let replaced = delete_state_row(&mut *connection, task_id).await?;
    if let Some(old) = replaced {
        crate::blob_store::delete(&mut *connection, &old).await?;
    }
    Ok(())
}

/// The session state that the run `run_number` of `task_id` gets in its `Assign` (design D7): the
/// stored one, unless an earlier run than `run_number` that is newer than the state started a turn
/// (a persisted `turn_started` event). Such a run was lost before it reported its files, so the
/// state misses its turns and the run starts a new session with the summary.
pub async fn for_assign(
    pool: &PgPool,
    task_id: TaskId,
    run_number: i64,
) -> Result<Option<StoredSessionState>, DbError> {
    for_assign_with(&PgBlobStore::new(pool.clone()), pool, task_id, run_number).await
}

async fn for_assign_with<S: BlobStore>(
    store: &S,
    pool: &PgPool,
    task_id: TaskId,
    run_number: i64,
) -> Result<Option<StoredSessionState>, DbError> {
    let row = sqlx::query!(
        r#"
        SELECT s.run_id, s.harness_session_id, s.blob_key
        FROM task_session_states s
        JOIN runs reported ON reported.id = s.run_id
        WHERE s.task_id = $1
          AND NOT EXISTS (
              SELECT 1 FROM runs later
              WHERE later.task_id = s.task_id
                AND later.number > reported.number AND later.number < $2
                AND EXISTS (SELECT 1 FROM transcript_items e
                            WHERE e.run_id = later.id AND e.kind = $3))
        "#,
        task_id.as_uuid(),
        run_number,
        KIND_TURN_STARTED
    )
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let data = state_content(store, pool, task_id, row.blob_key.as_deref()).await?;
    Ok(Some(StoredSessionState {
        run_id: RunId::from_uuid(row.run_id),
        harness_session_id: row.harness_session_id,
        data,
    }))
}

/// The archive of the stored state: through the blob store when the row has a `blob_key`, else
/// the `data` column (a row written by the previous release). A key that is gone was replaced
/// between the metadata read and the get: the metadata is read once more and the new key fetched
/// (design D13). Content still gone after that is a database error.
async fn state_content<S: BlobStore>(
    store: &S,
    pool: &PgPool,
    task_id: TaskId,
    blob_key: Option<&str>,
) -> Result<Vec<u8>, DbError> {
    let mut blob_key = blob_key.map(str::to_owned);
    let mut rereads = 0;
    loop {
        match blob_key.as_deref() {
            Some(path) => {
                let key = BlobKey::parse(path)?;
                if let Some(data) = store.get(&key).await? {
                    return Ok(data.to_vec());
                }
                rereads += 1;
                if rereads > 1 {
                    return Err(DbError::InvalidData(
                        "the stored session state is gone".into(),
                    ));
                }
                // Replaced between the metadata read and the get: read the key once more.
                blob_key = sqlx::query_scalar!(
                    "SELECT blob_key FROM task_session_states WHERE task_id = $1",
                    task_id.as_uuid()
                )
                .fetch_optional(pool)
                .await?
                .flatten();
            }
            None => {
                return Ok(sqlx::query_scalar!(
                    "SELECT data FROM task_session_states WHERE task_id = $1",
                    task_id.as_uuid()
                )
                .fetch_one(pool)
                .await?
                .unwrap_or_default());
            }
        }
    }
}
