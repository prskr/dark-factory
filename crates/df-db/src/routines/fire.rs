//! Firing a routine: the scheduler's `fire_due` and the board member's `run_now` share
//! `fire_locked`, which runs in the transaction that holds the routine's row lock.

use df_core::schedule::Schedule;
use df_core::{
    PersonaId, Principal, ProjectId, ProjectKey, RoutineId, TITLE_MAX_CHARS, TaskId, TaskKey,
    TaskStatus, sanitize_single_line,
};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Outcome, audit_details};
use crate::PgPool;
use crate::catalog::Actor;
use crate::pool::DbError;
use crate::task_views::status_list;
use crate::tasks::{NewTask, create_task_tx};

/// What one firing of one routine did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FireResult {
    /// A task was created, or the open task `task` of the routine made the firing skip.
    Fired { outcome: Outcome, task: TaskKey },
    /// The stored schedule no longer parses or has no next time: the routine was disabled.
    Disabled,
}

/// A firing of routine `routine_id`, for the scheduler's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firing {
    pub routine_id: RoutineId,
    pub project: ProjectKey,
    pub result: FireResult,
}

impl Firing {
    /// Logs the outcome at info level; a routine disabled for its schedule is a warning.
    pub fn log(&self) {
        let (routine_id, project) = (self.routine_id.to_string(), self.project.as_str());
        match &self.result {
            FireResult::Fired { outcome, task } => tracing::info!(
                routine_id,
                project,
                outcome = outcome.as_str(),
                task = %task,
                "routine fired"
            ),
            FireResult::Disabled => tracing::warn!(
                routine_id,
                project,
                "routine disabled: its stored schedule or timezone is invalid"
            ),
        }
    }
}

/// A routine row as a firing reads it.
struct Locked {
    id: Uuid,
    project_id: Uuid,
    project_key: String,
    name: String,
    persona_id: Uuid,
    prompt: String,
    schedule: String,
    timezone: String,
    last_task_id: Option<Uuid>,
}

impl Locked {
    fn project(&self) -> Result<ProjectKey, DbError> {
        ProjectKey::new(self.project_key.clone()).map_err(|e| DbError::InvalidData(e.to_string()))
    }

    fn schedule(&self) -> Option<Schedule> {
        Schedule::parse(&self.schedule, &self.timezone).ok()
    }
}

