//! Routines (`routines` spec): a persona and a prompt in a project, fired by a cron expression in
//! a timezone. Every write runs in one transaction with its `routine.*` audit entry. Firing is in
//! [`fire`].

use df_core::schedule::Schedule;
use df_core::{PersonaId, ProjectId, ProjectKey, RoutineId, TaskId, TaskKey};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::PgPool;
use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::catalog::Actor;
use crate::pool::DbError;

mod fire;

pub use fire::{FireResult, Firing, fire_due, run_now};

/// What a firing did: created a task, or found the routine's last task still open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Created,
    Skipped,
}

impl Outcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Skipped => "skipped",
        }
    }

    fn parse(s: &str) -> Result<Self, DbError> {
        match s {
            "created" => Ok(Self::Created),
            "skipped" => Ok(Self::Skipped),
            other => Err(DbError::InvalidData(format!("routine outcome `{other}`"))),
        }
    }
}

/// The fields a board member edits. The project is fixed at creation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoutineInput {
    pub name: String,
    pub persona_id: PersonaId,
    pub prompt: String,
    pub schedule: String,
    pub timezone: String,
    pub enabled: bool,
}

/// A stored routine with the names the routines page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routine {
    pub id: RoutineId,
    pub project_id: ProjectId,
    pub project_key: ProjectKey,
    pub persona_name: String,
    pub input: RoutineInput,
    /// `None` while the routine is disabled.
    pub next_fire_at: Option<Timestamp>,
    pub last_fired_at: Option<Timestamp>,
    pub last_outcome: Option<Outcome>,
    /// The task the last firing created, or the open task that made it skip. `None` when the
    /// routine never fired or the task was deleted.
    pub last_task_id: Option<TaskId>,
    pub last_task_key: Option<TaskKey>,
}

struct Row {
    id: Uuid,
    project_id: Uuid,
    project_key: String,
    name: String,
    persona_id: Uuid,
    persona_name: String,
    prompt: String,
    schedule: String,
    timezone: String,
    enabled: bool,
    next_fire_at: Option<jiff_sqlx::Timestamp>,
    last_fired_at: Option<jiff_sqlx::Timestamp>,
    last_outcome: Option<String>,
    last_task_id: Option<Uuid>,
    last_task_key: Option<String>,
}

impl TryFrom<Row> for Routine {
    type Error = DbError;

    fn try_from(row: Row) -> Result<Self, DbError> {
        let invalid = |e: df_core::KeyError| DbError::InvalidData(e.to_string());
        Ok(Self {
            id: RoutineId::from_uuid(row.id),
            project_id: ProjectId::from_uuid(row.project_id),
            project_key: ProjectKey::new(row.project_key).map_err(invalid)?,
            persona_name: row.persona_name,
            input: RoutineInput {
                name: row.name,
                persona_id: PersonaId::from_uuid(row.persona_id),
                prompt: row.prompt,
                schedule: row.schedule,
                timezone: row.timezone,
                enabled: row.enabled,
            },
            next_fire_at: row.next_fire_at.map(Into::into),
            last_fired_at: row.last_fired_at.map(Into::into),
            last_outcome: row
                .last_outcome
                .as_deref()
                .map(Outcome::parse)
                .transpose()?,
            last_task_id: row.last_task_id.map(TaskId::from_uuid),
            last_task_key: row
                .last_task_key
                .map(|key| key.parse().map_err(|e: df_core::KeyError| invalid(e)))
                .transpose()?,
        })
    }
}

