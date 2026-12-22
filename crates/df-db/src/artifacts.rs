//! Task artifacts: storage and the "related task" rule (spec `task-artifacts`, design D1, D5).
//!
//! Callers validate name, type and size limits with `df_core::artifacts`; this module stores
//! what they detected and enforces the per-task count. The content lives behind the `BlobStore`
//! seam (change `task-retention`, design D13): a row written now carries a `blob_key` and no
//! `content`; a row written by the previous release carries only `content` and stays readable.

use df_core::artifacts::{ArtifactError, ArtifactKind, Sniffed};
use df_core::{RunId, TaskId};
use df_proto::transcript::v1::{self as pb, ArtifactWritten, FactoryActivity, factory_activity};
use jiff::Timestamp;
use sqlx::PgPool;
use thiserror::Error;

use crate::blob_store::{BlobKey, BlobStore, BlobStoreError, PgBlobStore, WriteRefusal};
use crate::blobs::sha256_hex;
use crate::pool::DbError;
use crate::transcript::{ItemWriter, factory_event, lock_run_and_task};

/// An artifact without its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactMeta {
    pub name: String,
    /// `text` or `image`.
    pub kind: String,
    pub mime_type: String,
    pub size: i64,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub sha256: String,
    pub updated_at: Timestamp,
}

/// An artifact with its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub meta: ArtifactMeta,
    pub content: Vec<u8>,
}

/// A write to store.
#[derive(Debug, Clone, Copy)]
pub struct NewArtifact<'a> {
    pub task_id: TaskId,
    /// The run whose transcript gets the artifact-written event.
    pub run_id: RunId,
    /// The tool call id; the event is stored once per call.
    pub call_id: &'a str,
    pub name: &'a str,
    pub sniffed: &'a Sniffed,
    pub content: &'a [u8],
    pub max_per_task: u32,
}

