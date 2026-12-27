//! Applies parsed forge webhook events (`iter3-webhooks` design D3, D4, D8): matches the
//! projects by repository, routes the event to their tasks, applies the bot and wake filters,
//! then queues a message for the event or completes the task of a merged PR.

use std::sync::Arc;
use std::time::Duration;

use df_core::forge::{FORGE_DELIVERY_WAIT, PullRequestStates, pull_request_states};
use df_core::webhooks::{ParsedEvent, WebhookEvent, WebhookWake, repository_matches};
use df_core::{AuthorRole, ForgeClient, TaskId};
use df_db::complete_on_merge_tx;
use df_db::tasks::{merge_closing_pending, pr_numbers_to_ask};
use df_db::webhooks::{WebhookProject, queue_event_tx, target_tasks, webhook_projects};
use sqlx::PgPool;

use crate::error::OrchestratorError;

/// Applies the events of a webhook delivery.
pub struct WebhookApplier {
    pool: PgPool,
    forge: Arc<dyn ForgeClient>,
    /// How long the delivery may wait for the forge's answers (design D7): one budget covers all
    /// the closings of the delivery. Tests use a short wait; production keeps
    /// [`FORGE_DELIVERY_WAIT`].
    forge_wait: Duration,
}

impl WebhookApplier {
    pub fn new(pool: PgPool, forge: Arc<dyn ForgeClient>) -> Self {
        Self {
            pool,
            forge,
            forge_wait: FORGE_DELIVERY_WAIT,
        }
    }

    #[cfg(test)]
    fn with_forge_wait(mut self, forge_wait: Duration) -> Self {
        self.forge_wait = forge_wait;
        self
    }

    /// Applies `events` to every project on the event's repository. An event that names no
    /// task or does not pass the filters is dropped with a debug event. Fails when the database
    /// or a needed forge lookup fails.
    pub async fn apply(&self, events: &[ParsedEvent]) -> Result<(), OrchestratorError> {
        if events.is_empty() {
            return Ok(());
        }
        // One deadline for the whole delivery (design D7): every closing asks the forge before
        // any task is locked, and once the deadline has passed the remaining closings get no
        // answer, so their subtasks with a pull request stay open.
        let deadline = tokio::time::Instant::now() + self.forge_wait;
        let projects = webhook_projects(&self.pool).await?;
        for parsed in events {
            let matching: Vec<_> = projects
                .iter()
                .filter(|project| repository_matches(&project.repo_url, &parsed.repo_url))
                .collect();
            if matching.is_empty() {
                tracing::debug!(repo_url = %parsed.repo_url, "webhook repository matches no project");
            }
            for project in matching {
                self.apply_to_project(project, &parsed.event, deadline)
                    .await?;
            }
        }
        Ok(())
    }

    async fn apply_to_project(
        &self,
        project: &WebhookProject,
        event: &WebhookEvent,
        deadline: tokio::time::Instant,
    ) -> Result<(), OrchestratorError> {
        let Some(target) = event.target() else {
            tracing::debug!(project_id = %project.id, ?event, "webhook event names no factory task");
            return Ok(());
        };
        let tasks = target_tasks(&self.pool, project.id, &target).await?;
        if tasks.is_empty() {
            tracing::debug!(project_id = %project.id, ?event, "webhook event matches no task");
            return Ok(());
        }
        if !self.wakes(project, event).await? {
            return Ok(());
        }
        for task_id in tasks {
            self.apply_to_task(project, task_id, event, deadline)
                .await?;
        }
        Ok(())
    }

    async fn apply_to_task(
        &self,
        project: &WebhookProject,
        task_id: TaskId,
        event: &WebhookEvent,
        deadline: tokio::time::Instant,
    ) -> Result<(), OrchestratorError> {
        // A merge completes the task and closes its subtree: ask the forge for the pull request
        // states of the subtasks before the transaction opens (design D7, steps 1 and 2) — but
        // only when a closing could still happen: a redelivery (the merge is recorded already)
        // and a task that is already `completed` or `cancelled` close nothing (design D4), and
        // the result under the lock still decides.
        let states: PullRequestStates =
            if matches!(event, WebhookEvent::PullRequestClosed { merged: true, .. })
                && merge_closing_pending(&self.pool, task_id).await?
            {
                let numbers = pr_numbers_to_ask(&self.pool, task_id).await?;
                pull_request_states(self.forge.as_ref(), &project.id, &numbers, deadline).await
            } else {
                PullRequestStates::new()
            };
        // A reopened descendant rolls back and retries, bounded by df_db::tasks::subtree_retry_or_fail.
        let mut attempt = 1;
        loop {
            let mut tx = self.pool.begin().await?;
            match apply_event_tx(&mut tx, task_id, event, &states).await {
                Ok(()) => {
                    tx.commit().await?;
                    return Ok(());
                }
                Err(OrchestratorError::Db(df_db::DbError::SubtreeChanged)) => {
                    tx.rollback().await?;
                    df_db::tasks::subtree_retry_or_fail(attempt)?;
                    attempt += 1;
                }
                // A deleted task takes no messages and no changes; the event is dropped, not
                // retried (`task-retention` D9).
                Err(OrchestratorError::Db(df_db::DbError::TaskDeleted(key))) => {
                    tracing::debug!(task = %key, "webhook event of a deleted task dropped");
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// The bot and wake filters (spec "Bot authored events dropped", "Wake policy per
    /// project"). Only reviews and comments are filtered; they ask the forge for the bot login
    /// and, under the `members` policy, for the author's role.
    async fn wakes(
        &self,
        project: &WebhookProject,
        event: &WebhookEvent,
    ) -> Result<bool, OrchestratorError> {
        let Some(author) = event.feedback_author() else {
            return Ok(true);
        };
        let bot = self.forge.whoami(&project.id).await?;
        if author.eq_ignore_ascii_case(&bot) {
            tracing::debug!(project_id = %project.id, reason = "bot", "webhook event dropped");
            return Ok(false);
        }
        if !event.addresses(&bot) {
            tracing::debug!(project_id = %project.id, reason = "no mention", "webhook event dropped");
            return Ok(false);
        }
        let wakes = match project.wake {
            WebhookWake::None => false,
            WebhookWake::Anyone => true,
            WebhookWake::Members => {
                self.forge.author_role(&project.id, author).await? == AuthorRole::Member
            }
        };
        if !wakes {
            tracing::debug!(project_id = %project.id, wake = %project.wake, "webhook author below the wake policy");
        }
        Ok(wakes)
    }
}

/// Applies one webhook event to `task_id` in the caller's transaction: a merge records the merge
/// and closes the subtree, any other event is queued as a message.
async fn apply_event_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
    event: &WebhookEvent,
    states: &PullRequestStates,
) -> Result<(), OrchestratorError> {
    if let WebhookEvent::PullRequestClosed {
        merged: true,
        actor,
        ..
    } = event
    {
        if !complete_on_merge_tx(tx, task_id, actor, states).await? {
            tracing::debug!(task_id = %task_id, "merge already applied");
        }
    } else {
        queue_event_tx(tx, task_id, event).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
