//! Applies parsed forge webhook events (`iter3-webhooks` design D3, D4, D8): matches the
//! projects by repository, routes the event to their tasks, applies the bot and wake filters,
//! then queues a message for the event or completes the task of a merged PR.
//!
//! A delivery is planned first (reads and forge lookups), then all its writes commit in one
//! transaction (`webhook-receiver` design D1).

use std::sync::Arc;

use df_core::webhooks::{ParsedEvent, WebhookEvent, WebhookWake, repository_matches};
use df_core::{AuthorRole, ForgeClient, TaskId};
use df_db::complete_on_merge_tx;
use df_db::webhook_deliveries::{self, DeliveryOutcome};
use df_db::webhooks::{WebhookProject, queue_event_tx, target_tasks, webhook_projects};
use sqlx::{Acquire as _, PgPool, Postgres, Transaction};

use crate::error::OrchestratorError;

/// An event the webhook receiver delivered, recorded with the writes so it is applied once.
#[derive(Debug, Clone, Copy)]
pub struct ReceiverDelivery<'a> {
    pub receiver_id: &'a str,
    pub event_id: &'a str,
}

/// What became of a receiver delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Committed {
    Applied,
    /// The event was recorded before, with this outcome; nothing was written.
    Duplicate(DeliveryOutcome),
}

/// One write of a delivery.
struct Write<'a> {
    task: TaskId,
    event: &'a WebhookEvent,
}

/// Applies the events of a webhook delivery.
pub struct WebhookApplier {
    pool: PgPool,
    forge: Arc<dyn ForgeClient>,
}

impl WebhookApplier {
    pub fn new(pool: PgPool, forge: Arc<dyn ForgeClient>) -> Self {
        Self { pool, forge }
    }

    /// Applies `events` to every project on the event's repository, all or nothing. An event
    /// that names no task or does not pass the filters is dropped with a debug event. Fails when
    /// the database or a needed forge lookup fails.
    pub async fn apply(&self, events: &[ParsedEvent]) -> Result<(), OrchestratorError> {
        let writes = self.plan(events).await?;
        if writes.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        write_all(&mut tx, &writes).await?;
        tx.commit().await?;
        Ok(())
    }

    /// [`Self::apply`] for a receiver delivery: records it in the same transaction, also when
    /// there is nothing else to write. A recorded delivery writes nothing.
    pub async fn apply_delivery(
        &self,
        events: &[ParsedEvent],
        delivery: &ReceiverDelivery<'_>,
    ) -> Result<Committed, OrchestratorError> {
        let ReceiverDelivery {
            receiver_id,
            event_id,
        } = *delivery;
        let writes = self.plan(events).await?;
        let mut tx = self.pool.begin().await?;
        let applied = DeliveryOutcome::Applied;
        if !webhook_deliveries::record(&mut *tx, receiver_id, event_id, applied).await? {
            let recorded = webhook_deliveries::recorded(&mut *tx, receiver_id, event_id).await?;
            return Ok(Committed::Duplicate(recorded.unwrap_or(applied)));
        }
        write_all(&mut tx, &writes).await?;
        tx.commit().await?;
        Ok(Committed::Applied)
    }

    /// The writes of a delivery: reads, filters and forge lookups, no transaction.
    async fn plan<'a>(
        &self,
        events: &'a [ParsedEvent],
    ) -> Result<Vec<Write<'a>>, OrchestratorError> {
        let mut writes = Vec::new();
        if events.is_empty() {
            return Ok(writes);
        }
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
                for task in self.tasks_to_wake(project, &parsed.event).await? {
                    writes.push(Write {
                        task,
                        event: &parsed.event,
                    });
                }
            }
        }
        // Every delivery locks its tasks in the same order.
        writes.sort_by_key(|write| write.task);
        Ok(writes)
    }

    async fn tasks_to_wake(
        &self,
        project: &WebhookProject,
        event: &WebhookEvent,
    ) -> Result<Vec<TaskId>, OrchestratorError> {
        let Some(target) = event.target() else {
            tracing::debug!(project_id = %project.id, ?event, "webhook event names no factory task");
            return Ok(Vec::new());
        };
        let tasks = target_tasks(&self.pool, project.id, &target).await?;
        if tasks.is_empty() {
            tracing::debug!(project_id = %project.id, ?event, "webhook event matches no task");
            return Ok(Vec::new());
        }
        if !self.wakes(project, event).await? {
            return Ok(Vec::new());
        }
        Ok(tasks)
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

async fn write_all(
    tx: &mut Transaction<'_, Postgres>,
    writes: &[Write<'_>],
) -> Result<(), OrchestratorError> {
    for write in writes {
        // A savepoint, so a dropped write leaves nothing behind.
        let mut savepoint = tx.begin().await?;
        let written = if let WebhookEvent::PullRequestClosed {
            merged: true,
            actor,
            ..
        } = write.event
        {
            complete_on_merge_tx(&mut savepoint, write.task, actor)
                .await
                .map(|completed| {
                    if !completed {
                        tracing::debug!(task_id = %write.task, "merge already applied");
                    }
                })
        } else {
            queue_event_tx(&mut savepoint, write.task, write.event)
                .await
                .map(drop)
        };
        match written {
            Ok(()) => savepoint.commit().await?,
            // A deleted task takes no messages and no changes; the event is dropped, not
            // retried (`task-retention` D9).
            Err(df_db::DbError::TaskDeleted(key)) => {
                tracing::debug!(task = %key, "webhook event of a deleted task dropped");
                savepoint.rollback().await?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
