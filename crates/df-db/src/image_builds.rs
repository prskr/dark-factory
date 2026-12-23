//! Image builds of projects that build their project image (`specs/image-builds`, design D1, D2).
//!
//! A build row carries the state machine (`queued`, `preparing`, `running`, then one of three
//! terminal states); every transition out of an active state is conditional on the state it was
//! read in, so replicas that race (a cancel against the worker that creates the pod) never
//! overwrite each other.

use df_core::{ImageBuildId, ImageBuildState, ProjectId};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde_json::json;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::Actor;
use crate::notify::{Notification, publish};
use crate::pool::DbError;

mod follow_lock;
mod logs;
mod retention;

pub use follow_lock::{FollowLock, try_follow};
pub use logs::{
    LOG_CAP_BYTES, LogChunk, LogContainer, LogPosition, append_log, list_log, log_position,
    reset_log,
};
pub use retention::{
    delete_log, due_builds, image_in_use, record_image_deleted, record_image_refused,
};

/// Key of the transaction-level advisory lock that serializes the dispatch of queued builds.
const DISPATCH_LOCK_KEY: i64 = 0x4442_5f49_4d47_4244;

/// An image build of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageBuild {
    pub id: ImageBuildId,
    pub project_id: ProjectId,
    /// Key of the project, for links and audit entries.
    pub project_key: String,
    /// Unique per project, starting at 1.
    pub number: i64,
    pub state: ImageBuildState,
    pub commit_sha: Option<String>,
    pub base_branch: Option<String>,
    pub context_hash: Option<String>,
    /// The tag the image is pushed under.
    pub image_ref: Option<String>,
    /// Digest the pusher reported, `sha256:<hex>`.
    pub digest: Option<String>,
    pub failure_reason: Option<String>,
    /// Display name of the board member who started the build.
    pub created_by: String,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub heartbeat_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub log_dropped_bytes: i64,
    /// When build retention deleted the stored log.
    pub log_deleted_at: Option<Timestamp>,
    /// When build retention deleted the image from the registry.
    pub image_deleted_at: Option<Timestamp>,
    /// The registry's refusal of the image delete; set once, never retried.
    pub image_delete_error: Option<String>,
}

impl ImageBuild {
    /// The image by digest, `<tag>@<digest>`; `None` until the build succeeded.
    pub fn digest_reference(&self) -> Option<String> {
        match (&self.image_ref, &self.digest) {
            (Some(image), Some(digest)) if self.state == ImageBuildState::Succeeded => {
                Some(format!("{image}@{digest}"))
            }
            _ => None,
        }
    }
}

/// How a build ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildOutcome {
    Succeeded { digest: String },
    Failed { reason: String },
}

/// A build row as the `query_as!` macros read it; shared with the retention queries.
pub(crate) struct BuildRow {
    id: Uuid,
    project_id: Uuid,
    project_key: String,
    number: i64,
    state: String,
    commit_sha: Option<String>,
    base_branch: Option<String>,
    context_hash: Option<String>,
    image_ref: Option<String>,
    digest: Option<String>,
    failure_reason: Option<String>,
    created_by: String,
    created_at: jiff_sqlx::Timestamp,
    started_at: Option<jiff_sqlx::Timestamp>,
    heartbeat_at: Option<jiff_sqlx::Timestamp>,
    finished_at: Option<jiff_sqlx::Timestamp>,
    log_dropped_bytes: i64,
    log_deleted_at: Option<jiff_sqlx::Timestamp>,
    image_deleted_at: Option<jiff_sqlx::Timestamp>,
    image_delete_error: Option<String>,
}

impl TryFrom<BuildRow> for ImageBuild {
    type Error = DbError;