/// The routines, by project key and name; only those of `project` when given.
pub async fn list(pool: &PgPool, project: Option<ProjectId>) -> Result<Vec<Routine>, DbError> {
    sqlx::query_as!(
        Row,
        r#"
        SELECT r.id, r.project_id, p.key AS project_key, r.name, r.persona_id,
               pe.display_name AS persona_name, r.prompt, r.schedule, r.timezone, r.enabled,
               r.next_fire_at, r.last_fired_at, r.last_outcome, r.last_task_id,
               t.key AS "last_task_key?"
        FROM routines r
        JOIN projects p ON p.id = r.project_id
        JOIN personas pe ON pe.id = r.persona_id
        LEFT JOIN tasks t ON t.id = r.last_task_id
        WHERE $1::uuid IS NULL OR r.project_id = $1
        ORDER BY p.key, r.name
        "#,
        project.map(|id| id.as_uuid()),
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(Routine::try_from)
    .collect()
}

/// Routine `id`, `None` if it does not exist.
pub async fn get(pool: &PgPool, id: RoutineId) -> Result<Option<Routine>, DbError> {
    sqlx::query_as!(
        Row,
        r#"
        SELECT r.id, r.project_id, p.key AS project_key, r.name, r.persona_id,
               pe.display_name AS persona_name, r.prompt, r.schedule, r.timezone, r.enabled,
               r.next_fire_at, r.last_fired_at, r.last_outcome, r.last_task_id,
               t.key AS "last_task_key?"
        FROM routines r
        JOIN projects p ON p.id = r.project_id
        JOIN personas pe ON pe.id = r.persona_id
        LEFT JOIN tasks t ON t.id = r.last_task_id
        WHERE r.id = $1
        "#,
        id.as_uuid(),
    )
    .fetch_optional(pool)
    .await?
    .map(Routine::try_from)
    .transpose()
}

/// The first firing of `input` after `now`; `None` while disabled.
fn first_firing(input: &RoutineInput, now: Timestamp) -> Result<Option<Timestamp>, DbError> {
    if !input.enabled {
        return Ok(None);
    }
    let schedule = Schedule::parse(&input.schedule, &input.timezone)
        .map_err(|e| DbError::InvalidData(e.to_string()))?;
    Ok(schedule.next_after(now))
}

/// Creates a routine in `project_id`, enabled or not, and audits it. A name the project already
/// has is [`DbError::Conflict`].
pub async fn create(
    pool: &PgPool,
    actor: Actor<'_>,
    project_id: ProjectId,
    input: &RoutineInput,
    now: Timestamp,
) -> Result<RoutineId, DbError> {
    let next_fire_at = first_firing(input, now)?;
    let id = RoutineId::new();
    let mut tx = pool.begin().await?;
    let project_key = project_key(&mut tx, project_id).await?;
    sqlx::query!(
        "INSERT INTO routines (id, project_id, name, persona_id, prompt, schedule, timezone,
                               enabled, next_fire_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        id.as_uuid(),
        project_id.as_uuid(),
        input.name,
        input.persona_id.as_uuid(),
        input.prompt,
        input.schedule,
        input.timezone,
        input.enabled,
        next_fire_at.map(ToSqlx::to_sqlx),
    )
    .execute(&mut *tx)
    .await
    .map_err(name_taken)?;
    audit(
        &mut tx,
        actor,
        "create",
        id,
        &project_key,
        None,
        Some(input),
    )
    .await?;
    tx.commit().await?;
    Ok(id)
}

/// Saves the fields of routine `id` and audits the change. The next firing is recomputed from
/// `now` when the routine becomes enabled or its schedule or timezone changes, and cleared when
/// it is disabled. A name the project already has is [`DbError::Conflict`].
pub async fn update(
    pool: &PgPool,
    actor: Actor<'_>,
    id: RoutineId,
    input: &RoutineInput,
    now: Timestamp,
) -> Result<(), DbError> {
    save(pool, actor, id, now, |_| input.clone()).await
}

/// Switches routine `id` on or off like [`update`] and keeps its other fields as they are
/// under the row lock, so an edit saved meanwhile stays.
pub async fn set_enabled(
    pool: &PgPool,
    actor: Actor<'_>,
    id: RoutineId,
    enabled: bool,
    now: Timestamp,
) -> Result<(), DbError> {
    save(pool, actor, id, now, |current| RoutineInput {
        enabled,
        ..current
    })
    .await
}

/// Saves `change` applied to the locked fields of routine `id` and audits it as `update`.
async fn save(
    pool: &PgPool,
    actor: Actor<'_>,
    id: RoutineId,
    now: Timestamp,
    change: impl FnOnce(RoutineInput) -> RoutineInput,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let (project_key, before) = lock(&mut tx, id).await?;
    let input = &change(before.input());
    let unchanged_timing = before.enabled
        && input.enabled
        && before.schedule == input.schedule
        && before.timezone == input.timezone;
    let next_fire_at = if unchanged_timing {
        before.next_fire_at
    } else {
        first_firing(input, now)?
    };
    sqlx::query!(
        "UPDATE routines
         SET name = $2, persona_id = $3, prompt = $4, schedule = $5, timezone = $6, enabled = $7,
             next_fire_at = $8, updated_at = now()
         WHERE id = $1",
        id.as_uuid(),
        input.name,
        input.persona_id.as_uuid(),
        input.prompt,
        input.schedule,
        input.timezone,
        input.enabled,
        next_fire_at.map(ToSqlx::to_sqlx),
    )
    .execute(&mut *tx)
    .await
    .map_err(name_taken)?;
    audit(
        &mut tx,
        actor,
        "update",
        id,
        &project_key,
        Some(&before.input()),
        Some(input),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Deletes routine `id` and audits it. The tasks it created stay.
pub async fn delete(pool: &PgPool, actor: Actor<'_>, id: RoutineId) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let (project_key, before) = lock(&mut tx, id).await?;
    sqlx::query!("DELETE FROM routines WHERE id = $1", id.as_uuid())
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        actor,
        "delete",
        id,
        &project_key,
        Some(&before.input()),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The audited fields and the timing of a locked routine.
struct Locked {
    name: String,
    persona_id: Uuid,
    prompt: String,
    schedule: String,
    timezone: String,
    enabled: bool,
    next_fire_at: Option<Timestamp>,
}

impl Locked {
    fn input(&self) -> RoutineInput {
        RoutineInput {
            name: self.name.clone(),
            persona_id: PersonaId::from_uuid(self.persona_id),
            prompt: self.prompt.clone(),
            schedule: self.schedule.clone(),
            timezone: self.timezone.clone(),
            enabled: self.enabled,
        }
    }
}

/// Locks routine `id`; returns its project key and fields. [`DbError::NotFound`] if it is gone.
async fn lock(
    tx: &mut Transaction<'_, Postgres>,
    id: RoutineId,
) -> Result<(String, Locked), DbError> {
    let row = sqlx::query!(
        r#"
        SELECT p.key AS project_key, r.name, r.persona_id, r.prompt, r.schedule, r.timezone,
               r.enabled, r.next_fire_at
        FROM routines r JOIN projects p ON p.id = r.project_id
        WHERE r.id = $1
        FOR UPDATE OF r
        "#,
        id.as_uuid(),
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("routine `{id}`")))?;
    Ok((
        row.project_key,
        Locked {
            name: row.name,
            persona_id: row.persona_id,
            prompt: row.prompt,
            schedule: row.schedule,
            timezone: row.timezone,
            enabled: row.enabled,
            next_fire_at: row.next_fire_at.map(Into::into),
        },
    ))
}

async fn project_key(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
) -> Result<String, DbError> {
    sqlx::query_scalar!(
        "SELECT key FROM projects WHERE id = $1",
        project_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("project `{project_id}`")))
}

fn name_taken(error: sqlx::Error) -> DbError {
    match error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DbError::Conflict("a routine with this name exists in the project".into())
        }
        other => DbError::Sqlx(other),
    }
}

/// Writes `routine.<action>` with `{id, project, before, after}` details.
async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    action: &str,
    id: RoutineId,
    project_key: &str,
    before: Option<&RoutineInput>,
    after: Option<&RoutineInput>,
) -> Result<(), DbError> {
    let details = serde_json::json!({
        "id": id,
        "project": project_key,
        "before": before,
        "after": after,
    });
    audit_details(tx, actor, action, id, details).await
}

/// Writes `routine.<action>` with the given details.
async fn audit_details(
    tx: &mut Transaction<'_, Postgres>,
    actor: Actor<'_>,
    action: &str,
    id: RoutineId,
    details: serde_json::Value,
) -> Result<(), DbError> {
    let entry = NewAuditEntry::new(
        actor.principal.clone(),
        actor.roles.to_vec(),
        format!("routine.{action}"),
        "routine",
        id.to_string(),
    )
    .with_details(&details)?;
    write_audit_entry(&mut **tx, &entry).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
