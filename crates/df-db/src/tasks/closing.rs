//! Closing the subtasks of a task that became Done (design D3, D5): one walk over the locked
//! subtree applies the status and pull request rules of [`df_core::task_transition::closing`] to
//! every descendant, parents before children — below a subtask that becomes Done or cancelled as
//! well as below one that was final before, and stopping below one that stays open. All events
//! are applied at once (`apply_task_events`, design D6). The walk is [`plan_closing`], which
//! computes the plan without writing, so the confirmation of "Mark done" can list what the
//! closing would do before anything is written (design D8); [`apply_plan`] writes it.

use std::collections::HashSet;

use df_core::forge::PullRequestStates;
use df_core::seams::PullRequestState;
use df_core::task_transition::{CancelledBy, Closing, ClosingPr, DoneBy, TaskEvent, closing};
use df_core::{Principal, TaskId, TaskKey};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::tree::SubtreeTask;
use crate::outbox::has_unfinished_pr_open_job;
use crate::pool::DbError;
use crate::task_events::apply_task_events;

/// One subtask the confirmation of "Mark done" lists as cancelled (design D8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosingCancel {
    /// The key of the subtask.
    pub key: TaskKey,
    /// Why the subtask is cancelled; the dialog names it.
    pub reason: ClosingCancelReason,
}

/// Why a subtask is cancelled at a closing (design D8): the dialog names the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosingCancelReason {
    /// Unfinished work: no pull request (or its merge already recorded), not in review.
    Unfinished,
    /// Its pull request was closed without a merge.
    PrClosedWithoutMerge,
}

/// The result of the closing walk over the locked subtree (design D5, D8): what the closing
/// does and what the confirmation of "Mark done" lists, computed without writing anything.
pub(crate) struct ClosingPlan {
    /// The events to apply, the root's first (design D6).
    pub(crate) events: Vec<(TaskId, TaskEvent)>,
    /// The ids of the subtasks whose pull request the forge reports merged: record the merge.
    record_merges: Vec<Uuid>,
    /// The subtasks that would be cancelled, with the reason the dialog shows (design D8).
    pub(crate) cancelled: Vec<ClosingCancel>,
    /// The subtasks whose pull request the forge did not answer (design D8).
    pub(crate) unknown: Vec<TaskKey>,
}

/// The walk of the closing over the subtree `tree` that the caller already locked
/// (`lock_subtree`, design D7): `root` is the tree's first entry. Computes what the closing
/// decides (design D5) for every descendant without writing anything: the events to apply, the
/// merge times to record, and the lists the confirmation of "Mark done" shows (design D8).
pub(crate) async fn plan_closing(
    tx: &mut Transaction<'_, Postgres>,
    root: TaskId,
    tree: Vec<SubtreeTask>,
    event: TaskEvent,
    states: &PullRequestStates,
) -> Result<ClosingPlan, DbError> {
    let root_key = tree
        .first()
        .map_or_else(String::new, |task| task.root_key.clone());
    let mut plan = ClosingPlan {
        events: vec![(root, event)],
        record_merges: Vec::new(),
        cancelled: Vec::new(),
        unknown: Vec::new(),
    };
    // Tasks below which nothing changes: a subtask that stays open, and everything below it.
    let mut blocked: HashSet<Uuid> = HashSet::new();
    for task in tree.iter().filter(|task| task.depth > 0) {
        if task
            .parent_id
            .is_some_and(|parent| blocked.contains(&parent))
        {
            blocked.insert(task.id);
            continue;
        }
        let status = task.status;
        let pr = closing_pr(tx, task, states).await?;
        match closing(status, pr) {
            Closing::Unchanged => {}
            Closing::StaysOpen => {
                blocked.insert(task.id);
                // Only a pull request the forge did not answer is unknown to the dialog; an
                // open pull request or a pending opening job stays open silently.
                if matches!(pr, ClosingPr::Forge(None)) {
                    plan.unknown.push(task.task_key.parse()?);
                }
            }
            Closing::Done { merged } => {
                if merged {
                    plan.record_merges.push(task.id);
                }
                plan.events.push((
                    TaskId::from_uuid(task.id),
                    TaskEvent::MarkedDone(DoneBy::Parent {
                        via: root_key.clone(),
                    }),
                ));
            }
            Closing::Cancelled => {
                let reason = if matches!(pr, ClosingPr::Forge(Some(PullRequestState::Closed))) {
                    ClosingCancelReason::PrClosedWithoutMerge
                } else {
                    ClosingCancelReason::Unfinished
                };
                plan.cancelled.push(ClosingCancel {
                    key: task.task_key.parse()?,
                    reason,
                });
                plan.events.push((
                    TaskId::from_uuid(task.id),
                    TaskEvent::Cancelled {
                        by: CancelledBy::Ancestor {
                            via: root_key.clone(),
                        },
                    },
                ));
            }
        }
    }
    Ok(plan)
}

/// Applies a [`ClosingPlan`] of [`plan_closing`] in the caller's transaction: the merge times
/// first, then all events at once (`apply_task_events`, design D6).
pub(crate) async fn apply_plan(
    tx: &mut Transaction<'_, Postgres>,
    plan: &ClosingPlan,
    actor: &Principal,
) -> Result<(), DbError> {
    for id in &plan.record_merges {
        sqlx::query!("UPDATE tasks SET pr_merged_at = now() WHERE id = $1", id)
            .execute(&mut **tx)
            .await?;
    }
    apply_task_events(tx, &plan.events, actor).await?;
    Ok(())
}

/// The walk of [`plan_closing`] and [`apply_plan`] over the subtree `tree` that the caller
/// already locked (`lock_subtree`, design D7): `root` is the tree's first entry. A merge path
/// that checked the root's status under the lock before deciding to close uses this, so the
/// check and the walk share one lock.
pub(crate) async fn close_locked(
    tx: &mut Transaction<'_, Postgres>,
    root: TaskId,
    tree: Vec<SubtreeTask>,
    event: TaskEvent,
    states: &PullRequestStates,
    actor: &Principal,
) -> Result<(), DbError> {
    let plan = plan_closing(tx, root, tree, event, states).await?;
    apply_plan(tx, &plan, actor).await
}

/// The pull request facts of one subtask at a closing (design D3, D5): a recorded merge counts
/// as no pull request, a pending job that opens the pull request counts as open, otherwise the
/// forge's answer by number — or `None` when the forge gave no answer or was not asked.
async fn closing_pr(
    tx: &mut Transaction<'_, Postgres>,
    task: &SubtreeTask,
    states: &PullRequestStates,
) -> Result<ClosingPr, DbError> {
    let Some(number) = task.pr_number else {
        return Ok(
            if has_unfinished_pr_open_job(&mut **tx, TaskId::from_uuid(task.id)).await? {
                ClosingPr::Opening
            } else {
                ClosingPr::NoPr
            },
        );
    };
    if task.pr_merged_at.is_some() {
        return Ok(ClosingPr::RecordedMerge);
    }
    let number = super::tree::pr_number_u64(number)?;
    Ok(ClosingPr::Forge(states.get(&number).copied()))
}