    fn try_from(row: BuildRow) -> Result<Self, DbError> {
        Ok(Self {
            id: row.id.into(),
            project_id: row.project_id.into(),
            project_key: row.project_key,
            number: row.number,
            state: row.state.parse()?,
            commit_sha: row.commit_sha,
            base_branch: row.base_branch,
            context_hash: row.context_hash,
            image_ref: row.image_ref,
            digest: row.digest,
            failure_reason: row.failure_reason,
            created_by: row.created_by,
            created_at: row.created_at.to_jiff(),
            started_at: row.started_at.map(jiff_sqlx::Timestamp::to_jiff),
            heartbeat_at: row.heartbeat_at.map(jiff_sqlx::Timestamp::to_jiff),
            finished_at: row.finished_at.map(jiff_sqlx::Timestamp::to_jiff),
            log_dropped_bytes: row.log_dropped_bytes,
            log_deleted_at: row.log_deleted_at.map(jiff_sqlx::Timestamp::to_jiff),
            image_deleted_at: row.image_deleted_at.map(jiff_sqlx::Timestamp::to_jiff),
            image_delete_error: row.image_delete_error,
        })
    }
}

/// Reads one build by its id.
pub async fn get_build(
    executor: impl PgExecutor<'_>,
    id: ImageBuildId,
) -> Result<Option<ImageBuild>, DbError> {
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
           WHERE b.id = $1"#,
        id.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    .map(ImageBuild::try_from)
    .transpose()
}

/// Reads build `number` of the project with key `project_key`.
pub async fn get_build_by_number(
    executor: impl PgExecutor<'_>,
    project_key: &str,
    number: i64,
) -> Result<Option<ImageBuild>, DbError> {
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
           WHERE p.key = $1 AND b.number = $2"#,
        project_key,
        number
    )
    .fetch_optional(executor)
    .await?
    .map(ImageBuild::try_from)
    .transpose()
}

/// The builds of a project, newest first.
pub async fn list_builds(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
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
           WHERE b.project_id = $1 ORDER BY b.number DESC"#,
        project.as_uuid()
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(ImageBuild::try_from)
    .collect()
}

/// The latest build of a project that wasn't cancelled: the one that decides whether the project
/// has a usable image (`specs/image-builds`, "Project image state").
pub async fn decisive_build(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<Option<ImageBuild>, DbError> {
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
           WHERE b.id = decisive_build_id($1)"#,
        project.as_uuid()
    )
    .fetch_optional(executor)
    .await?
    .map(ImageBuild::try_from)
    .transpose()
}

/// The builds that are not over, oldest first.
pub async fn active_builds(executor: impl PgExecutor<'_>) -> Result<Vec<ImageBuild>, DbError> {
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
           WHERE b.state = ANY($1) ORDER BY b.created_at"#,
        &active_states()
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(ImageBuild::try_from)
    .collect()
}

fn active_states() -> Vec<String> {
    ImageBuildState::ACTIVE
        .iter()
        .map(|state| (*state).to_owned())
        .collect()
}

fn occupying_states() -> Vec<String> {
    ImageBuildState::OCCUPYING_A_SLOT
        .iter()
        .map(|state| (*state).to_owned())
        .collect()
}

/// Starts a build of `project`: cancels the project's active builds and queues the next one, in
/// one transaction, and audits the start.
pub async fn start_build(
    pool: &PgPool,
    actor: Actor<'_>,
    project: ProjectId,
) -> Result<ImageBuild, DbError> {
    let mut tx = pool.begin().await?;
    let build = start_build_in(&mut tx, actor, project.as_uuid()).await?;
    tx.commit().await?;
    Ok(build)
}

pub(crate) async fn start_build_in(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    project: Uuid,
) -> Result<ImageBuild, DbError> {
    // The project row serializes the numbering of its builds.
    let key = sqlx::query_scalar!("SELECT key FROM projects WHERE id = $1 FOR UPDATE", project)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("project `{project}`")))?;
    cancel_active_in(tx, actor, project).await?;
    let id = ImageBuildId::new();
    let number = sqlx::query_scalar!(
        r#"INSERT INTO image_builds (id, project_id, number, created_by)
           VALUES ($1, $2,
                   (SELECT COALESCE(MAX(number), 0) + 1 FROM image_builds WHERE project_id = $2),
                   $3)
           RETURNING number"#,
        id.as_uuid(),
        project,
        actor.principal.display_name()
    )
    .fetch_one(&mut **tx)
    .await?;
    audit(tx, actor, "image_build.start", &key, number, id).await?;
    publish(&mut **tx, &Notification::ImageBuildChanged { build_id: id }).await?;
    get_build(&mut **tx, id)
        .await?
        .ok_or_else(|| DbError::NotFound(format!("image build `{id}`")))
}

