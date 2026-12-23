//! Log output of image builds: chunks per container, capped at the last 10 MiB (design D1, D4).

use df_core::{BuildContainer, ImageBuildId};
use sqlx::{PgExecutor, PgPool};

use crate::notify::{Notification, publish};
use crate::pool::DbError;

/// Most log bytes kept per build; the oldest chunks beyond it are dropped.
pub const LOG_CAP_BYTES: i64 = 10 * 1024 * 1024;

/// The container of a build pod a log chunk comes from.
pub type LogContainer = BuildContainer;

fn parse_container(value: &str) -> Result<LogContainer, DbError> {
    match value {
        "builder" => Ok(BuildContainer::Builder),
        "pusher" => Ok(BuildContainer::Pusher),
        other => Err(DbError::InvalidData(format!("log container `{other}`"))),
    }
}

/// A stored piece of build output. Chunks end at a line break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogChunk {
    pub id: i64,
    pub container: LogContainer,
    pub text: String,
}

/// Stores `text` as the next chunk of the build's log, announces it, and drops the oldest chunks
/// while the stored output exceeds [`LOG_CAP_BYTES`]. `Ok(false)` when build retention already
/// deleted the log (design D2): nothing is stored or announced, so a follower that still reads
/// the pod stores nothing after the deletion and still reads to the end.
pub async fn append_log(
    pool: &PgPool,
    build: ImageBuildId,
    container: LogContainer,
    text: &str,
) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    // The row lock serializes with delete_log, which sets the marker under the same lock before
    // deleting the chunks: once the marker is set, nothing is stored or announced any more.
    let deleted = sqlx::query_scalar!(
        r#"SELECT log_deleted_at IS NOT NULL AS "deleted!" FROM image_builds
           WHERE id = $1 FOR UPDATE"#,
        build.as_uuid()
    )
    .fetch_one(&mut *tx)
    .await?;
    if deleted {
        return Ok(false);
    }
    let id = sqlx::query_scalar!(
        "INSERT INTO image_build_logs (build_id, container, chunk) VALUES ($1, $2, $3)
         RETURNING id",
        build.as_uuid(),
        container.as_str(),
        text
    )
    .fetch_one(&mut *tx)
    .await?;
    let oldest = sqlx::query!(
        r#"SELECT id, octet_length(chunk)::BIGINT AS "bytes!" FROM image_build_logs
           WHERE build_id = $1 ORDER BY id"#,
        build.as_uuid()
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut excess = oldest.iter().map(|c| c.bytes).sum::<i64>() - LOG_CAP_BYTES;
    let mut dropped = 0;
    let mut last_dropped = None;
    for chunk in oldest.iter().filter(|c| c.id != id) {
        if excess <= 0 {
            break;
        }
        excess -= chunk.bytes;
        dropped += chunk.bytes;
        last_dropped = Some(chunk.id);
    }
    if let Some(last) = last_dropped {
        sqlx::query!(
            "DELETE FROM image_build_logs WHERE build_id = $1 AND id <= $2",
            build.as_uuid(),
            last
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "UPDATE image_builds SET log_dropped_bytes = log_dropped_bytes + $2 WHERE id = $1",
            build.as_uuid(),
            dropped
        )
        .execute(&mut *tx)
        .await?;
    }
    publish(
        &mut *tx,
        &Notification::ImageBuildLog {
            build_id: build,
            id,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// The chunks of the build's log with an id above `after`, oldest first, at most `limit`.
pub async fn list_log(
    executor: impl PgExecutor<'_>,
    build: ImageBuildId,
    after: i64,
    limit: i64,
) -> Result<Vec<LogChunk>, DbError> {
    sqlx::query!(
        "SELECT id, container, chunk FROM image_build_logs
         WHERE build_id = $1 AND id > $2 ORDER BY id LIMIT $3",
        build.as_uuid(),
        after,
        limit
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|row| {
        Ok(LogChunk {
            id: row.id,
            container: parse_container(&row.container)?,
            text: row.chunk,
        })
    })
    .collect()
}

/// Where the stored log of a build stands after the chunk `upto`: the lines before the next one
/// and the container that wrote the last chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogPosition {
    /// Number of lines (line breaks) in the chunks up to `upto`.
    pub lines: i64,
    pub last_container: Option<LogContainer>,
}

/// The [`LogPosition`] after the chunks with an id up to `upto`.
pub async fn log_position(
    executor: impl PgExecutor<'_> + Copy,
    build: ImageBuildId,
    upto: i64,
) -> Result<LogPosition, DbError> {
    let lines = sqlx::query_scalar!(
        r#"SELECT COALESCE(SUM(length(chunk) - length(replace(chunk, E'\n', ''))), 0)::BIGINT
                  AS "lines!"
           FROM image_build_logs WHERE build_id = $1 AND id <= $2"#,
        build.as_uuid(),
        upto
    )
    .fetch_one(executor)
    .await?;
    let last = sqlx::query_scalar!(
        "SELECT container FROM image_build_logs WHERE build_id = $1 AND id <= $2
         ORDER BY id DESC LIMIT 1",
        build.as_uuid(),
        upto
    )
    .fetch_optional(executor)
    .await?;
    Ok(LogPosition {
        lines,
        last_container: last.as_deref().map(parse_container).transpose()?,
    })
}

/// Clears the stored log of the build and resets its dropped-bytes counter: a follower that
/// takes over starts from the container's first line. Build retention deletes a log with
/// [`super::delete_log`] instead; once its marker is set, a reset writes nothing either (same
/// row lock as [`append_log`]).
pub async fn reset_log(pool: &PgPool, build: ImageBuildId) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let deleted = sqlx::query_scalar!(
        r#"SELECT log_deleted_at IS NOT NULL AS "deleted!" FROM image_builds
           WHERE id = $1 FOR UPDATE"#,
        build.as_uuid()
    )
    .fetch_one(&mut *tx)
    .await?;
    if deleted {
        return Ok(());
    }
    sqlx::query!(
        "DELETE FROM image_build_logs WHERE build_id = $1",
        build.as_uuid()
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE image_builds SET log_dropped_bytes = 0 WHERE id = $1",
        build.as_uuid()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
