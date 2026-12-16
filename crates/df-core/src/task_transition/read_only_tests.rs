//! Tests of the run end of a read-only subtask (`run-orchestration`, "Run end of a read-only
//! subtask"; `task-delegation`, "Read-only child completes once").

use super::*;
use TaskStatus::*;

fn subtask(status: TaskStatus) -> TaskSnapshot {
    TaskSnapshot {
        status,
        read_only_workspace: true,
        ..TaskSnapshot::new_task()
    }
}

fn run_ended(task: &TaskSnapshot, outcome: RunOutcome) -> Transition {
    transition(
        task,
        TaskEvent::RunEnded(RunEnded {
            run_id: RunId::new(),
            outcome,
            detail: String::new(),
            retry_after: None,
            task_branch_pushed: false,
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

fn has_pr_sync(next: &Transition) -> bool {
    next.effects
        .iter()
        .any(|e| matches!(e, Effect::EnqueuePrSync { .. }))
}

// Scenario "Read-only subtask completes".
#[test]
fn a_read_only_subtask_is_done_when_its_run_completes() {
    let next = run_ended(&subtask(Running), RunOutcome::Completed);
    assert_eq!(next.status, Completed);
}

// Scenarios "Dependents of both kinds start" and "Read-only child done".
#[test]
fn a_read_only_completion_records_both_firsts_and_notifies_once() {
    let next = run_ended(&subtask(Running), RunOutcome::Completed);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Completion)), 1);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Done)), 1);
    assert_eq!(count(&next, &Effect::NotifyDependents), 1);
    assert_eq!(count(&next, &Effect::NotifyParent(ChildEnd::Completed)), 1);
    assert_eq!(count(&next, &Effect::NotifyParent(ChildEnd::Done)), 0);
}

// Scenario "Open approval closed".
#[test]
fn a_read_only_completion_closes_the_open_requests_and_writes_no_audit() {
    let next = run_ended(&subtask(Running), RunOutcome::Completed);
    assert_eq!(
        count(
            &next,
            &Effect::CloseRequests {
                reason: "task-completed"
            }
        ),
        1
    );
    assert!(
        !next
            .effects
            .iter()
            .any(|e| matches!(e, Effect::Audit { .. })),
        "{:?}",
        next.effects
    );
}

// Scenarios "Read-only subtask completes" (no PR) and "Push report" of `pull-request-lifecycle`.
#[test]
fn a_read_only_subtask_enqueues_no_pr_job() {
    for outcome in [RunOutcome::Completed, RunOutcome::EndTurn] {
        let next = run_ended(&subtask(Running), outcome);
        assert!(!has_pr_sync(&next), "{outcome:?}: {:?}", next.effects);
    }
    let mut pushed = RunEnded {
        run_id: RunId::new(),
        outcome: RunOutcome::EndTurn,
        detail: String::new(),
        retry_after: None,
        task_branch_pushed: true,
        stop_requested_at: None,
        max_auto_resumes: 3,
        resume_backoff: SignedDuration::from_mins(2),
        now: Timestamp::now(),
    };
    pushed.outcome = RunOutcome::Completed;
    let next = transition(&subtask(Running), TaskEvent::RunEnded(pushed)).unwrap();
    assert!(!has_pr_sync(&next), "{:?}", next.effects);
}

// Scenario "Queued instead of Done".
#[test]
fn an_undelivered_message_queues_a_read_only_subtask_and_records_only_the_completion() {
    let task = TaskSnapshot {
        undelivered_messages: true,
        ..subtask(Running)
    };
    let next = run_ended(&task, RunOutcome::Completed);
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

// Scenario "Turn ended without completion".
#[test]
fn a_read_only_subtask_that_ends_its_turn_waits() {
    let next = run_ended(&subtask(Running), RunOutcome::EndTurn);
    assert_eq!(next.status, Waiting);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Done)), 0);
}

// Scenario "Child cancelled before its run ended".
#[test]
fn a_cancelled_read_only_subtask_stays_cancelled_and_notifies_nobody() {
    let next = run_ended(&subtask(Cancelled), RunOutcome::Completed);
    assert_eq!(next.status, Cancelled);
    assert!(
        !next.effects.iter().any(|e| matches!(
            e,
            Effect::RecordFirst(_) | Effect::NotifyDependents | Effect::NotifyParent(_)
        )),
        "{:?}",
        next.effects
    );
}

// Scenario "Marked Done later": the board's mark-done event sends the message, the run end of
// the already Done subtask doesn't.
#[test]
fn a_read_only_subtask_marked_done_during_its_run_tells_its_parent_once() {
    let next = run_ended(&subtask(Completed), RunOutcome::Completed);
    assert_eq!(next.status, Completed);
    assert_eq!(count(&next, &Effect::NotifyParent(ChildEnd::Completed)), 0);
    assert_eq!(count(&next, &Effect::RecordFirst(First::Done)), 0);
}

// Scenario "Completion, then merge": a writable task is unchanged.
#[test]
fn a_task_with_a_writable_workspace_still_goes_to_review() {
    let writable = TaskSnapshot {
        status: Running,
        ..TaskSnapshot::new_task()
    };
    let next = run_ended(&writable, RunOutcome::Completed);
    assert_eq!(next.status, InReview);
    assert!(has_pr_sync(&next));
    assert_eq!(count(&next, &Effect::RecordFirst(First::Done)), 0);
}