/// Fires up to `batch` routines that are due at `now`, one transaction each. A replica skips
/// the rows another one holds, so a due routine fires once. After a firing the next time is the
/// first one after `now`, so downtime across several times fires once. Each firing is logged
/// after its own commit, so a later failure keeps the events of the firings before it.
pub async fn fire_due(pool: &PgPool, now: Timestamp, batch: u32) -> Result<Vec<Firing>, DbError> {
    let mut firings = Vec::new();
    for _ in 0..batch {
        let mut tx = pool.begin().await?;
        let due = sqlx::query_as!(
            Locked,
            "SELECT r.id, r.project_id, p.key AS project_key, r.name, r.persona_id, r.prompt,
                    r.schedule, r.timezone, r.last_task_id
             FROM routines r JOIN projects p ON p.id = r.project_id
             WHERE r.enabled AND r.next_fire_at <= $1
             ORDER BY r.next_fire_at
             LIMIT 1
             FOR UPDATE OF r SKIP LOCKED",
            now.to_sqlx(),
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(due) = due else { break };
        let routine_id = RoutineId::from_uuid(due.id);
        let project = due.project()?;
        let schedule = due.schedule();
        let next = schedule.as_ref().and_then(|s| s.next_after(now));
        let (Some(schedule), Some(next)) = (schedule, next) else {
            sqlx::query!(
                "UPDATE routines SET enabled = FALSE, next_fire_at = NULL, updated_at = now()
                 WHERE id = $1",
                due.id,
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            let firing = Firing {
                routine_id,
                project,
                result: FireResult::Disabled,
            };
            firing.log();
            firings.push(firing);
            continue;
        };
        let (outcome, task_id, task) = fire_locked(&mut tx, &due, &schedule, now).await?;
        sqlx::query!(
            "UPDATE routines
             SET next_fire_at = $2, last_fired_at = $3, last_outcome = $4, last_task_id = $5
             WHERE id = $1",
            due.id,
            next.to_sqlx(),
            now.to_sqlx(),
            outcome.as_str(),
            task_id.as_uuid(),
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let firing = Firing {
            routine_id,
            project,
            result: FireResult::Fired { outcome, task },
        };
        firing.log();
        firings.push(firing);
    }
    Ok(firings)
}

/// Fires routine `id` now, also when it is disabled, audits `routine.run_now` with the outcome
/// and logs the firing after the commit. The next scheduled firing does not change. It waits for a concurrent firing of the
/// routine and then sees its outcome.
pub async fn run_now(
    pool: &PgPool,
    id: RoutineId,
    actor: Actor<'_>,
    now: Timestamp,
) -> Result<Firing, DbError> {
    let mut tx = pool.begin().await?;
    let locked = sqlx::query_as!(
        Locked,
        "SELECT r.id, r.project_id, p.key AS project_key, r.name, r.persona_id, r.prompt,
                r.schedule, r.timezone, r.last_task_id
         FROM routines r JOIN projects p ON p.id = r.project_id
         WHERE r.id = $1
         FOR UPDATE OF r",
        id.as_uuid(),
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::NotFound(format!("routine `{id}`")))?;
    let schedule = locked.schedule().ok_or_else(|| {
        DbError::InvalidData(format!(
            "routine `{id}` has an invalid schedule or timezone"
        ))
    })?;
    let (outcome, task_id, task) = fire_locked(&mut tx, &locked, &schedule, now).await?;
    sqlx::query!(
        "UPDATE routines SET last_fired_at = $2, last_outcome = $3, last_task_id = $4
         WHERE id = $1",
        locked.id,
        now.to_sqlx(),
        outcome.as_str(),
        task_id.as_uuid(),
    )
    .execute(&mut *tx)
    .await?;
    let project = locked.project()?;
    let details = serde_json::json!({
        "id": id,
        "project": project.as_str(),
        "outcome": outcome,
        "task": task.to_string(),
    });
    audit_details(&mut tx, actor, "run_now", id, details).await?;
    tx.commit().await?;
    let firing = Firing {
        routine_id: id,
        project,
        result: FireResult::Fired { outcome, task },
    };
    firing.log();
    Ok(firing)
}

/// Creates the task of a firing, or skips while the routine's last task is open. Returns the
/// outcome and the task it created or the open task that made it skip.
async fn fire_locked(
    tx: &mut Transaction<'_, Postgres>,
    routine: &Locked,
    schedule: &Schedule,
    now: Timestamp,
) -> Result<(Outcome, TaskId, TaskKey), DbError> {
    if let Some(last) = routine.last_task_id
        && let Some(open) = open_task(tx, TaskId::from_uuid(last)).await?
    {
        return Ok((Outcome::Skipped, open.0, open.1));
    }
    let date = schedule.in_zone(now).strftime("%Y-%m-%d").to_string();
    let (task, _) = create_task_tx(
        tx,
        NewTask {
            project_id: ProjectId::from_uuid(routine.project_id),
            persona_id: PersonaId::from_uuid(routine.persona_id),
            title: Some(title(&routine.name, &date)),
            description: routine.prompt.clone(),
            issue_number: None,
            created_by: Principal::routine(RoutineId::from_uuid(routine.id), &routine.name),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await?;
    Ok((Outcome::Created, task.id, task.key))
}

/// `<name> <date>`, with the name cut so that the date stays within [`TITLE_MAX_CHARS`].
fn title(name: &str, date: &str) -> String {
    let room = TITLE_MAX_CHARS - date.chars().count() - 1;
    let name = sanitize_single_line(name, room).unwrap_or_default();
    format!("{name} {date}")
}

/// The id and key of `task` while it is open: in any status but those of a finished subtask
/// (`in_review`, `completed`, `failed`, `cancelled`). `None` for a finished or deleted task.
async fn open_task(
    tx: &mut Transaction<'_, Postgres>,
    task: TaskId,
) -> Result<Option<(TaskId, TaskKey)>, DbError> {
    let row = sqlx::query!(
        "SELECT key FROM tasks WHERE id = $1 AND status <> ALL($2)",
        task.as_uuid(),
        &status_list(TaskStatus::SUBTASK_FINISHED),
    )
    .fetch_optional(&mut **tx)
    .await?;
    row.map(|row| Ok((task, row.key.parse()?))).transpose()
}
