//! The reads of a task export (change `task-retention`, design D11, spec `task-export`): the
//! admission in one transaction (task row `FOR SHARE`, manifest data, item bound, artifact
//! list, `task.export` audit entry, export lease), the lease renewal and outcome, and the
//! content reads by task id that deliberately do not filter `deleted_at`: an export that
//! started before a deletion completes with the content it admitted (design D11,
//! "Consistency").

use df_core::{Principal, TaskId, TaskKey};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::ToSqlx;
use sqlx::PgPool;
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::blob_store::{BlobKey, BlobStore, PgBlobStore};
use crate::pool::DbError;
use crate::transcript::{KIND_AGENT_MESSAGE, KIND_USER_MESSAGE};

/// The `format` name of `manifest.json` (design D11).
pub const FORMAT_NAME: &str = "dark-factory-task-export";
/// The `version` of `manifest.json`; a breaking layout change raises it (design D11).
pub const FORMAT_VERSION: u32 = 1;
/// How long an export lease lives (design D11): the handler renews it every minute, and a
/// crashed replica's lease expires after this time.
pub const LEASE_TTL: SignedDuration = SignedDuration::from_mins(5);

/// The outcome of an export, recorded on its lease row (design D11, "Outcome").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseOutcome {
    /// The central directory was written; the download is complete.
    Finished,
    /// The export aborted (missing content, failed renewal, client gone).
    Failed,
}

/// The manifest data of a task as the admission read it (design D11): the fields the tombstone
/// would clear are already captured, so a deletion after the admission leaves the manifest
/// intact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportManifest {
    pub key: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    /// The persona handle.
    pub persona: String,
    /// The project key.
    pub project: String,
    pub status: String,
    pub created_at: Timestamp,
    pub closed_at: Option<Timestamp>,
    pub parent_key: Option<String>,
    pub pr_url: Option<String>,
    pub runs: Vec<ExportRun>,
}

/// One run of the manifest: its number, outcome, start and end time and usage per model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRun {
    pub number: i64,
    pub outcome: Option<String>,
    pub started_at: Timestamp,
    pub ended_at: Option<Timestamp>,
    pub usage: Vec<ExportModelUsage>,
}

/// The token counts of one model within a run, summed over `model_usage` and
/// `model_usage_totals` (D4), so a purged task exports the same values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportModelUsage {
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
}

/// An artifact of the task as the admission listed it: the name and the key of its stored
/// content (`None` for a row of the previous release, which carries the `content` column).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportArtifact {
    pub name: String,
    pub blob_key: Option<String>,
}

/// One transcript item as the export reads it: the columns of `transcript.jsonl` plus the run
/// number (design D11, "Layout").
#[derive(Debug, Clone, PartialEq)]
pub struct ExportItem {
    pub id: i64,
    pub run_number: i64,
    pub turn_id: String,
    pub revision: i64,
    pub kind: String,
    pub state: String,
    pub occurred_at: Timestamp,
    pub schema_version: i32,
    /// The stored canonical JSON of `transcript.v1.Item`, unchanged.
    pub payload: serde_json::Value,
}

/// What the admission of an export returns: the lease the handler renews, the manifest data,
/// the item bound (the highest transcript item id at the start) and the artifact list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportAdmission {
    pub lease_id: Uuid,
    pub task_id: TaskId,
    pub key: TaskKey,
    pub manifest: ExportManifest,
    pub item_bound: i64,
    pub artifacts: Vec<ExportArtifact>,
}

/// The details of the `task.export` audit entry (design D10).
#[derive(serde::Serialize)]
struct ExportAuditDetails<'a> {
    kind: &'a str,
    project: &'a str,
    format_version: u32,
    item_bound: i64,
}

/// The task row as the admission locks it.
struct ManifestTask {
    id: Uuid,
    key: String,
    kind: String,
    title: String,
    description: String,
    status: String,
    created_at: jiff_sqlx::Timestamp,
    closed_at: Option<jiff_sqlx::Timestamp>,
    pr_url: Option<String>,
    parent_key: Option<String>,
    project_key: String,
    persona_handle: String,
    deleted: bool,
}

