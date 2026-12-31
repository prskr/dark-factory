//! Applies task events (ADR-0055): the one place that writes `tasks.status`.
//!
//! [`apply_task_event`] locks the task, loads its [`TaskSnapshot`], asks
//! [`df_core::task_transition::transition`] what the event means, writes the result and executes
//! the effects, all in the caller's transaction. The rules live in `df-core`; this module only
//! reads, writes and locks.
//!
//! The module also holds what those effects write: the outbox payloads [`PrSyncJob`] and
//! [`MarkDraftJob`], the insertion of queued messages ([`queue_message_tx`], [`insert_message`]),
//! the task-row locks and the stop request of a run.

use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use std::collections::VecDeque;

use df_core::run_transition::{FinalizeReason, RunEvent};
use df_core::task_transition::{
    ActiveRun, ChildEnd, ChildEnded, ChildStalled, Effect, First, Notice, PrState, StallFacts,
    StopScope, TaskEvent, TaskSnapshot, Transition, transition,
};
use df_core::{Principal, RunState, TaskId, is_satisfied};
use sqlx::{Postgres, Transaction};

use crate::audit::{NewAuditEntry, write_audit_entry};
use crate::notify::{Notification, publish};
use crate::pool::DbError;
use crate::run_events::{RunEnv, apply_run_event};
use crate::runs::{active_run_of_task, state_list};
use crate::task_views::status_list;
use crate::tasks::{TaskMessageRow, on_existing_branch};
use df_core::{ProjectId, PromptId, RunId, TaskKey, TaskStatus};
use df_proto::prost::Message;
use df_proto::transcript::v1::{ContentBlock, WebhookReceived};
use serde::{Deserialize, Serialize};

/// Work that an effect leaves for another task, applied after the current task's writes.
pub(crate) enum Followup {
    Event(TaskId, TaskEvent),
    /// The parent hears about a child. The message is built when the parent's turn comes, after
    /// the child's dependents were released.
    ChildEnded {
        child: TaskId,
        parent: TaskId,
        how: ChildEnd,
    },
    /// The parent hears of a stall of a child (design D4 of `wake-parent-on-stopped-subtask`).
    /// The message is built from the child's rows when the follow-up is applied.
    ChildStalled {
        child: TaskId,
        parent: TaskId,
        stall: i32,
    },
}

/// Applies `events` to their tasks, in order, and returns what changed for each. `actor` is the
/// principal of the audit entries and of the requests the transitions close.
///
/// All events are applied first and only then the follow-ups on other tasks (design D6): a
/// subtask that becomes Done releases its dependents only after every cancellation is written,
/// so a cancelled sibling never is `queued`, not even inside the transaction, and its audit
/// entry shows the true old status.
///
/// Each event locks its task's rows like [`apply_task_event`] does; the caller of a subtree
/// closing or cancelling holds the subtree locks already.
pub async fn apply_task_events(
    tx: &mut Transaction<'_, Postgres>,
    events: &[(TaskId, TaskEvent)],
    actor: &Principal,
) -> Result<Vec<Transition>, DbError> {
    let mut firsts = Vec::with_capacity(events.len());
    let mut queue = VecDeque::new();
    for (task_id, event) in events {
        let (first, followups) = apply_one(tx, *task_id, event.clone(), actor, true).await?;
        firsts.push(first);
        queue.extend(followups);
    }
    let cascade = Principal::system("task.cascade");
    while let Some(followup) = queue.pop_front() {
        let (target, event) = match followup {
            Followup::Event(target, event) => (target, event),
            Followup::ChildEnded { child, parent, how } => (
                parent,
                TaskEvent::ChildEnded(load_child_ended(tx, child, how).await?),
            ),
            Followup::ChildStalled {
                child,
                parent,
                stall,
            } => (
                parent,
                TaskEvent::ChildStalled(load_child_stalled(tx, child, stall).await?),
            ),
        };
        // A follow-up never fails on a deleted target: a deleted task is always closed, so
        // `DependencySatisfied`, `ChildEnded` and `ChildStalled` change nothing on it.
        let (_, more) = apply_one(tx, target, event, &cascade, false).await?;
        queue.extend(more);
    }
    Ok(firsts)
}

