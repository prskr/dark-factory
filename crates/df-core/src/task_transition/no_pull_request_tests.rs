//! Tests of the run end of a subtask without a pull request (`run-orchestration`, "Subtask
//! without a pull request" and "Recorded pushes decide whether a branch was pushed"): a
//! writable subtask of a task of the same project, on its own branch, that no run pushed is
//! Done when its run completes, like a read-only subtask.

use super::*;
use TaskStatus::*;

/// A writable subtask of a task of the same project: its own `factory/task/<KEY>` branch, no
/// pull request, no push of it recorded.
fn subtask_without_pr(status: TaskStatus) -> TaskSnapshot {
    TaskSnapshot {
        status,
        has_parent: true,
        top_level: false,
        ..TaskSnapshot::new_task()
    }
}

fn run_ended(task: &TaskSnapshot, outcome: RunOutcome, task_branch_pushed: bool) -> Transition {
    transition(
        task,
        TaskEvent::RunEnded(RunEnded {
            run_id: RunId::new(),
            outcome,
            detail: String::new(),
            retry_after: None,
            task_branch_pushed,
            stop_requested_at: None,
            max_auto_resumes: 3,
            resume_backoff: SignedDuration::from_mins(2),
            now: Timestamp::now(),
        }),
    )
    .unwrap()
}

fn count(next: &Transition, effect: &Effect) -> usize {
    next.effects.iter().filter(|e| *e == effect).count()
}

/// The (`open`, `ready`) pairs of the enqueued `pr.sync` jobs.
fn pr_syncs(next: &Transition) -> Vec<(bool, bool)> {
    next.effects
        .iter()
        .filter_map(|e| match e {
            Effect::EnqueuePrSync { open, ready, .. } => Some((*open, *ready)),
            _ => None,
        })
        .collect()
}

// Scenario "Reviewer subtask completes without a push": Done at once, with everything a
// read-only subtask gets, and one NotifyParent(Completed) for the parent's single message.
#[test]
fn a_subtask_without_a_push_is_done_when_its_run_completes() {
    let next = run_ended(&subtask_without_pr(Running), RunOutcome::Completed, false);
    assert_eq!(next.status, Completed);
    assert!(pr_syncs(&next).is_empty(), "{:?}", next.effects);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Completion)), 1);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Done)), 1);
    assert_eq!(count(&next, &Effect::NotifyDependents), 1);
    assert_eq!(
        count(
            &next,
            &Effect::CloseRequests {
                reason: "task-completed"
            }
        ),
        1
    );
    assert_eq!(count(&next, &Effect::NotifyParent(ChildEnd::Completed)), 1);
    assert_eq!(count(&next, &Effect::NotifyParent(ChildEnd::Done)), 0);
}

// Scenario "Unchanged branch reported as pushed" of "Recorded pushes decide whether a branch
// was pushed": the runtime's report is no evidence of a push, only the recorded pushes count.
#[test]
fn a_subtask_whose_unchanged_branch_is_reported_as_pushed_is_still_done() {
    let next = run_ended(&subtask_without_pr(Running), RunOutcome::Completed, true);
    assert_eq!(next.status, Completed);
    assert!(pr_syncs(&next).is_empty(), "{:?}", next.effects);
}

// The `pr.sync` skip of a subtask without a pull request applies to every run outcome, not only
// `completed`: an ended turn that the runtime reports as pushed enqueues no job either, unless a
// push was recorded (the job then opens the pull request, not ready yet).
#[test]
fn an_ended_turn_enqueues_a_pr_sync_job_only_when_a_push_was_recorded() {
    for (case, task_branch_ever_pushed, expected) in [
        ("no recorded push", false, Vec::new()),
        ("recorded push", true, vec![(true, false)]),
    ] {
        let task = TaskSnapshot {
            task_branch_ever_pushed,
            ..subtask_without_pr(Running)
        };
        let next = run_ended(&task, RunOutcome::EndTurn, true);
        assert_eq!(next.status, Waiting, "{case}");
        assert_eq!(pr_syncs(&next), expected, "{case}");
    }
}

// Scenarios "Subtask pushed in an earlier run" (and "Push without a known result" of "Recorded
// pushes...": an unknown result counts as pushed), "Subtask on an existing branch", "Top-level
// task without a push", "Writable subtask of a chat", "Delegated task" and "Base task of another
// task": every exclusion keeps the task in review, counts no Done and enqueues a `pr.sync` job
// that marks the pull request ready (none opens: no push of the ending run was reported).
#[test]
fn an_exclusion_from_done_at_once_keeps_the_subtask_in_review() {
    for (case, task) in [
        (
            "pushed in an earlier run",
            TaskSnapshot {
                task_branch_ever_pushed: true,
                ..subtask_without_pr(Running)
            },
        ),
        (
            "on an existing branch",
            TaskSnapshot {
                existing_branch: true,
                ..subtask_without_pr(Running)
            },
        ),
        (
            "top-level without a parent",
            TaskSnapshot {
                status: Running,
                top_level: true,
                ..TaskSnapshot::new_task()
            },
        ),
        (
            "top-level with a parent (a chat or another project)",
            TaskSnapshot {
                status: Running,
                has_parent: true,
                top_level: true,
                ..TaskSnapshot::new_task()
            },
        ),
        (
            "base task of another task",
            TaskSnapshot {
                is_base_task: true,
                ..subtask_without_pr(Running)
            },
        ),
    ] {
        let next = run_ended(&task, RunOutcome::Completed, false);
        assert_eq!(next.status, InReview, "{case}");
        assert_eq!(count(&next, &Effect::RecordFirst(First::Done)), 0, "{case}");
        assert_eq!(pr_syncs(&next), [(false, true)], "{case}");
    }
}

// Scenario "Subtask pushes in the ending run": in review, and a `pr.sync` job that opens its
// pull request is enqueued.
#[test]
fn a_subtask_that_pushes_in_the_ending_run_goes_to_review_and_syncs_its_pr() {
    let task = TaskSnapshot {
        task_branch_ever_pushed: true,
        ..subtask_without_pr(Running)
    };
    let next = run_ended(&task, RunOutcome::Completed, true);
    assert_eq!(next.status, InReview);
    assert_eq!(pr_syncs(&next), [(true, true)]);
}

// Scenario "Message waiting": a waiting message requeues the task and counts only the
// Completion, not the Done.
#[test]
fn an_undelivered_message_queues_a_subtask_without_a_pull_request() {
    let task = TaskSnapshot {
        undelivered_messages: true,
        ..subtask_without_pr(Running)
    };
    let next = run_ended(&task, RunOutcome::Completed, false);
    assert_eq!(next.status, Queued);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Completion)), 1);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Done)), 0);
    assert_eq!(
        count(
            &next,
            &Effect::CloseRequests {
                reason: "task-completed"
            }
        ),
        0
    );
}