#[derive(Debug, Error)]
pub enum WriteArtifactError {
    /// The task already holds `max_per_task` artifacts and the name is new.
    #[error(transparent)]
    Rejected(#[from] ArtifactError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Store(#[from] BlobStoreError),
}

impl From<sqlx::Error> for WriteArtifactError {
    fn from(error: sqlx::Error) -> Self {
        Self::Db(error.into())
    }
}

/// Stores `new` on its task, replacing an artifact of the same name, and appends an
/// artifact-written event to the run's transcript in the same transaction (ADR-0057). The run and
/// task rows are locked, so concurrent writes of one task cannot exceed the count.
///
/// The content goes through the `BlobStore` seam (design D13): put under a fresh key, then the
/// metadata transaction, then delete the replaced key. A failure after the put leaves an
/// unreferenced key for the sweep, never a row without content.
pub async fn write_artifact(
    pool: &PgPool,
    new: NewArtifact<'_>,
) -> Result<ArtifactMeta, WriteArtifactError> {
    write_artifact_with(&PgBlobStore::new(pool.clone()), pool, new).await
}

async fn write_artifact_with<S: BlobStore>(
    store: &S,
    pool: &PgPool,
    new: NewArtifact<'_>,
) -> Result<ArtifactMeta, WriteArtifactError> {
    crate::blob_store::write_through(
        store,
        pool,
        new.task_id,
        new.content,
        || BlobKey::artifact(new.task_id, new.name),
        move |key: BlobKey| async move { write_artifact_tx(pool, &new, &key).await },
        |error| match error {
            WriteArtifactError::Db(DbError::TaskDeleted(_)) => WriteRefusal::TaskDeleted,
            WriteArtifactError::Db(DbError::BlobKeyGone(_)) => WriteRefusal::KeyGone,
            _ => WriteRefusal::Other,
        },
    )
    .await
}

/// The metadata transaction of a write: the count check and the row with the new key, under the
/// run and task row locks. Returns the meta and the key the write replaced, if any.
async fn write_artifact_tx(
    pool: &PgPool,
    new: &NewArtifact<'_>,
    key: &BlobKey,
) -> Result<(ArtifactMeta, Option<BlobKey>), WriteArtifactError> {
    let mut tx = pool.begin().await?;
    let lock = lock_run_and_task(&mut tx, new.run_id, new.task_id).await?;
    // The new key under a `FOR SHARE` lock (design D13, step 2): the sweep of unreferenced keys
    // serializes on the same row, so a key it removed fails the write instead of leaving a
    // metadata row without content.
    let present = sqlx::query_scalar!(
        "SELECT key FROM stored_blobs WHERE key = $1 FOR SHARE",
        key.as_str()
    )
    .fetch_optional(&mut *tx)
    .await?;
    if present.is_none() {
        return Err(DbError::BlobKeyGone(key.as_str().to_owned()).into());
    }
    let stored = sqlx::query!(
        r#"SELECT count(*) AS "count!", COALESCE(bool_or(name = $2), false) AS "exists!"
           FROM task_artifacts WHERE task_id = $1"#,
        new.task_id.as_uuid(),
        new.name,
    )
    .fetch_one(&mut *tx)
    .await?;
    if !stored.exists && stored.count >= i64::from(new.max_per_task) {
        return Err(ArtifactError::TooMany(new.max_per_task).into());
    }
    // The key this write replaces, under the row lock (design D13, step 2).
    let replaced = sqlx::query_scalar!(
        "SELECT blob_key FROM task_artifacts WHERE task_id = $1 AND name = $2 FOR UPDATE",
        new.task_id.as_uuid(),
        new.name
    )
    .fetch_optional(&mut *tx)
    .await?
    .flatten()
    .map(|path| BlobKey::parse(&path).map_err(DbError::from))
    .transpose()?;
    let (width, height) = match new.sniffed.dimensions {
        Some((w, h)) => (i32::try_from(w).ok(), i32::try_from(h).ok()),
        None => (None, None),
    };
    let meta = sqlx::query_as!(
        ArtifactMeta,
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, width, height, content, sha256, blob_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, $8, $9)
         ON CONFLICT (task_id, name) DO UPDATE SET
             kind = EXCLUDED.kind, mime_type = EXCLUDED.mime_type, size = EXCLUDED.size,
             width = EXCLUDED.width, height = EXCLUDED.height, content = EXCLUDED.content,
             sha256 = EXCLUDED.sha256, blob_key = EXCLUDED.blob_key, updated_at = now()
         RETURNING name, kind, mime_type, size, width, height, sha256, updated_at",
        new.task_id.as_uuid(),
        new.name,
        new.sniffed.kind.as_str(),
        new.sniffed.mime_type,
        i64::try_from(new.content.len()).unwrap_or(i64::MAX),
        width,
        height,
        sha256_hex(new.content),
        key.as_str(),
    )
    .fetch_one(&mut *tx)
    .await?;
    let written = factory_event(FactoryActivity {
        kind: Some(factory_activity::Kind::ArtifactWritten(ArtifactWritten {
            name: meta.name.clone(),
            kind: match new.sniffed.kind {
                ArtifactKind::Text => pb::ArtifactKind::Text,
                ArtifactKind::Image => pb::ArtifactKind::Image,
            }
            .into(),
            mime_type: meta.mime_type.clone(),
            size: meta.size.unsigned_abs(),
        })),
    });
    let mut transcript = ItemWriter::new(&lock);
    transcript
        .append_control(&mut tx, &format!("artifact:{}", new.call_id), &written)
        .await?;
    transcript.finish(&mut tx).await?;
    tx.commit().await?;
    Ok((meta, replaced))
}

/// The artifacts of a task, newest update first.
pub async fn list_artifacts(pool: &PgPool, task_id: TaskId) -> Result<Vec<ArtifactMeta>, DbError> {
    Ok(sqlx::query_as!(
        ArtifactMeta,
        "SELECT name, kind, mime_type, size, width, height, sha256, updated_at FROM task_artifacts WHERE task_id = $1
         ORDER BY updated_at DESC, name",
        task_id.as_uuid(),
    )
    .fetch_all(pool)
    .await?)
}

/// The first bytes of every text artifact of a task, by name, for the cards. They may end inside
/// a character.
pub async fn text_previews(
    pool: &PgPool,
    task_id: TaskId,
) -> Result<std::collections::HashMap<String, Vec<u8>>, DbError> {
    text_previews_with(&PgBlobStore::new(pool.clone()), pool, task_id).await
}

async fn text_previews_with<S: BlobStore>(
    store: &S,
    pool: &PgPool,
    task_id: TaskId,
) -> Result<std::collections::HashMap<String, Vec<u8>>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT name, blob_key, substring(content FROM 1 FOR 640) AS "preview?"
           FROM task_artifacts WHERE task_id = $1 AND kind = 'text'"#,
        task_id.as_uuid(),
    )
    .fetch_all(pool)
    .await?;
    let mut previews = std::collections::HashMap::new();
    for row in rows {
        let preview = match row.blob_key.as_deref() {
            // Through the seam; the content column is NULL on these rows.
            Some(_) => {
                let content =
                    artifact_content(store, pool, task_id, &row.name, row.blob_key.as_deref())
                        .await?;
                content.get(..640).unwrap_or(content.as_slice()).to_vec()
            }
            None => row.preview.unwrap_or_default(),
        };
        previews.insert(row.name, preview);
    }
    Ok(previews)
}