/// Cancels the queued, preparing or running builds of `project` in `tx` and audits each
/// cancellation with `actor`, whose change (a newer build, a switched image source) ended them.
pub(crate) async fn cancel_active_in(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    project: Uuid,
) -> Result<(), DbError> {
    let cancelled = sqlx::query!(
        r#"UPDATE image_builds b SET state = 'cancelled', finished_at = now()
           FROM projects p
           WHERE b.project_id = $1 AND p.id = b.project_id AND b.state = ANY($2)
           RETURNING b.id, b.number AS "number!", p.key AS "project_key!""#,
        project,
        &active_states()
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in cancelled {
        let id = ImageBuildId::from(row.id);
        audit(
            tx,
            actor,
            "image_build.cancel",
            &row.project_key,
            row.number,
            id,
        )
        .await?;
        publish(&mut **tx, &Notification::ImageBuildChanged { build_id: id }).await?;
    }
    Ok(())
}

/// Cancels the queued or running build `id` and audits it. `false` when the build is over.
pub async fn cancel_build(
    pool: &PgPool,
    actor: Actor<'_>,
    id: ImageBuildId,
) -> Result<bool, DbError> {
    let mut tx = pool.begin().await?;
    let cancelled = sqlx::query!(
        r#"UPDATE image_builds b SET state = 'cancelled', finished_at = now()
           FROM projects p
           WHERE b.id = $1 AND p.id = b.project_id AND b.state = ANY($2)
           RETURNING p.key AS "project_key!", b.number AS "number!""#,
        id.as_uuid(),
        &active_states()
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = cancelled else {
        return Ok(false);
    };
    audit(
        &mut tx,
        actor,
        "image_build.cancel",
        &row.project_key,
        row.number,
        id,
    )
    .await?;
    publish(&mut *tx, &Notification::ImageBuildChanged { build_id: id }).await?;
    tx.commit().await?;
    Ok(true)
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    action: &str,
    project_key: &str,
    number: i64,
    id: ImageBuildId,
) -> Result<(), DbError> {
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        action,
        "image_build",
        format!("{project_key}#{number}"),
    )
    .with_details(&json!({ "id": id, "project": project_key, "number": number }))?;
    write_audit_entry(&mut **tx, &entry).await?;
    Ok(())
}

/// Moves queued builds to `preparing`, oldest first, while `max_concurrent` allows (builds in
/// `preparing` or `running` count). Returns the builds this call dispatched.
pub async fn dispatch_queued(
    pool: &PgPool,
    max_concurrent: Option<u32>,
) -> Result<Vec<ImageBuild>, DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query!("SELECT pg_advisory_xact_lock($1)", DISPATCH_LOCK_KEY)
        .execute(&mut *tx)
        .await?;
    let free = match max_concurrent {
        Some(max) => {
            let running = sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "count!" FROM image_builds WHERE state = ANY($1)"#,
                &occupying_states()
            )
            .fetch_one(&mut *tx)
            .await?;
            i64::from(max).saturating_sub(running)
        }
        None => i64::MAX,
    };
    let ids = sqlx::query_scalar!(
        r#"UPDATE image_builds SET state = 'preparing', started_at = now(), heartbeat_at = now()
           WHERE id IN (SELECT id FROM image_builds WHERE state = 'queued'
                        ORDER BY created_at, number LIMIT $1)
           RETURNING id"#,
        free.max(0)
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut builds = Vec::with_capacity(ids.len());
    for id in ids {
        publish(
            &mut *tx,
            &Notification::ImageBuildChanged {
                build_id: id.into(),
            },
        )
        .await?;
        if let Some(build) = get_build(&mut *tx, id.into()).await? {
            builds.push(build);
        }
    }
    tx.commit().await?;
    builds.sort_by_key(|b| (b.created_at, b.number));
    Ok(builds)
}

