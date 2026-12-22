//! The outbox handler of `minion.continuation_summary`: it folds the items of the ended runs that
//! the stored summary does not cover into entries, has the factory minion update the stored
//! summary with the oldest whole turns that fit, and moves the cursor (design D6). It lives here
//! because the fold does: `df-minion` must not depend on this crate.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use df_core::{ContinuationSummary, TaskId};
use df_db::DbError;
use df_db::minion::{
    CONTINUATION_SUMMARY_GIVE_UP_AFTER, CONTINUATION_SUMMARY_KIND,
    enqueue_continuation_summary_unless_waiting,
};
use df_db::outbox::{JobError, OutboxHandler, RetryPolicy, payload_uuid};
use df_db::task_summaries;
use df_db::transcript::{ContinuationRange, ContinuationRow, continuation_range, summary_limit};
use df_minion::outbox::job_result;
use df_minion::{About, Minion, entry_budget};
use serde_json::Value;
use sqlx::PgPool;

use super::window::turn_groups;
use super::{slots, summary_item, truncate_utf8};

/// The handler of `minion.continuation_summary`, for a dispatcher of its own.
pub fn handler(minion: Arc<Minion>, pool: PgPool) -> Arc<dyn OutboxHandler> {
    Arc::new(ContinuationSummaryJob { minion, pool })
}

struct ContinuationSummaryJob {
    minion: Arc<Minion>,
    pool: PgPool,
}

/// One rendered entry with the item it comes from.
struct Folded {
    /// The id of the transcript item.
    id: i64,
    /// The turn: entries of one turn have the same number and are contiguous.
    turn: usize,
    text: String,
}

/// What one job sends and stores.
struct Packed {
    entries: Vec<String>,
    /// The cursor: the highest item id the summary covers after this job.
    covers_through: i64,
    /// Items remain after the cursor.
    more: bool,
}

/// The entries of `rows` (oldest first) without the budget of the `Assign` fold. An item without
/// a turn id belongs to the turn before it, as in the recent window.
fn fold(rows: Vec<ContinuationRow>) -> Vec<Folded> {
    let turns: Vec<_> = rows
        .iter()
        .map(|row| (row.run_id, row.turn_id.as_str()))
        .collect();
    let groups = turn_groups(&turns);
    rows.into_iter()
        .zip(groups)
        .filter_map(|(row, turn)| {
            let id = row.id;
            let slot = slots(&[summary_item(row, false)?]).pop()?;
            Some(Folded {
                id,
                turn,
                text: slot.entry.render(),
            })
        })
        .collect()
}

/// The oldest whole turns that fit `budget` bytes (a line break after each entry). When the first
/// turn alone does not fit, the first entries of it; when its first entry alone does not fit, that
/// entry shortened. The cursor is the id below the first entry left out, `limit` when none is.
fn pack(entries: Vec<Folded>, budget: usize, limit: i64) -> Option<Packed> {
    let cost = |entry: &Folded| entry.text.len() + 1;
    let mut count = 0;
    let mut used = 0;
    let mut rest = entries.as_slice();
    while let Some(first) = rest.first() {
        let (turn, tail) = rest.split_at(rest.iter().take_while(|e| e.turn == first.turn).count());
        let size: usize = turn.iter().map(cost).sum();
        if used + size > budget {
            break;
        }
        used += size;
        count += turn.len();
        rest = tail;
    }
    if let (0, Some(first)) = (count, entries.first()) {
        // The first turn alone is over the input: cut inside it.
        for entry in entries.iter().take_while(|entry| entry.turn == first.turn) {
            if used + cost(entry) > budget {
                break;
            }
            used += cost(entry);
            count += 1;
        }
    }
    let shortened = count == 0;
    if shortened && budget < 2 {
        // Not even one byte of the first entry fits: sending it empty would skip it for good.
        return None;
    }
    count = count.max(1);
    let covers_through = entries.get(count).map_or(limit, |entry| entry.id - 1);
    let more = count < entries.len();
    let mut sent: Vec<String> = entries.into_iter().take(count).map(|e| e.text).collect();
    if shortened && let Some(first) = sent.first_mut() {
        *first = truncate_utf8(std::mem::take(first), budget.saturating_sub(1));
    }
    Some(Packed {
        entries: sent,
        covers_through,
        more,
    })
}

impl ContinuationSummaryJob {
    async fn run(&self, task_id: TaskId) -> Result<(), JobError> {
        let Some(task) = df_db::get_task(&self.pool, task_id).await? else {
            return Ok(());
        };
        let Some(project) =
            df_db::catalog::get_project(&self.pool, task.project_id.as_uuid()).await?
        else {
            return Ok(());
        };
        let minion_on = self.minion.is_on().await?;
        if project.continuation_summary.effective(minion_on) != ContinuationSummary::Minion {
            return Ok(());
        }
        let stored = task_summaries::get(&self.pool, task_id).await?;
        let after = stored.as_ref().map_or(0, |summary| summary.covers_through);
        let Some(limit) = summary_limit(&self.pool, task_id)
            .await?
            .filter(|limit| *limit > after)
        else {
            return Ok(());
        };
        let range = ContinuationRange::ids_between(after, limit);
        let rows = continuation_range(&self.pool, task_id, range).await?;
        let previous = stored.as_ref().map(|summary| summary.text.as_str());
        let budget = entry_budget(&task.title, &task.description, previous);
        let entries = fold(rows);
        if entries.is_empty() {
            return Ok(());
        }
        let Some(packed) = pack(entries, budget, limit) else {
            tracing::warn!(task_id = %task_id, "no room for an entry in the summary job input");
            return Ok(());
        };
        let about = About {
            project_id: Some(task.project_id.as_uuid()),
            task_id: Some(task_id.as_uuid()),
            persona_id: None,
        };
        let text = match self
            .minion
            .continuation_summary(
                about,
                &task.title,
                &task.description,
                previous,
                &packed.entries,
            )
            .await
        {
            Ok(text) => text,
            Err(error) => return job_result(Err(error)),
        };
        // The follow-up is enqueued in the transaction of the write, under the waiting-job rule.
        let mut tx = self.pool.begin().await.map_err(DbError::from)?;
        let changed =
            match task_summaries::upsert(&mut tx, task_id, packed.covers_through, &text).await {
                Ok(changed) => changed,
                // A deleted task takes no new content; the job is done, not retried (D9).
                Err(DbError::TaskDeleted(_)) => return Ok(()),
                Err(error) => return Err(error.into()),
            };
        if changed && packed.more {
            enqueue_continuation_summary_unless_waiting(&mut tx, task_id).await?;
        }
        tx.commit().await.map_err(DbError::from)?;
        Ok(())
    }
}

#[async_trait]
impl OutboxHandler for ContinuationSummaryJob {
    fn kind(&self) -> &'static str {
        CONTINUATION_SUMMARY_KIND
    }

    fn retry_policy(&self) -> RetryPolicy {
        RetryPolicy {
            base: Duration::from_secs(30),
            cap: Duration::from_mins(10),
            give_up_after: CONTINUATION_SUMMARY_GIVE_UP_AFTER,
            // The deadline of the summary call (300 s) plus a margin: a handler of this kind
            // never holds the lease of a title job (design D6).
            lease: Duration::from_secs(330),
        }
    }

    async fn handle(&self, payload: &Value) -> Result<(), JobError> {
        self.run(TaskId::from_uuid(payload_uuid(payload, "task_id")?))
            .await
    }
}

#[cfg(test)]
mod tests;