/// A `task_artifacts` row with its blob key, for the read paths.
struct ContentRow {
    name: String,
    kind: String,
    mime_type: String,
    size: i64,
    width: Option<i32>,
    height: Option<i32>,
    sha256: String,
    updated_at: Timestamp,
    blob_key: Option<String>,
}

impl From<ContentRow> for ArtifactMeta {
    fn from(row: ContentRow) -> Self {
        Self {
            name: row.name,
            kind: row.kind,
            mime_type: row.mime_type,
            size: row.size,
            width: row.width,
            height: row.height,
            sha256: row.sha256,
            updated_at: row.updated_at,
        }
    }
}

/// One artifact with its content, or `None` if the task has none of that name.
pub async fn read_artifact_content(
    pool: &PgPool,
    task_id: TaskId,
    name: &str,
) -> Result<Option<Artifact>, DbError> {
    read_artifact_content_with(&PgBlobStore::new(pool.clone()), pool, task_id, name).await
}

async fn read_artifact_content_with<S: BlobStore>(
    store: &S,
    pool: &PgPool,
    task_id: TaskId,
    name: &str,
) -> Result<Option<Artifact>, DbError> {
    let row = sqlx::query_as!(
        ContentRow,
        "SELECT name, kind, mime_type, size, width, height, sha256, updated_at, blob_key
         FROM task_artifacts WHERE task_id = $1 AND name = $2",
        task_id.as_uuid(),
        name,
    )
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let content = artifact_content(store, pool, task_id, name, row.blob_key.as_deref()).await?;
    Ok(Some(Artifact {
        meta: row.into(),
        content,
    }))
}

/// The content of one artifact: through the blob store when the row has a `blob_key`, else the
/// `content` column (a row written by the previous release). A key that is gone was replaced
/// between the metadata read and the get: the metadata is read once more and the new key fetched
/// (design D13). Content still gone after that is a database error.
async fn artifact_content<S: BlobStore>(
    store: &S,
    pool: &PgPool,
    task_id: TaskId,
    name: &str,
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
                    return Err(DbError::InvalidData(format!(
                        "the content of artifact `{name}` is gone"
                    )));
                }
                // Replaced between the metadata read and the get: read the key once more.
                blob_key = sqlx::query_scalar!(
                    "SELECT blob_key FROM task_artifacts WHERE task_id = $1 AND name = $2",
                    task_id.as_uuid(),
                    name
                )
                .fetch_optional(pool)
                .await?
                .flatten();
            }
            None => {
                return Ok(sqlx::query_scalar!(
                    "SELECT content FROM task_artifacts WHERE task_id = $1 AND name = $2",
                    task_id.as_uuid(),
                    name
                )
                .fetch_one(pool)
                .await?
                .unwrap_or_default());
            }
        }
    }
}

/// The task with `key` if `reader` may read its artifacts: the reader itself, an ancestor, a
/// descendant, a task the reader depends on, its base task. `None` for an unknown key and for an unrelated task
/// alike.
pub async fn readable_task(
    pool: &PgPool,
    reader: TaskId,
    key: &str,
) -> Result<Option<TaskId>, DbError> {
    let id = sqlx::query_scalar!(
        r#"WITH RECURSIVE
             ancestors(id) AS (
                 SELECT parent_id FROM tasks WHERE id = $1 AND parent_id IS NOT NULL
                 UNION
                 SELECT t.parent_id FROM tasks t JOIN ancestors a ON t.id = a.id
                 WHERE t.parent_id IS NOT NULL
             ),
             descendants(id) AS (
                 SELECT id FROM tasks WHERE parent_id = $1
                 UNION
                 SELECT t.id FROM tasks t JOIN descendants d ON t.parent_id = d.id
             )
         SELECT t.id FROM tasks t
         WHERE t.key = $2 AND (
             t.id = $1
             OR t.id IN (SELECT id FROM ancestors)
             OR t.id IN (SELECT id FROM descendants)
             OR t.id IN (SELECT depends_on_task_id FROM task_dependencies WHERE task_id = $1)
             OR t.id = (SELECT base_task_id FROM tasks WHERE id = $1)
         )"#,
        reader.as_uuid(),
        key,
    )
    .fetch_optional(pool)
    .await?;
    Ok(id.map(TaskId::from_uuid))
}

#[cfg(test)]
mod migration_tests;
#[cfg(test)]
mod tests;