/// Applies `event` to the task and returns what changed. `actor` is the principal of the audit
/// entry and of the requests the transition closes.
///
/// Locks the task row, after its run rows for events a board member or the merge raises
/// (`MarkedDone`, `Cancelled`); every other event locks the task row only, which the caller may
/// hold already. A command the status does not allow is [`DbError::Conflict`].
///
/// Effects on other tasks (dependents, then the parent) are applied in the same transaction from
/// a work queue. They lock only the other task's row, never its run rows (ADR-0055).
pub async fn apply_task_event(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    event: TaskEvent,
    actor: &Principal,
) -> Result<Transition, DbError> {
    let mut firsts = apply_task_events(tx, &[(task_id, event)], actor).await?;
    Ok(firsts.pop().expect("one event applied"))
}

async fn apply_one(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    event: TaskEvent,
    actor: &Principal,
    reject_deleted: bool,
) -> Result<(Transition, Vec<Followup>), DbError> {
    if matches!(
        event,
        TaskEvent::MarkedDone(_) | TaskEvent::Cancelled { .. }
    ) {
        lock_runs_then_task(tx, task_id).await?;
    }
    let after = match &event {
        TaskEvent::RunEnded(end) => end.stop_requested_at,
        _ => None,
    };
    let snapshot = load_snapshot(tx, task_id, after, reject_deleted, &event).await?;
    let next =
        transition(&snapshot, event).map_err(|rejected| DbError::Conflict(rejected.to_string()))?;
    if next.touch || next.changes(&snapshot) {
        write_status(tx, task_id, &next).await?;
    }
    let followups = execute_effects(tx, task_id, &next, actor).await?;
    Ok((next, followups))
}

/// Executes the effects of a transition for the task `task_id`, in order. The caller holds the
/// task row lock. Returns the work for other tasks.
pub(crate) async fn execute_effects(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    next: &Transition,
    actor: &Principal,
) -> Result<Vec<Followup>, DbError> {
    let mut discarded = None;
    let mut followups = Vec::new();
    for effect in &next.effects {
        match effect {
            Effect::EnqueuePrSync {
                run_id,
                open,
                ready,
            } => {
                let ready = if *ready {
                    Some(clock_under_task_lock(tx).await?)
                } else {
                    None
                };
                let job = PrSyncJob {
                    task_id,
                    run_id: *run_id,
                    open: *open,
                    ready,
                };
                crate::outbox::enqueue(tx, PR_SYNC_KIND, &serde_json::to_value(job)?).await?;
            }
            Effect::EnqueueMarkDraft => {
                let job = serde_json::to_value(MarkDraftJob { task_id })?;
                crate::outbox::enqueue(tx, MARK_DRAFT_KIND, &job).await?;
            }
            Effect::FinalizeIdleRun => finalize_idle_run(tx, task_id).await?,
            Effect::StopRun(scope) => {
                request_stop_tx(tx, task_id, *scope).await?;
            }
            Effect::DiscardMessages => discarded = Some(discard_messages(tx, task_id).await?),
            Effect::CloseRequests { reason } => {
                crate::requests::close_pending_for_task(tx, task_id, reason, actor).await?;
            }
            Effect::ReaddressQuestions => {
                crate::requests::readdress_to_humans_tx(tx, task_id).await?;
            }
            Effect::Audit { action, details } => {
                let mut details = details.clone();
                if let (Some(count), Some(object)) = (discarded, details.as_object_mut()) {
                    object.insert("discarded_messages".into(), count.into());
                }
                let entry = NewAuditEntry::new(
                    actor.clone(),
                    Vec::new(),
                    *action,
                    "task",
                    task_id.to_string(),
                )
                .with_details(&details)?;
                write_audit_entry(&mut **tx, &entry).await?;
            }
            Effect::Publish(Notice::ParentTaskChanged) => {
                if let Some(parent) = parent_of(tx, task_id).await? {
                    publish(&mut **tx, &Notification::TaskChanged { task_id: parent }).await?;
                }
            }
            Effect::Publish(notice) => {
                publish(&mut **tx, &notification(*notice, task_id)).await?;
            }
            Effect::RecordFirst(first) => record_first(tx, task_id, *first).await?,
            Effect::NotifyDependents => {
                for dependent in dependents(tx, task_id).await? {
                    followups.push(Followup::Event(dependent, TaskEvent::DependencySatisfied));
                }
            }
            Effect::NotifyParent(how) => {
                if let Some(parent) = parent_of(tx, task_id).await? {
                    followups.push(Followup::ChildEnded {
                        child: task_id,
                        parent,
                        how: *how,
                    });
                }
            }
            Effect::NotifyParentOfStall { stall } => {
                if let Some(parent) = parent_of(tx, task_id).await? {
                    followups.push(Followup::ChildStalled {
                        child: task_id,
                        parent,
                        stall: *stall,
                    });
                }
            }
            Effect::SetArchived(by) => set_archived(tx, task_id, by.as_ref()).await?,
            Effect::QueueMessage { author, text } => {
                let content = vec![text_block(text.clone(), false)];
                let author = author.clone();
                // The message arm sets the status: async recursion needs the box.
                Box::pin(queue_message_tx(tx, task_id, author, content, None)).await?;
            }
        }
    }
    Ok(followups)
}

