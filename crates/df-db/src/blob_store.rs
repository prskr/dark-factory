//! The `BlobStore` seam (change `task-retention`, design D13): named content — artifact bodies
//! and session snapshots — stored under validated keys that are unique per write, so a `put`
//! never overwrites an object a committed metadata row references and the content can move to an
//! object store later without touching the callers of `artifacts` and `task_session_states`.
//! PostgreSQL is the only implementation today ([`PgBlobStore`], table `stored_blobs`); an
//! S3-compatible store is the follow-up DF-208. The content-addressed transcript blobs (table
//! `blobs`) are a separate store, [`crate::blobs::TranscriptBlobs`], and stay out of this seam.

use async_trait::async_trait;
use bytes::Bytes;
use df_core::TaskId;
use sqlx::{PgExecutor, PgPool};
use std::future::Future;
use thiserror::Error;

use crate::pool::DbError;

/// A validated relative key of the blob store (D13): `tasks/<task_id>/artifacts/<name>/<write
/// uuid>` for an artifact write, `tasks/<task_id>/session-state/<write uuid>` for a session
/// snapshot. Built only by `df-db`; every constructor generates a fresh write uuid, so two writes
/// of the same name and content get different keys.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlobKey {
    path: String,
}

impl BlobKey {
    /// The key of one artifact write: `tasks/<task_id>/artifacts/<name>/<write uuid>`.
    /// `pub(crate)`: the name is validated by the callers with `df_core::artifacts` before the
    /// write, and the key is built only by `df-db`.
    pub(crate) fn artifact(task_id: TaskId, name: &str) -> Self {
        Self::unvalidated(format!(
            "tasks/{task_id}/artifacts/{name}/{}",
            uuid::Uuid::now_v7()
        ))
    }

    /// The key of one session snapshot write: `tasks/<task_id>/session-state/<write uuid>`.
    pub fn session_state(task_id: TaskId) -> Self {
        Self::unvalidated(format!(
            "tasks/{task_id}/session-state/{}",
            uuid::Uuid::now_v7()
        ))
    }

    /// The key of a stored row, validated as a relative path: no absolute or parent segments, no
    /// empty segments, only unreserved URL characters per segment.
    pub fn parse(path: &str) -> Result<Self, BlobStoreError> {
        let valid = !path.is_empty()
            && !path.starts_with('/')
            && path.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
                    })
            });
        if valid {
            Ok(Self::unvalidated(path.to_owned()))
        } else {
            Err(BlobStoreError::InvalidKey(path.to_owned()))
        }
    }

    /// The key as stored in the metadata rows and in `stored_blobs.key`.
    pub fn as_str(&self) -> &str {
        &self.path
    }

    /// A key whose path `df-db` built itself and validated by construction.
    fn unvalidated(path: String) -> Self {
        Self { path }
    }
}

/// The seam (D13): content stored under a [`BlobKey`]. `delete` of a missing key is `Ok`, so a
/// retried delete is safe.
#[async_trait]
pub trait BlobStore: Send + Sync {
    /// Stores `data` under `key`. Keys are unique per write; a repeated `put` of the same key is
    /// a no-op, never an overwrite of another write's object.
    async fn put(&self, key: &BlobKey, data: Bytes) -> Result<(), BlobStoreError>;
    /// The content stored under `key`, or `None` if the key is gone.
    async fn get(&self, key: &BlobKey) -> Result<Option<Bytes>, BlobStoreError>;
    /// Deletes the content under `key`; a missing key is `Ok`.
    async fn delete(&self, key: &BlobKey) -> Result<(), BlobStoreError>;
}

/// The PostgreSQL implementation of [`BlobStore`] (table `stored_blobs`): the default store of an
/// instance. An object store is opt-in per instance and a follow-up (DF-208).
#[derive(Clone)]
pub struct PgBlobStore {
    pool: PgPool,
}

impl PgBlobStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl BlobStore for PgBlobStore {
    async fn put(&self, key: &BlobKey, data: Bytes) -> Result<(), BlobStoreError> {
        put(&self.pool, key, &data).await?;
        Ok(())
    }

    async fn get(&self, key: &BlobKey) -> Result<Option<Bytes>, BlobStoreError> {
        Ok(get(&self.pool, key).await?.map(Bytes::from))
    }

    async fn delete(&self, key: &BlobKey) -> Result<(), BlobStoreError> {
        delete(&self.pool, key).await?;
        Ok(())
    }
}

/// The error of a [`BlobStore`] operation.
#[derive(Debug, Error)]
pub enum BlobStoreError {
    /// A key that is not a valid relative path (D13).
    #[error("invalid blob key `{0}`")]
    InvalidKey(String),
    #[error(transparent)]
    Db(#[from] DbError),
}

/// How the metadata transaction of a [`write_through`] write refused it (D13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteRefusal {
    /// The task was deleted meanwhile: the key the put stored is deleted again.
    TaskDeleted,
    /// The sweep removed the key the put stored: the write is retried once under a fresh key.
    KeyGone,
    /// Anything else: the error propagates unchanged.
    Other,
}