/// Locks the task row `FOR SHARE` and returns it; [`DbError::TaskDeleted`] when the task was
/// deleted, [`DbError::NotFound`] for an unknown key.
async fn lock_task(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &TaskKey,
) -> Result<ManifestTask, DbError> {
    let task = sqlx::query_as!(
        ManifestTask,
        r#"SELECT t.id AS "id!", t.key AS "key!", t.kind AS "kind!", t.title AS "title!",
                  t.description AS "description!", t.status AS "status!",
                  t.created_at AS "created_at!", t.closed_at,
                  t.pr_url, parent.key AS "parent_key?",
                  p.key AS "project_key!", ps.handle AS "persona_handle!",
                  t.deleted_at IS NOT NULL AS "deleted!"
           FROM tasks t
           JOIN projects p ON p.id = t.project_id
           JOIN personas ps ON ps.id = t.persona_id
           LEFT JOIN tasks parent ON parent.id = t.parent_id
           WHERE t.key = $1
           FOR SHARE OF t"#,
        key.to_string()
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("task `{key}` not found")))?;
    if task.deleted {
        return Err(DbError::TaskDeleted(key.clone()));
    }
    Ok(task)
}

/// The runs of the task with their usage per model, summed over `model_usage` and
/// `model_usage_totals` (D4), so a purged task exports the same values.
async fn read_runs(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: Uuid,
) -> Result<Vec<ExportRun>, DbError> {
    let runs = sqlx::query!(
        r#"SELECT id AS "id!", number AS "number!", outcome, started_at AS "started_at!", ended_at
           FROM runs WHERE task_id = $1 ORDER BY number"#,
        task_id
    )
    .fetch_all(&mut **tx)
    .await?;
    let usage = sqlx::query!(
        r#"
        SELECT run_id AS "run_id!", model AS "model!",
               COALESCE(SUM(input_tokens), 0)::bigint AS "input_tokens!",
               COALESCE(SUM(output_tokens), 0)::bigint AS "output_tokens!",
               COALESCE(SUM(cache_read_tokens), 0)::bigint AS "cache_read_tokens!",
               COALESCE(SUM(cache_write_tokens), 0)::bigint AS "cache_write_tokens!"
        FROM (
            SELECT u.run_id, COALESCE(NULLIF(u.model, ''), 'unknown') AS model,
                   u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens
            FROM model_usage u JOIN runs r ON r.id = u.run_id
            WHERE r.task_id = $1 AND u.usage_known
            UNION ALL
            SELECT t.run_id, COALESCE(NULLIF(t.model, ''), 'unknown') AS model,
                   t.input_tokens, t.output_tokens, t.cache_read_tokens, t.cache_write_tokens
            FROM model_usage_totals t
            WHERE t.task_id = $1 AND t.run_id IS NOT NULL
              AND t.requests > t.unknown_requests
        ) u
        GROUP BY run_id, model
        ORDER BY run_id, 2
        "#,
        task_id
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(runs
        .into_iter()
        .map(|run| ExportRun {
            number: run.number,
            outcome: run.outcome,
            started_at: run.started_at.into(),
            ended_at: run.ended_at.map(Into::into),
            usage: usage
                .iter()
                .filter(|u| u.run_id == run.id)
                .map(|u| ExportModelUsage {
                    model: u.model.clone(),
                    input_tokens: u.input_tokens,
                    output_tokens: u.output_tokens,
                    cache_read_tokens: u.cache_read_tokens,
                    cache_write_tokens: u.cache_write_tokens,
                })
                .collect(),
        })
        .collect())
}

/// Admits the export of the task `key` (design D11, "Admission"): one transaction locks the
/// task row `FOR SHARE`, refuses a deleted task ([`DbError::TaskDeleted`]), reads the manifest
/// data, the item bound and the artifact list, writes the `task.export` audit entry and inserts
/// the export lease. A deletion commits either before the admission (the export is refused) or
/// after it (the manifest already holds what the tombstone clears).
pub async fn admit_export(
    pool: &PgPool,
    key: &TaskKey,
    principal: &Principal,
    now: Timestamp,
) -> Result<ExportAdmission, DbError> {
    let mut tx = pool.begin().await?;
    let task = lock_task(&mut tx, key).await?;
    let runs = read_runs(&mut tx, task.id).await?;
    let item_bound = sqlx::query_scalar!(
        r#"SELECT COALESCE(MAX(id), 0) AS "bound!" FROM transcript_items WHERE task_id = $1"#,
        task.id
    )
    .fetch_one(&mut *tx)
    .await?;
    let artifacts = sqlx::query!(
        r#"SELECT name AS "name!", blob_key FROM task_artifacts WHERE task_id = $1 ORDER BY name"#,
        task.id
    )
    .fetch_all(&mut *tx)
    .await?;
    let details = ExportAuditDetails {
        kind: &task.kind,
        project: &task.project_key,
        format_version: FORMAT_VERSION,
        item_bound,
    };
    let entry = NewAuditEntry::new(
        principal.clone(),
        Vec::new(),
        "task.export",
        "task",
        task.key.clone(),
    )
    .with_details(&details)?;
    write_audit_entry(&mut *tx, &entry).await?;
    let lease_id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO task_export_leases (id, task_id, expires_at) VALUES ($1, $2, $3)",
        lease_id,
        task.id,
        (now + LEASE_TTL).to_sqlx()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ExportAdmission {
        lease_id,
        task_id: TaskId::from_uuid(task.id),
        key: task.key.parse()?,
        manifest: ExportManifest {
            key: task.key,
            kind: task.kind,
            title: task.title,
            description: task.description,
            persona: task.persona_handle,
            project: task.project_key,
            status: task.status,
            created_at: task.created_at.into(),
            closed_at: task.closed_at.map(Into::into),
            parent_key: task.parent_key,
            pr_url: task.pr_url,
            runs,
        },
        item_bound,
        artifacts: artifacts
            .into_iter()
            .map(|row| ExportArtifact {
                name: row.name,
                blob_key: row.blob_key,
            })
            .collect(),
    })
}