/// The parent of `task_id`, if it has one.
async fn parent_of(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<Option<TaskId>, DbError> {
    let parent = sqlx::query_scalar!(
        "SELECT parent_id FROM tasks WHERE id = $1",
        task_id.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(parent.map(TaskId::from_uuid))
}

/// Archives the chat by `by` now, or with `None` takes it out of the archive.
async fn set_archived(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    by: Option<&Principal>,
) -> Result<(), DbError> {
    let archiving = by.is_some();
    let by = by.map(serde_json::to_value).transpose()?;
    sqlx::query!(
        "UPDATE tasks SET archived_at = CASE WHEN $2::jsonb IS NULL THEN NULL ELSE now() END,
             archived_by = $2 WHERE id = $1",
        task_id.as_uuid(),
        by
    )
    .execute(&mut **tx)
    .await?;
    if archiving {
        // The run that still waits for a message in its keep-alive window gives up its slot: no
        // prompt reaches a run of an archived chat.
        if let Some(run_id) = crate::runs::idle_run_of_task(&mut **tx, task_id).await? {
            publish(&mut **tx, &Notification::ReleaseIdle { run_id }).await?;
        }
    }
    Ok(())
}

async fn record_first(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    first: First,
) -> Result<(), DbError> {
    match first {
        First::Completion => {
            sqlx::query!(
                "UPDATE tasks SET first_completed_at = COALESCE(first_completed_at, now()) WHERE id = $1",
                task_id.as_uuid()
            )
            .execute(&mut **tx)
            .await?;
        }
        First::Done => {
            sqlx::query!(
                "UPDATE tasks SET first_done_at = COALESCE(first_done_at, now()) WHERE id = $1",
                task_id.as_uuid()
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

async fn dependents(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<Vec<TaskId>, DbError> {
    let ids = sqlx::query_scalar!(
        "SELECT task_id FROM task_dependencies WHERE depends_on_task_id = $1 ORDER BY task_id",
        task_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(ids.into_iter().map(TaskId::from_uuid).collect())
}

/// What the parent is told about the child, read from the child's rows as they are now.
pub(crate) async fn load_child_ended(
    tx: &mut Transaction<'_, Postgres>,
    child: TaskId,
    how: ChildEnd,
) -> Result<ChildEnded, DbError> {
    let facts = sqlx::query!(
        "SELECT key, title, pr_url FROM tasks WHERE id = $1",
        child.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    let last_run = sqlx::query!(
        "SELECT detail, completion_summary FROM runs WHERE task_id = $1
         ORDER BY number DESC LIMIT 1",
        child.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    let (detail, summary) =
        last_run.map_or_else(Default::default, |run| (run.detail, run.completion_summary));
    // Tasks whose dependency on the child is still unsatisfied.
    let times = sqlx::query!(
        "SELECT first_completed_at, first_done_at FROM tasks WHERE id = $1",
        child.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    let dependents = sqlx::query!(
        "SELECT t.key, d.kind FROM task_dependencies d JOIN tasks t ON t.id = d.task_id
         WHERE d.depends_on_task_id = $1 AND t.status = 'awaiting_dependencies'
         ORDER BY t.number",
        child.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut waiting_dependents = Vec::new();
    for dependent in dependents {
        if !dependency_satisfied(
            &dependent.kind,
            times.first_completed_at.map(Into::into),
            times.first_done_at.map(Into::into),
        )? {
            waiting_dependents.push(dependent.key);
        }
    }
    // Names of the child only; `key` is the prefix agents pass to `read_artifact`.
    let artifacts = sqlx::query_scalar!(
        r#"SELECT $2::text || '/' || name AS "name!" FROM task_artifacts WHERE task_id = $1
         ORDER BY updated_at DESC, name"#,
        child.as_uuid(),
        &facts.key,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(ChildEnded {
        key: facts.key,
        artifacts,
        title: facts.title,
        how,
        detail,
        summary,
        pr_url: facts.pr_url,
        waiting_dependents,
    })
}

/// What the parent is told about the stalled child, read from the child's rows as they are now
/// (design D4 of `wake-parent-on-stopped-subtask`): its key, title and pull request, and the
/// last text its agent wrote in its last turn — the newest agent message with text of the turn
/// of the newest `turn_ended` item. A turn without one has `None`.
async fn load_child_stalled(
    tx: &mut Transaction<'_, Postgres>,
    child: TaskId,
    stall: i32,
) -> Result<ChildStalled, DbError> {
    let facts = sqlx::query!(
        "SELECT key, title, pr_url FROM tasks WHERE id = $1",
        child.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    let last_turn = sqlx::query!(
        r#"SELECT run_id, turn_id FROM transcript_items
         WHERE task_id = $1 AND kind = 'turn_ended'
         ORDER BY id DESC LIMIT 1"#,
        child.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    let last_text = match last_turn {
        Some(turn) => {
            sqlx::query_scalar!(
                r#"SELECT text AS "text!" FROM transcript_items
                 WHERE task_id = $1 AND run_id = $2 AND turn_id = $3
                   AND kind = 'agent_message' AND text IS NOT NULL
                 ORDER BY id DESC LIMIT 1"#,
                child.as_uuid(),
                turn.run_id,
                turn.turn_id,
            )
            .fetch_optional(&mut **tx)
            .await?
        }
        None => None,
    };
    Ok(ChildStalled {
        key: facts.key,
        title: facts.title,
        stall,
        pr_url: facts.pr_url,
        last_text,
    })
}

/// Whether a dependency of the stored `kind` is satisfied by a target with these first-times.
fn dependency_satisfied(
    kind: &str,
    first_completed_at: Option<Timestamp>,
    first_done_at: Option<Timestamp>,
) -> Result<bool, DbError> {
    Ok(is_satisfied(
        kind.parse()?,
        first_completed_at,
        first_done_at,
    ))
}

fn notification(notice: Notice, task_id: TaskId) -> Notification {
    match notice {
        Notice::TaskChanged | Notice::ParentTaskChanged => Notification::TaskChanged { task_id },
        Notice::TaskMessageQueued => Notification::TaskMessageQueued { task_id },
        Notice::TaskMessageChanged => Notification::TaskMessageChanged { task_id },
    }
}

/// Locks the task row and reads what the rules need. With `after`, only messages queued after
/// that time count as undelivered: for a run a board member stopped, the earlier ones wait for
/// the next message. With `reject_deleted`, a deleted task is [`DbError::TaskDeleted`]: deleted
/// tasks are final, no event applies to them (`task-retention` D9). The stall facts of design D2
/// of `wake-parent-on-stopped-subtask` are read for `TurnEnded` only; every other event never
/// reports a stall.
async fn load_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    after: Option<Timestamp>,
    reject_deleted: bool,
    event: &TaskEvent,
) -> Result<TaskSnapshot, DbError> {
    let row = sqlx::query!(
        r#"SELECT t.status, t.resume_at, t.auto_resumes, t.stalls_in_a_row,
             t.pr_number IS NOT NULL AS "has_pr!",
             t.pr_merged_at IS NOT NULL AS "merged!", t.parent_id IS NOT NULL AS "has_parent!",
             t.kind, t.archived_at IS NOT NULL AS "archived!", t.read_only_workspace,
             t.key, t.branch, t.deleted_at IS NOT NULL AS "deleted!",
             (t.parent_id IS NULL OR p.kind = 'chat' OR p.project_id <> t.project_id)
                 AS "top_level!"
         FROM tasks t LEFT JOIN tasks p ON p.id = t.parent_id
         WHERE t.id = $1 FOR UPDATE OF t"#,
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Err(DbError::NotFound(format!("task `{task_id}` not found")));
    };
    let key: TaskKey = row.key.parse()?;
    let existing_branch = on_existing_branch(&key, &row.branch);
    if reject_deleted && row.deleted {
        return Err(DbError::TaskDeleted(key));
    }
    // A separate statement after the row lock: under READ COMMITTED a statement that waited for
    // the lock re-reads only the locked row, so an `EXISTS` in the same statement can miss a
    // child whose creation committed meanwhile. Read here, every committed child is seen.
    let is_base_task = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM tasks c WHERE c.base_task_id = $1) AS "is_base_task!""#,
        task_id.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    let ever_ran = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM runs WHERE task_id = $1) AS "ever_ran!""#,
        task_id.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?;
    let dependencies = sqlx::query!(
        "SELECT d.kind, t.first_completed_at, t.first_done_at
             FROM task_dependencies d JOIN tasks t ON t.id = d.depends_on_task_id
             WHERE d.task_id = $1",
        task_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut unsatisfied_dependencies = 0_u32;
    for d in dependencies {
        if !dependency_satisfied(
            &d.kind,
            d.first_completed_at.map(Into::into),
            d.first_done_at.map(Into::into),
        )? {
            unsatisfied_dependencies += 1;
        }
    }
    let undelivered_messages = sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1 FROM task_messages
             WHERE task_id = $1 AND undelivered
               AND ($2::timestamptz IS NULL OR queued_at > $2)) AS "undelivered!""#,
        task_id.as_uuid(),
        after.map(ToSqlx::to_sqlx),
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(TaskSnapshot {
        kind: row.kind.parse()?,
        archived: row.archived,
        read_only_workspace: row.read_only_workspace,
        pending_approvals: has_pending_approval(tx, task_id).await?,
        status: row.status.parse()?,
        resume_at: row.resume_at.map(Into::into),
        auto_resumes: row.auto_resumes,
        active_run: active_run(tx, task_id).await?,
        ever_ran,
        unsatisfied_dependencies,
        undelivered_messages,
        pr: match (row.has_pr, row.merged) {
            (false, _) => PrState::None,
            (true, false) => PrState::Unmerged,
            (true, true) => PrState::Merged,
        },
        has_parent: row.has_parent,
        top_level: row.top_level,
        existing_branch,
        task_branch_ever_pushed: task_branch_ever_pushed(tx, task_id).await?,
        is_base_task,
        stalls_in_a_row: row.stalls_in_a_row,
        stall_facts: if matches!(event, TaskEvent::TurnEnded) {
            Some(load_stall_facts(tx, task_id).await?)
        } else {
            None
        },
    })
}

/// The facts that decide whether the end of a turn is a stall (design D2 of
/// `wake-parent-on-stopped-subtask`), read from the rows the real events wrote. The last turn is
/// the newest `turn_ended` item of the task; its messages are the `user_message` items of its
/// `(run_id, turn_id)`, whose payloads carry the author as the runtime echoed it.
async fn load_stall_facts(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<StallFacts, DbError> {
    // A board member interrupted the last turn when its `TurnEnded` event names one.
    let interrupted = sqlx::query_scalar!(
        r#"SELECT payload #>> '{turnEnded,interruptedBy}'
         FROM transcript_items
         WHERE task_id = $1 AND kind = 'turn_ended'
         ORDER BY id DESC LIMIT 1"#,
        task_id.as_uuid(),
    )
    .fetch_optional(&mut **tx)
    .await?
    .flatten()
    .is_some_and(|by| !by.is_empty());
    // The turn that ended answered a board member's message when the newest turn with a message
    // other than an automatic resume (`run.resumed`) has one with a human author. A turn started
    // only by a resume continues the turn before it, so resume-only turns are skipped.
    let answered_human = sqlx::query_scalar!(
        r#"WITH turns AS (
             SELECT run_id, turn_id, max(id) AS last_id,
                    bool_or(payload #> '{userMessage,author}' -> 'human' IS NOT NULL) AS human,
                    bool_or(payload #>> '{userMessage,author,system,reason}'
                            IS DISTINCT FROM 'run.resumed') AS has_other
             FROM transcript_items
             WHERE task_id = $1 AND kind = 'user_message'
             GROUP BY run_id, turn_id
           )
           SELECT human AS "human!"
           FROM turns
           WHERE has_other
           ORDER BY last_id DESC
           LIMIT 1"#,
        task_id.as_uuid(),
    )
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(false);
    // A question or approval request of the task is pending, blocking or not.
    let pending_request = sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1 FROM agent_requests WHERE task_id = $1 AND state = $2
           ) AS "pending!""#,
        task_id.as_uuid(),
        crate::requests::RequestState::Pending.as_str(),
    )
    .fetch_one(&mut **tx)
    .await?;
    let open_subtask = !crate::tasks::open_subtasks(&mut **tx, task_id)
        .await?
        .is_empty();
    Ok(StallFacts {
        interrupted,
        answered_human,
        pending_request,
        open_subtask,
    })
}

/// The active run of the task, as the status rules see it.
async fn active_run(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<ActiveRun, DbError> {
    let active_run = sqlx::query_scalar!(
        r#"SELECT CASE
             WHEN EXISTS (SELECT 1 FROM runs WHERE task_id = $1 AND stop_requested_at IS NULL
                          AND state <> ALL($2))
                 THEN 'connected'
             WHEN EXISTS (SELECT 1 FROM runs WHERE task_id = $1 AND stop_requested_at IS NOT NULL
                          AND state <> ALL($3))
                 THEN 'stop_requested'
             WHEN EXISTS (SELECT 1 FROM runs WHERE task_id = $1 AND state = 'finalizing')
                 THEN 'finalizing'
             ELSE 'none'
         END AS "active_run!""#,
        task_id.as_uuid(),
        &state_list(RunState::NOT_COMMANDABLE),
        &state_list(RunState::TERMINAL),
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(match active_run.as_str() {
        "connected" => ActiveRun::Connected,
        "stop_requested" => ActiveRun::StopRequested,
        "finalizing" => ActiveRun::Finalizing,
        "none" => ActiveRun::None,
        other => return Err(DbError::InvalidData(format!("active run `{other}`"))),
    })
}

/// Whether a run of the task recorded a push of its task branch: a ref named
/// `refs/heads/<branch>` in any push of the task's runs, whatever the verdict of the ref or of
/// the push. A refused push can have reached the forge and can leave a pending exception request
/// that a Done must not close, so every recorded push counts and a late verdict never hides
/// work. An empty branch (a chat, a read-only subtask) matches no ref.
async fn task_branch_ever_pushed(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
             SELECT 1 FROM git_pushes p
             JOIN runs r ON r.id = p.run_id
             JOIN tasks t ON t.id = r.task_id
             WHERE t.id = $1
               AND EXISTS (
                 SELECT 1 FROM jsonb_array_elements(p.refs) AS u(ref)
                 WHERE u.ref ->> 'name' = 'refs/heads/' || t.branch
               )
           ) AS "pushed!""#,
        task_id.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await?)
}

/// Whether an approval request of the task is pending.
async fn has_pending_approval(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM agent_requests WHERE task_id = $1 AND state = $2 AND kind = $3)
           AS "pending!""#,
        task_id.as_uuid(),
        crate::requests::RequestState::Pending.as_str(),
        crate::requests::RequestKind::Approval.as_str()
    )
    .fetch_one(&mut **tx)
    .await?)
}

async fn write_status(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    next: &Transition,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE tasks SET status = $2, resume_at = $3, auto_resumes = $4, stalls_in_a_row = $5,
         updated_at = now()
         WHERE id = $1",
        task_id.as_uuid(),
        next.status.as_str(),
        next.resume_at.map(ToSqlx::to_sqlx),
        next.auto_resumes,
        next.stalls_in_a_row,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// An idle run (`awaiting_input`) becomes `finalizing`, and one that is `finalizing` for `idle`
/// (released) takes `done` as its reason, so the replica holding its stream cancels it: no
/// prompt reaches it from here on. `run_transition` decides for every other state.
async fn finalize_idle_run(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<(), DbError> {
    if let Some(run_id) = active_run_of_task(&mut **tx, task_id).await? {
        let event = RunEvent::Finalize(FinalizeReason::Done);
        apply_run_event(tx, run_id, event, &RunEnv::none()).await?;
    }
    Ok(())
}

async fn discard_messages(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<u64, DbError> {
    Ok(sqlx::query!(
        "UPDATE task_messages SET discarded_at = now()
         WHERE task_id = $1 AND undelivered",
        task_id.as_uuid()
    )
    .execute(&mut **tx)
    .await?
    .rows_affected())
}

/// Sets the status of a task with SQL and publishes `task_changed`, for tests that need a status
/// the events reach only through a long history. Not for production code: it skips the
/// transition rules.
#[cfg(any(test, feature = "test-util"))]
pub async fn set_status_for_test(pool: &sqlx::PgPool, task_id: TaskId, status: TaskStatus) {
    sqlx::query!(
        "UPDATE tasks SET status = $2, updated_at = now() WHERE id = $1",
        task_id.as_uuid(),
        status.as_str()
    )
    .execute(pool)
    .await
    .expect("a test database accepts the status");
    publish(pool, &Notification::TaskChanged { task_id })
        .await
        .expect("a test database publishes the change");
}

/// Outbox kind that marks a task's open pull request as draft again; payload [`MarkDraftJob`].
pub const MARK_DRAFT_KIND: &str = "pr.mark_draft";

/// Payload of a [`MARK_DRAFT_KIND`] job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkDraftJob {
    pub task_id: TaskId,
}

/// Outbox kind for the forge actions of a task's pull request; payload [`PrSyncJob`].
pub const PR_SYNC_KIND: &str = "pr.sync";

/// Payload of a [`PR_SYNC_KIND`] job (`pr-forge-outbox` design D1). `open_subtasks` reads the
/// fields `task_id` and `open` from the JSON in SQL (`tasks/tree.rs`), as does
/// `outbox::has_unfinished_pr_open_job` and `task_views::list_task_items`: renaming either needs
/// all three queries changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrSyncJob {
    pub task_id: TaskId,
    /// The run whose transcript gets the forge events and whose summary is posted; mark done has
    /// none.
    pub run_id: Option<RunId>,
    /// Open the draft PR if the task has none.
    pub open: bool,
    /// Mark the PR ready for review. The value is the time of the completion; a message queued
    /// after it keeps the PR a draft.
    pub ready: Option<Timestamp>,
}

/// The database clock, for times that are ordered against `task_messages.queued_at` (a column
/// defaulting to `clock_timestamp()`, set by the insert after the task row lock): the `ready`
/// time of a [`PrSyncJob`]. `runs.stop_requested_at` uses the same clock (`clock_timestamp()` in
/// `request_stop_tx`).
///
/// The caller holds the task row lock. A message whose transaction waited for that lock inserts
/// after it, so its `queued_at` is later than the value read here; one committed before is
/// earlier. `now()` would be the transaction start and break this order (`pr-forge-outbox`
/// design D3).
pub async fn clock_under_task_lock(
    conn: &mut sqlx::PgConnection,
) -> Result<Timestamp, sqlx::Error> {
    sqlx::query_scalar!(r#"SELECT clock_timestamp() AS "clock!""#)
        .fetch_one(conn)
        .await
        .map(Into::into)
}

/// A text content block, hidden from the transcript view when `hidden`.
pub fn text_block(text: String, hidden: bool) -> ContentBlock {
    if hidden {
        ContentBlock::hidden_text(text)
    } else {
        ContentBlock::text(text)
    }
}

/// The key of the open task of `project` that holds `branch`, other than `except`.
pub(crate) async fn open_branch_holder(
    conn: &mut sqlx::PgConnection,
    project: ProjectId,
    branch: &str,
    except: Option<TaskId>,
) -> Result<Option<TaskKey>, DbError> {
    // A chat has no branch (the empty string), which holds nothing: the `tasks_open_branch` rule.
    if branch.is_empty() {
        return Ok(None);
    }
    let key = sqlx::query_scalar!(
        "SELECT key FROM tasks
         WHERE project_id = $1 AND branch = $2 AND id IS DISTINCT FROM $3
           AND status <> ALL($4)",
        project.as_uuid(),
        branch,
        except.map(|id| id.as_uuid()),
        &status_list(TaskStatus::DONE),
    )
    .fetch_optional(conn)
    .await?;
    Ok(key.map(|key| key.parse()).transpose()?)
}

/// Maps a violation of `tasks_open_branch` that the checks did not catch (a concurrent
/// reopening) to [`DbError::BranchHeld`].
pub(crate) fn branch_violation(error: sqlx::Error) -> DbError {
    let held = error
        .as_database_error()
        .and_then(|e| e.constraint())
        .is_some_and(|name| name == "tasks_open_branch");
    if held {
        DbError::BranchHeld { task: None }
    } else {
        DbError::Sqlx(error)
    }
}

/// Inserts an undelivered message at the end of the queue of the task, with the structured
/// event of a webhook message if there is one.
pub(crate) async fn insert_message(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    author: Principal,
    content: Vec<ContentBlock>,
    forge_event: Option<WebhookReceived>,
) -> Result<TaskMessageRow, DbError> {
    let prompt_id = PromptId::new();
    let msg_row = sqlx::query!(
        r#"
        INSERT INTO task_messages (id, task_id, author, content, forge_event)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id, task_id, queued_at, delivered_run_id, delivered_at
        "#,
        prompt_id.as_uuid(),
        task_id.as_uuid(),
        serde_json::to_value(&author)?,
        serde_json::to_value(&content)?,
        forge_event.as_ref().map(Message::encode_to_vec)
    )
    .fetch_one(&mut **tx)
    .await?;

    Ok(TaskMessageRow {
        id: PromptId::from_uuid(msg_row.id),
        task_id: TaskId::from_uuid(msg_row.task_id),
        author,
        content,
        queued_at: msg_row.queued_at.into(),
        delivered_run_id: msg_row.delivered_run_id.map(RunId::from_uuid),
        delivered_at: msg_row.delivered_at.map(Into::into),
        forwarded_at: None,
        forge_event,
    })
}

/// [`queue_message`] inside the caller's transaction; the notifications go out on commit.
///
/// A message that moves the task out of `in_review` or `completed` while it has an unmerged pull
/// request enqueues a [`MARK_DRAFT_KIND`] job, so the forge shows the task is working on it again
/// (`iter3-webhooks` design D5). The job leaves a closed pull request alone.
///
/// A webhook message carries its `forge_event`, which is stored with it and becomes the
/// transcript row when the message is delivered; every other message passes `None`.
pub async fn queue_message_tx(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    author: Principal,
    content: Vec<ContentBlock>,
    forge_event: Option<WebhookReceived>,
) -> Result<TaskMessageRow, DbError> {
    reject_taken_branch(tx, task_id).await?;
    apply_task_event(tx, task_id, TaskEvent::MessageQueued, &author)
        .await
        .map_err(|error| match error {
            DbError::Sqlx(error) => branch_violation(error),
            other => other,
        })?;
    insert_message(tx, task_id, author, content, forge_event).await
}

/// A message reopens a final task only if no other open task holds its branch
/// (`task-management` "Reopening needs the branch"). Nothing is queued otherwise.
async fn reject_taken_branch(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<(), DbError> {
    let task = sqlx::query!(
        "SELECT project_id, branch, status FROM tasks WHERE id = $1",
        task_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some(task) = task else {
        return Ok(());
    };
    if !matches!(task.status.as_str(), "completed" | "failed" | "cancelled") {
        return Ok(());
    }
    match open_branch_holder(
        tx,
        ProjectId::from_uuid(task.project_id),
        &task.branch,
        Some(task_id),
    )
    .await?
    {
        Some(holder) => Err(DbError::BranchHeld { task: Some(holder) }),
        None => Ok(()),
    }
}

/// Lock order everywhere: run rows, then the task row (see `lock_task` in df-agent-channel).
pub(crate) async fn lock_runs_then_task(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<(), DbError> {
    sqlx::query!(
        "SELECT 1 AS locked FROM runs WHERE task_id = $1 ORDER BY id FOR UPDATE",
        task_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    sqlx::query!(
        "SELECT 1 AS locked FROM tasks WHERE id = $1 FOR UPDATE",
        task_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(())
}

/// Sets the stop marker on the task's active run if it has none and publishes `run_changed`.
/// A `finalizing` run is ending already (`complete_task`, release): it is marked only when
/// `scope` is [`StopScope::IncludingFinalizing`] (cancelling the task), because the marker also
/// stops messages queued before the stop from requeuing the task. The caller holds the task row
/// lock; the stop time is the database clock ([`clock_under_task_lock`]), like `queued_at`.
/// Returns the run when this call stopped it.
pub(crate) async fn request_stop_tx(
    tx: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    scope: StopScope,
) -> Result<Option<RunId>, DbError> {
    let Some(run_id) = active_run_of_task(&mut **tx, task_id).await? else {
        return Ok(None);
    };
    let applied =
        apply_run_event(tx, run_id, RunEvent::StopRequested(scope), &RunEnv::none()).await?;
    Ok(applied.filter(|applied| applied.changed).map(|_| run_id))
}
