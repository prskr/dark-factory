//! Build retention (change `image-build-retention`, design D1, D2, D3): the builds due for
//! retention, the deletion of a build's log, the record of an image delete or its refusal, and
//! the check whether an image is still in use.

use df_core::{ImageBuildId, ImageBuildState, ProjectId};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use sqlx::{PgExecutor, PgPool};

use super::{BuildRow, ImageBuild};
use crate::pool::DbError;
use crate::runs::interval_seconds;

/// The terminal states of a build as the `text[]` argument of `state = ANY($n)`.
fn finished_states() -> Vec<String> {
    ImageBuildState::TERMINAL
        .iter()
        .map(|state| (*state).to_owned())
        .collect()
}

/// The builds due for build retention at `now` (design D1): finished at least
/// `retention_seconds` ago, neither the project's latest succeeded build nor its latest
/// finished build (by number), and still holding a log or an image to delete. Oldest finished
/// first. The due rule itself is the SQL function `build_retention_due`, shared with
/// [`image_in_use`].
pub async fn due_builds(
    executor: impl PgExecutor<'_>,
    now: Timestamp,
    retention_seconds: u64,
) -> Result<Vec<ImageBuild>, DbError> {
    sqlx::query_as!(
        BuildRow,
        r#"SELECT b.id, b.project_id, p.key AS project_key, b.number, b.state, b.commit_sha,
                  b.base_branch, b.context_hash, b.image_ref, b.digest, b.failure_reason,
                  b.created_by, b.created_at AS "created_at: jiff_sqlx::Timestamp",
                  b.started_at AS "started_at: jiff_sqlx::Timestamp",
                  b.heartbeat_at AS "heartbeat_at: jiff_sqlx::Timestamp",
                  b.finished_at AS "finished_at: jiff_sqlx::Timestamp", b.log_dropped_bytes,
                  b.log_deleted_at AS "log_deleted_at: jiff_sqlx::Timestamp",
                  b.image_deleted_at AS "image_deleted_at: jiff_sqlx::Timestamp",
                  b.image_delete_error
           FROM image_builds b JOIN projects p ON p.id = b.project_id
           WHERE build_retention_due(b.id, $1, $2, $3)
             AND (b.log_deleted_at IS NULL
                  OR (b.digest IS NOT NULL AND b.image_deleted_at IS NULL
                      AND b.image_delete_error IS NULL))
           ORDER BY b.finished_at, b.number"#,
        &finished_states(),
        now.to_sqlx(),
        interval_seconds(retention_seconds),
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(ImageBuild::try_from)
    .collect()
}

/// Deletes the stored log of a due build and records when (design D2): one transaction, and
/// the dropped-bytes counter stays as it is. The marker is set before the chunks are deleted,
/// under the row lock [`super::append_log`] takes, so a concurrent append stores nothing once
/// the marker is set. `false` when the log was already deleted.
pub async fn delete_log(pool: &PgPool, build: ImageBuildId) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    let deleted = sqlx::query_scalar!(
        r#"UPDATE image_builds SET log_deleted_at = now()
           WHERE id = $1 AND log_deleted_at IS NULL RETURNING id"#,
        build.as_uuid()
    )
    .fetch_optional(&mut *tx)
    .await?
    .is_some();
    sqlx::query!(
        "DELETE FROM image_build_logs WHERE build_id = $1",
        build.as_uuid()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(deleted)
}

/// Records that the registry deleted the build's image (design D5 `Deleted`). `false` when the
/// delete was already recorded.
pub async fn record_image_deleted(pool: &PgPool, build: ImageBuildId) -> Result<bool, DbError> {
    let recorded = sqlx::query_scalar!(
        r#"UPDATE image_builds SET image_deleted_at = now()
           WHERE id = $1 AND image_deleted_at IS NULL RETURNING id"#,
        build.as_uuid()
    )
    .fetch_optional(pool)
    .await?
    .is_some();
    Ok(recorded)
}

/// Records the registry's refusal of the image delete (design D5 `Refused`): set once, never
/// retried. `false` when a refusal was already recorded.
pub async fn record_image_refused(
    pool: &PgPool,
    build: ImageBuildId,
    error: &str,
) -> Result<bool, DbError> {
    let recorded = sqlx::query_scalar!(
        r#"UPDATE image_builds SET image_delete_error = $2
           WHERE id = $1 AND image_delete_error IS NULL RETURNING id"#,
        build.as_uuid(),
        error
    )
    .fetch_optional(pool)
    .await?
    .is_some();
    Ok(recorded)
}

/// Whether the image `<repository>@<digest>` is still in use (design D3): a run that has not
/// ended pins it, through any build, also one of another project — with a tagged reference
/// (`<repository>:<tag>@<digest>`) or a digest-only one (`<repository>@<digest>`, a project
/// Image that names no tag); or a build of `project` that is not due at `now` — the kept builds
/// and any build still within its retention time — has the same digest. `repository` is the
/// build's `image_ref` without its tag. The due rule is the SQL function
/// `build_retention_due`, shared with [`due_builds`].
pub async fn image_in_use(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
    repository: &str,
    digest: &str,
    now: Timestamp,
    retention_seconds: u64,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT (EXISTS (
               SELECT 1 FROM runs r
               WHERE r.ended_at IS NULL
                 AND right(r.image, char_length($3) + 1) = '@' || $3
                 AND (left(r.image, char_length($2) + 1) = $2 || ':'
                      OR r.image = $2 || '@' || $3)
           ) OR EXISTS (
               SELECT 1 FROM image_builds k
               WHERE k.project_id = $1 AND k.digest = $3
                 AND NOT build_retention_due(k.id, $4, $5, $6)
           )) AS "in_use!""#,
        project.as_uuid(),
        repository,
        digest,
        &finished_states(),
        now.to_sqlx(),
        interval_seconds(retention_seconds),
    )
    .fetch_one(executor)
    .await?)
}
