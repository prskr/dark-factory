//! The `Minion` service (factory-minion design D7): one call per job: frame the input, send it,
//! sanitize the answer. A failed call changes nothing; it is logged without the text and counted.

use std::sync::Arc;
use std::time::{Duration, Instant};

use df_db::PgPool;

use crate::call::{About, Caller, CompleteCall, ModelCall, ModelCallError};
use crate::jobs::JobKind;
use crate::metrics::{JobOutcome, Metrics};
use crate::{prompt, sanitize, summary};

/// The least time of the deadline that must be left for the retry of a too long text.
const MIN_RETRY_TIME: Duration = Duration::from_secs(10);

/// Why a job produced no text.
#[derive(Debug, thiserror::Error)]
pub enum MinionError {
    /// No model is selected: nothing was called.
    #[error("the factory minion is off")]
    Off,
    /// The call failed; the error says whether to try again.
    #[error("{0}")]
    Call(#[from] ModelCallError),
    /// The model answered with nothing usable.
    #[error("the model's answer is not usable: {0}")]
    Rejected(&'static str),
    /// The setting could not be read.
    #[error(transparent)]
    Db(#[from] df_db::DbError),
}

/// The factory minion.
pub struct Minion {
    call: Arc<dyn ModelCall>,
    pool: PgPool,
    metrics: Metrics,
}

impl Minion {
    pub fn new(call: Arc<dyn ModelCall>, pool: PgPool, metrics: Metrics) -> Self {
        Self {
            call,
            pool,
            metrics,
        }
    }

    /// Whether a model is selected.
    pub async fn is_on(&self) -> Result<bool, df_db::DbError> {
        Ok(df_db::minion::get_minion(&self.pool).await?.is_some())
    }

    /// A title for a task with `description`.
    pub async fn task_title(&self, about: About, description: &str) -> Result<String, MinionError> {
        self.run(JobKind::TaskTitle, about, description, sanitize::title)
            .await
    }

    /// A description for a persona with `system_prompt`.
    pub async fn persona_description(
        &self,
        about: About,
        system_prompt: &str,
    ) -> Result<String, MinionError> {
        self.run(
            JobKind::PersonaDescription,
            about,
            system_prompt,
            sanitize::description,
        )
        .await
    }

    /// A description for a skill with `body`, on request from the skill page only: no job is
    /// queued for it.
    pub async fn skill_description(&self, about: About, body: &str) -> Result<String, MinionError> {
        self.run(
            JobKind::SkillDescription,
            about,
            body,
            sanitize::skill_description,
        )
        .await
    }

    /// A summary of the transcript `entries` of a task, or with a `previous` summary its update
    /// with the entries. The entries are folded by the caller; the oldest are dropped when they do
    /// not fit, the previous summary never.
    pub async fn continuation_summary(
        &self,
        about: About,
        title: &str,
        description: &str,
        previous: Option<&str>,
        entries: &[String],
    ) -> Result<String, MinionError> {
        let input = summary::input(title, description, previous, entries);
        let instructions = if previous.is_some() {
            JobKind::ContinuationSummary.update_instructions()
        } else {
            JobKind::ContinuationSummary.instructions()
        };
        self.run_with(
            JobKind::ContinuationSummary,
            instructions,
            about,
            &input,
            sanitize::summary,
        )
        .await
    }

    async fn run(
        &self,
        kind: JobKind,
        about: About,
        input: &str,
        sanitize: fn(&str) -> Option<String>,
    ) -> Result<String, MinionError> {
        self.run_with(kind, kind.instructions(), about, input, sanitize)
            .await
    }

    async fn run_with(
        &self,
        kind: JobKind,
        instructions: &str,
        about: About,
        input: &str,
        sanitize: fn(&str) -> Option<String>,
    ) -> Result<String, MinionError> {
        let result = self
            .call_and_sanitize(kind, instructions, about, input, sanitize)
            .await;
        let outcome = match &result {
            Ok(_) => JobOutcome::Ok,
            Err(MinionError::Off) => JobOutcome::Skipped,
            Err(MinionError::Rejected(_)) => JobOutcome::RejectedOutput,
            Err(MinionError::Call(_) | MinionError::Db(_)) => JobOutcome::Failed,
        };
        self.metrics.record_job(kind, outcome);
        if let Err(error) = &result
            && !matches!(error, MinionError::Off)
        {
            // Never the input or the output text: both are the user's data.
            tracing::warn!(
                job = kind.name(),
                task_id = ?about.task_id,
                persona_id = ?about.persona_id,
                reason = %error,
                "factory minion job failed"
            );
        }
        result
    }

    async fn call_and_sanitize(
        &self,
        kind: JobKind,
        instructions: &str,
        about: About,
        input: &str,
        sanitize: fn(&str) -> Option<String>,
    ) -> Result<String, MinionError> {
        if !self.is_on().await? {
            return Err(MinionError::Off);
        }
        let framed = prompt::frame(kind, instructions, input, prompt::random_nonce);
        let started = Instant::now();
        let call = CompleteCall {
            instructions: framed.instructions,
            input: framed.input,
            max_output_tokens: kind.max_output_tokens(),
            deadline: kind.deadline(),
            caller: Caller { job: kind, about },
        };
        let mut reply = self.call.complete(call.clone()).await?;
        if let Some(retry) = shorten_call(&call, &reply.text, kind, started.elapsed()) {
            // A failed or empty retry keeps the first answer: it is cut at a boundary below.
            match self.call.complete(retry).await {
                Ok(second) if sanitize::flat_chars(&second.text).is_some() => reply = second,
                Ok(_) => tracing::warn!(job = kind.name(), "retry answered empty"),
                // Never the texts: they are the user's data.
                Err(error) => {
                    tracing::warn!(job = kind.name(), reason = %error, "retry failed");
                }
            }
        }
        match sanitize(&reply.text) {
            Some(text) => Ok(text),
            None if reply.truncated => Err(MinionError::Rejected(
                "the model used up the output limit before it answered",
            )),
            None => Err(MinionError::Rejected("empty or malformed text")),
        }
    }
}

/// The retry call for an answer over the text limit of `kind`: the first call plus the previous
/// answer and its length. `None` when the answer fits, the kind has no limit, or less than
/// [`MIN_RETRY_TIME`] of the deadline is left. The retry's deadline is what is left, so both
/// calls together stay within the deadline of the job.
fn shorten_call(
    first: &CompleteCall,
    answer: &str,
    kind: JobKind,
    elapsed: Duration,
) -> Option<CompleteCall> {
    let limit = kind.text_limit()?;
    let chars = sanitize::flat_chars(answer).filter(|chars| *chars > limit)?;
    let remaining = kind
        .deadline()
        .checked_sub(elapsed)
        .filter(|left| *left >= MIN_RETRY_TIME)?;
    let previous = answer.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(CompleteCall {
        input: prompt::shorten_input(&first.input, &previous, chars, limit),
        deadline: remaining,
        ..first.clone()
    })
}

#[cfg(test)]
mod tests;