/// Marks a sign of life of the worker that prepares build `id`.
pub async fn heartbeat(executor: impl PgExecutor<'_>, id: ImageBuildId) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE image_builds SET heartbeat_at = now() WHERE id = $1 AND state = 'preparing'",
        id.as_uuid()
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Records the commit and branch a preparing build reads.
pub async fn record_commit(
    executor: impl PgExecutor<'_>,
    id: ImageBuildId,
    commit_sha: &str,
    base_branch: &str,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE image_builds SET commit_sha = $2, base_branch = $3, heartbeat_at = now()
         WHERE id = $1 AND state = 'preparing'",
        id.as_uuid(),
        commit_sha,
        base_branch
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Records the context hash and the image tag of a preparing build.
pub async fn record_context(
    executor: impl PgExecutor<'_>,
    id: ImageBuildId,
    context_hash: &str,
    image_ref: &str,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE image_builds SET context_hash = $2, image_ref = $3, heartbeat_at = now()
         WHERE id = $1 AND state = 'preparing'",
        id.as_uuid(),
        context_hash,
        image_ref
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Moves a preparing build to `running`. `false` when it was cancelled (or ended) meanwhile:
/// the caller must not create a pod then.
pub async fn mark_running(pool: &PgPool, id: ImageBuildId) -> Result<bool, DbError> {
    let moved = sqlx::query_scalar!(
        "UPDATE image_builds SET state = 'running', heartbeat_at = now()
         WHERE id = $1 AND state = 'preparing' RETURNING id",
        id.as_uuid()
    )
    .fetch_optional(pool)
    .await?
    .is_some();
    if moved {
        publish(pool, &Notification::ImageBuildChanged { build_id: id }).await?;
    }
    Ok(moved)
}

/// Ends an active build. `false` when it was already over (for example cancelled): the state
/// stays as it is.
pub async fn finish_build(
    pool: &PgPool,
    id: ImageBuildId,
    outcome: &BuildOutcome,
) -> Result<bool, DbError> {
    let (state, digest, reason) = match outcome {
        BuildOutcome::Succeeded { digest } => ("succeeded", Some(digest.as_str()), None),
        BuildOutcome::Failed { reason } => ("failed", None, Some(reason.as_str())),
    };
    let ended = sqlx::query_scalar!(
        "UPDATE image_builds SET state = $2, digest = $3, failure_reason = $4, finished_at = now()
         WHERE id = $1 AND state = ANY($5) RETURNING id",
        id.as_uuid(),
        state,
        digest,
        reason,
        &active_states()
    )
    .fetch_optional(pool)
    .await?
    .is_some();
    if ended {
        publish(pool, &Notification::ImageBuildChanged { build_id: id }).await?;
    }
    Ok(ended)
}

/// Fails the builds whose preparing worker has not shown a sign of life since `before`.
pub async fn fail_stale_preparing(
    pool: &PgPool,
    before: Timestamp,
) -> Result<Vec<ImageBuildId>, DbError> {
    let ids = sqlx::query_scalar!(
        "UPDATE image_builds
         SET state = 'failed', finished_at = now(),
             failure_reason = 'The control plane stopped preparing the build.'
         WHERE state = 'preparing' AND heartbeat_at < $1 RETURNING id",
        before.to_sqlx()
    )
    .fetch_all(pool)
    .await?;
    let ids: Vec<ImageBuildId> = ids.into_iter().map(Into::into).collect();
    for id in &ids {
        publish(pool, &Notification::ImageBuildChanged { build_id: *id }).await?;
    }
    Ok(ids)
}

#[cfg(test)]
mod tests;
