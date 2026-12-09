//! The outbox handlers of the minion's background jobs (factory-minion design D8): the title of
//! a new task or chat, and the description of a persona without one. A job is at least once: a
//! second run finds the work done and changes nothing.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use df_core::{TaskId, TitleSource};
use df_db::PgPool;
use df_db::minion::{PERSONA_DESCRIPTION_KIND, TASK_TITLE_KIND};
use df_db::outbox::{JobError, OutboxHandler, RetryPolicy};
use serde_json::Value;
use uuid::Uuid;

use crate::call::{About, ModelCallError};
use crate::service::{Minion, MinionError};

/// Both handlers, for a dispatcher of their own.
pub fn handlers(minion: Arc<Minion>, pool: PgPool) -> Vec<Arc<dyn OutboxHandler>> {
    vec![
        Arc::new(TaskTitleJob {
            minion: minion.clone(),
            pool: pool.clone(),
        }),
        Arc::new(PersonaDescriptionJob { minion, pool }),
    ]
}

/// A title is of little use late, a description is not.
const TITLE_GIVE_UP: Duration = Duration::from_hours(1);
const DESCRIPTION_GIVE_UP: Duration = Duration::from_hours(24);

fn policy(give_up_after: Duration) -> RetryPolicy {
    RetryPolicy {
        base: Duration::from_secs(30),
        cap: Duration::from_mins(10),
        give_up_after,
        // The longest deadline of the minion's background calls (90 s) plus a margin.
        lease: Duration::from_secs(120),
    }
}

/// What a failed minion call means for the job: tries again, or never will succeed. The minion
/// turned off since the job was enqueued ends it without work.
fn job_result(result: Result<(), MinionError>) -> Result<(), JobError> {
    match result {
        Ok(()) | Err(MinionError::Off) => Ok(()),
        Err(MinionError::Call(ModelCallError::Retryable(reason))) => Err(JobError::Retry(reason)),
        Err(MinionError::Call(
            ModelCallError::Permanent(reason) | ModelCallError::EffortRejected(reason),
        )) => Err(JobError::GiveUp(reason)),
        Err(error @ MinionError::Rejected(_)) => Err(JobError::GiveUp(error.to_string())),
        Err(error @ MinionError::Db(_)) => Err(JobError::Retry(error.to_string())),
    }
}

fn id_of(payload: &Value, field: &str) -> Result<Uuid, JobError> {
    payload
        .get(field)
        .and_then(Value::as_str)
        .and_then(|id| Uuid::parse_str(id).ok())
        .ok_or_else(|| JobError::GiveUp(format!("the payload has no `{field}`")))
}

fn db(error: df_db::DbError) -> JobError {
    JobError::Retry(error.to_string())
}

/// `minion.task_title`: makes the title of the task from its description when it runs.
struct TaskTitleJob {
    minion: Arc<Minion>,
    pool: PgPool,
}

#[async_trait]
impl OutboxHandler for TaskTitleJob {
    fn kind(&self) -> &'static str {
        TASK_TITLE_KIND
    }

    fn retry_policy(&self) -> RetryPolicy {
        policy(TITLE_GIVE_UP)
    }

    async fn handle(&self, payload: &Value) -> Result<(), JobError> {
        let task_id = TaskId::from_uuid(id_of(payload, "task_id")?);
        let Some(task) = df_db::get_task(&self.pool, task_id).await.map_err(db)? else {
            return Ok(());
        };
        // A title of the agent is replaced (the precedence of `set_task_title` says so); one of
        // the minion or of a board member is not.
        let settled = matches!(
            task.title_source,
            TitleSource::Generated | TitleSource::User
        );
        if settled || task.description.trim().is_empty() {
            return Ok(());
        }
        let about = About {
            project_id: Some(task.project_id.as_uuid()),
            task_id: Some(task_id.as_uuid()),
            persona_id: None,
        };
        let title = match self.minion.task_title(about, &task.description).await {
            Ok(title) => title,
            Err(error) => return job_result(Err(error)),
        };
        // The write is conditional: a rename since the read stays.
        df_db::set_task_title(&self.pool, task_id, &title, TitleSource::Generated)
            .await
            .map_err(db)?;
        Ok(())
    }
}

/// `minion.persona_description`: fills the description of a persona that has none.
struct PersonaDescriptionJob {
    minion: Arc<Minion>,
    pool: PgPool,
}

#[async_trait]
impl OutboxHandler for PersonaDescriptionJob {
    fn kind(&self) -> &'static str {
        PERSONA_DESCRIPTION_KIND
    }

    fn retry_policy(&self) -> RetryPolicy {
        policy(DESCRIPTION_GIVE_UP)
    }

    async fn handle(&self, payload: &Value) -> Result<(), JobError> {
        let persona_id = id_of(payload, "persona_id")?;
        let Some(persona) = df_db::catalog::get_persona(&self.pool, persona_id)
            .await
            .map_err(db)?
        else {
            return Ok(());
        };
        if !persona.description.is_empty() || persona.system_prompt.trim().is_empty() {
            return Ok(());
        }
        let about = About {
            persona_id: Some(persona_id),
            ..About::default()
        };
        let description = match self
            .minion
            .persona_description(about, &persona.system_prompt)
            .await
        {
            Ok(description) => description,
            Err(error) => return job_result(Err(error)),
        };
        // Written only while the description is empty and the prompt is the one that was read;
        // otherwise a human or the job of a newer prompt wins.
        df_db::catalog::fill_empty_persona_description(
            &self.pool,
            persona_id,
            &persona.system_prompt,
            &description,
        )
        .await
        .map_err(db)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