/// Renews the lease `lease_id` to `now` + [`LEASE_TTL`] (design D11): under the task row lock
/// `FOR SHARE`, only a lease that has not expired and not ended, on a task without
/// `purge_started_at`. Returns `false` when the renewal is refused; the handler aborts the
/// export then, with the same error as missing content. The `FOR SHARE` serializes with the
/// purge claim's `FOR UPDATE`, so a purge never starts under a live lease.
pub async fn renew_lease(pool: &PgPool, lease_id: Uuid, now: Timestamp) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query!(
        r#"SELECT t.purge_started_at IS NOT NULL AS "purging!",
                  l.expires_at > $2 AS "live!",
                  l.finished_at IS NULL AND l.failed_at IS NULL AS "open!"
           FROM task_export_leases l JOIN tasks t ON t.id = l.task_id
           WHERE l.id = $1
           FOR SHARE OF t"#,
        lease_id,
        now.to_sqlx()
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    if row.purging || !row.live || !row.open {
        return Ok(false);
    }
    let renewed = sqlx::query!(
        "UPDATE task_export_leases SET expires_at = $2 WHERE id = $1",
        lease_id,
        (now + LEASE_TTL).to_sqlx()
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(renewed == 1)
}

/// Records the outcome of the export on its lease row (design D11, "Outcome"): `finished_at`
/// when the central directory was written, `failed_at` on any abort. The delete confirmation
/// reads this to know that "Export first" succeeded; the scan removes ended rows after an hour.
pub async fn record_outcome(
    pool: &PgPool,
    lease_id: Uuid,
    outcome: LeaseOutcome,
    now: Timestamp,
) -> Result<(), DbError> {
    match outcome {
        LeaseOutcome::Finished => {
            sqlx::query!(
                "UPDATE task_export_leases SET finished_at = $2 WHERE id = $1",
                lease_id,
                now.to_sqlx()
            )
            .execute(pool)
            .await?;
        }
        LeaseOutcome::Failed => {
            sqlx::query!(
                "UPDATE task_export_leases SET failed_at = $2 WHERE id = $1",
                lease_id,
                now.to_sqlx()
            )
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}

/// One page of the task's transcript items, by `id` above `after_id` up to the `bound` the
/// admission read, in id order, each in its current state (design D11, "Consistency"). The
/// read does not filter `deleted_at`: an export that started before a deletion still reads its
/// content. Items inserted after the admission have a higher id and stay out.
pub async fn export_items_page(
    pool: &PgPool,
    task_id: TaskId,
    after_id: i64,
    bound: i64,
    limit: i64,
) -> Result<Vec<ExportItem>, DbError> {
    items_page(pool, task_id, after_id, bound, limit, None).await
}

/// One page of the task's user and agent message items, for `conversation.md` (design D11):
/// the same read as [`export_items_page`], restricted to the two message kinds.
pub async fn export_message_items_page(
    pool: &PgPool,
    task_id: TaskId,
    after_id: i64,
    bound: i64,
    limit: i64,
) -> Result<Vec<ExportItem>, DbError> {
    items_page(
        pool,
        task_id,
        after_id,
        bound,
        limit,
        Some(&[KIND_USER_MESSAGE, KIND_AGENT_MESSAGE]),
    )
    .await
}

/// The page read of [`export_items_page`] and [`export_message_items_page`]; `kinds` restricts
/// the kinds when set.
async fn items_page(
    pool: &PgPool,
    task_id: TaskId,
    after_id: i64,
    bound: i64,
    limit: i64,
    kinds: Option<&[&str]>,
) -> Result<Vec<ExportItem>, DbError> {
    let kinds: Option<Vec<String>> = kinds.map(|k| k.iter().map(|s| (*s).to_owned()).collect());
    let rows = sqlx::query!(
        r#"SELECT i.id AS "id!", r.number AS "run_number!", i.turn_id AS "turn_id!",
                  i.revision AS "revision!", i.kind AS "kind!", i.state AS "state!",
                  i.occurred_at AS "occurred_at!", i.schema_version AS "schema_version!",
                  i.payload AS "payload!"
           FROM transcript_items i JOIN runs r ON r.id = i.run_id
           WHERE i.task_id = $1 AND i.id > $2 AND i.id <= $3
             AND ($5::text[] IS NULL OR i.kind = ANY($5))
           ORDER BY i.id LIMIT $4"#,
        task_id.as_uuid(),
        after_id,
        bound,
        limit,
        kinds.as_deref()
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(ExportItem {
                id: row.id,
                run_number: row.run_number,
                turn_id: row.turn_id,
                revision: row.revision,
                kind: row.kind,
                state: row.state,
                occurred_at: row.occurred_at.into(),
                schema_version: row.schema_version,
                payload: row.payload,
            })
        })
        .collect()
}

/// The content of one artifact of the admission's list (design D11, D13): through the blob
/// store when the row has a `blob_key`, else the `content` column (a row of the previous
/// release). Unlike the UI read paths this does not re-read the metadata when a key is gone: an
/// artifact replaced or removed while the export runs aborts the export, so the archive is
/// never valid but incomplete.
pub async fn read_export_artifact(
    pool: &PgPool,
    task_id: TaskId,
    artifact: &ExportArtifact,
) -> Result<Vec<u8>, DbError> {
    let gone = || {
        DbError::InvalidData(format!(
            "the content of artifact `{}` is gone",
            artifact.name
        ))
    };
    match artifact.blob_key.as_deref() {
        Some(path) => {
            let key = BlobKey::parse(path)?;
            PgBlobStore::new(pool.clone())
                .get(&key)
                .await?
                .map(|data| data.to_vec())
                .ok_or_else(gone)
        }
        None => sqlx::query_scalar!(
            "SELECT content FROM task_artifacts WHERE task_id = $1 AND name = $2",
            task_id.as_uuid(),
            artifact.name
        )
        .fetch_optional(pool)
        .await?
        .ok_or_else(gone)?
        .ok_or_else(gone),
    }
}

/// The blob hashes the task refers to through `blob_refs` (design D6, D11). The export writes
/// the union of these and the hashes found in the payloads of the items it wrote, so a
/// reference the backfill skipped is still checked.
pub async fn export_blob_hashes(pool: &PgPool, task_id: TaskId) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT sha256 FROM blob_refs WHERE task_id = $1 ORDER BY sha256",
        task_id.as_uuid()
    )
    .fetch_all(pool)
    .await?)
}

#[cfg(test)]
mod tests;