/// The write-through order of design D13, shared by the artifact and the session-snapshot
/// writers: refuse a deleted task before the put, put the content under a fresh key, run the
/// metadata transaction, delete the put key when the transaction refused a deleted task, retry
/// once when the sweep removed the put key, and delete the replaced key after the commit.
/// `key` builds a fresh key per attempt, `metadata` runs the whole metadata transaction for a
/// key and returns the written value and the key it replaced, and `refusal` classifies a
/// metadata error. `pub(crate)`: only the writers of `df-db` use it.
pub(crate) async fn write_through<S, T, E, F, Fut>(
    store: &S,
    pool: &PgPool,
    task_id: TaskId,
    data: &[u8],
    key: impl Fn() -> BlobKey,
    mut metadata: F,
    refusal: impl Fn(&E) -> WriteRefusal,
) -> Result<T, E>
where
    S: BlobStore,
    F: FnMut(BlobKey) -> Fut,
    Fut: Future<Output = Result<(T, Option<BlobKey>), E>>,
    E: From<DbError> + From<BlobStoreError>,
{
    // A deleted task takes no new content: refuse before the put, so no bytes are stored for it.
    if let Some(deleted) = crate::task_retention::deleted_key(pool, task_id).await? {
        return Err(E::from(DbError::TaskDeleted(deleted)));
    }
    // At most two attempts: the sweep may have removed the key the first put stored before the
    // metadata transaction locked it (D13, step 2); the retry puts again under a fresh key.
    let mut attempt = 0;
    loop {
        attempt += 1;
        let key = key();
        store
            .put(&key, Bytes::copy_from_slice(data))
            .await
            .map_err(E::from)?;
        match metadata(key.clone()).await {
            Ok((written, replaced)) => {
                if let Some(old) = replaced
                    && old != key
                {
                    store.delete(&old).await.map_err(E::from)?;
                }
                return Ok(written);
            }
            Err(error) => {
                match refusal(&error) {
                    // The metadata transaction refused the write because the task was deleted
                    // meanwhile: delete the key the put stored, so no orphan is left behind.
                    WriteRefusal::TaskDeleted => store.delete(&key).await.map_err(E::from)?,
                    WriteRefusal::KeyGone if attempt < 2 => continue,
                    _ => {}
                }
                return Err(error);
            }
        }
    }
}

impl From<BlobStoreError> for DbError {
    fn from(error: BlobStoreError) -> Self {
        match error {
            BlobStoreError::InvalidKey(key) => {
                DbError::InvalidData(format!("invalid blob key `{key}`"))
            }
            BlobStoreError::Db(error) => error,
        }
    }
}

/// Stores `data` under `key` (table `stored_blobs`). The SQL of [`PgBlobStore`], also used by
/// writers inside a caller's transaction (the session snapshots of `task_session_states`).
pub async fn put(executor: impl PgExecutor<'_>, key: &BlobKey, data: &[u8]) -> Result<(), DbError> {
    let size = i64::try_from(data.len()).unwrap_or(i64::MAX);
    sqlx::query!(
        "INSERT INTO stored_blobs (key, size, data) VALUES ($1, $2, $3)
         ON CONFLICT (key) DO NOTHING",
        key.as_str(),
        size,
        data
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// The content stored under `key`, or `None` if the key is gone.
pub async fn get(executor: impl PgExecutor<'_>, key: &BlobKey) -> Result<Option<Vec<u8>>, DbError> {
    Ok(
        sqlx::query_scalar!("SELECT data FROM stored_blobs WHERE key = $1", key.as_str())
            .fetch_optional(executor)
            .await?,
    )
}

/// Deletes the content under `key`; a missing key is `Ok`.
pub async fn delete(executor: impl PgExecutor<'_>, key: &BlobKey) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM stored_blobs WHERE key = $1", key.as_str())
        .execute(executor)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn put_get_and_delete_round_trip() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let store = PgBlobStore::new(pool);
        let key = BlobKey::artifact(TaskId::new(), "findings.md");
        let data = Bytes::from_static(b"# Findings");

        store.put(&key, data.clone()).await.unwrap();
        assert_eq!(store.get(&key).await.unwrap(), Some(data));

        store.delete(&key).await.unwrap();
        assert_eq!(store.get(&key).await.unwrap(), None);
    }

    #[tokio::test]
    async fn deleting_a_missing_key_is_ok() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let store = PgBlobStore::new(pool);
        let key = BlobKey::session_state(TaskId::new());

        store.delete(&key).await.unwrap();
        store.delete(&key).await.unwrap();
    }

    #[tokio::test]
    async fn invalid_keys_are_rejected() {
        for path in [
            "",
            "/absolute",
            "trailing/",
            "double//slash",
            "a/./b",
            "a/../b",
            "back\\slash",
            "space in segment",
        ] {
            assert!(
                matches!(BlobKey::parse(path), Err(BlobStoreError::InvalidKey(_))),
                "`{path}` must be rejected"
            );
        }
    }

    #[tokio::test]
    async fn two_keys_for_the_same_name_and_content_differ() {
        let task = TaskId::new();
        let first = BlobKey::artifact(task, "findings.md");
        let second = BlobKey::artifact(task, "findings.md");
        assert_ne!(first, second);

        // Both writes stay readable: a put never overwrites the object of another write.
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let store = PgBlobStore::new(pool);
        let data = Bytes::from_static(b"same bytes");
        store.put(&first, data.clone()).await.unwrap();
        store.put(&second, data.clone()).await.unwrap();
        assert_eq!(store.get(&first).await.unwrap(), Some(data.clone()));
        assert_eq!(store.get(&second).await.unwrap(), Some(data));
    }

    #[tokio::test]
    async fn a_built_key_round_trips_through_its_stored_text() {
        for key in [
            BlobKey::artifact(TaskId::new(), "findings.md"),
            BlobKey::session_state(TaskId::new()),
        ] {
            let parsed = BlobKey::parse(key.as_str()).unwrap();
            assert_eq!(parsed, key);
        }
    }
}
