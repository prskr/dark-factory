//! Tests of when a transition readdresses the questions addressed to the task (`agent-requests`,
//! "Question readdressed").

use jiff::{SignedDuration, Timestamp};

use super::*;
use TaskStatus::*;

fn task(status: TaskStatus) -> TaskSnapshot {
    TaskSnapshot {
        status,
        ..TaskSnapshot::new_task()
    }
}

fn run_end(outcome: RunOutcome) -> TaskEvent {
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
    })
}

fn readdresses(task: &TaskSnapshot, event: TaskEvent) -> bool {
    transition(task, event)
        .unwrap()
        .effects
        .contains(&Effect::ReaddressQuestions)
}

#[test]
fn a_task_that_becomes_done_cancelled_or_failed_readdresses_its_questions() {
    assert!(readdresses(
        &task(Waiting),
        TaskEvent::MarkedDone(DoneBy::Board)
    ));
    assert!(readdresses(
        &task(Waiting),
        TaskEvent::MarkedDone(DoneBy::Merge {
            login: "ada".into()
        })
    ));
    assert!(readdresses(
        &task(Waiting),
        TaskEvent::Cancelled {
            by: CancelledBy::Board,
        }
    ));
    assert!(readdresses(&task(Running), run_end(RunOutcome::Failed)));
}

#[test]
fn exhausted_resumes_readdress_the_questions() {
    let exhausted = TaskSnapshot {
        auto_resumes: 3,
        ..task(Running)
    };
    let next = transition(&exhausted, run_end(RunOutcome::SandboxLost)).unwrap();
    assert_eq!(next.status, Failed);
    assert!(next.effects.contains(&Effect::ReaddressQuestions));
}

#[test]
fn a_resume_below_the_cap_keeps_the_questions_with_their_parent() {
    let next = transition(&task(Running), run_end(RunOutcome::SandboxLost)).unwrap();
    assert_eq!(next.status, Queued);
    assert!(!next.effects.contains(&Effect::ReaddressQuestions));
}

#[test]
fn a_completion_keeps_the_questions_with_their_parent() {
    let next = transition(&task(Running), run_end(RunOutcome::Completed)).unwrap();
    assert_eq!(next.status, InReview);
    assert!(!next.effects.contains(&Effect::ReaddressQuestions));
}

#[test]
fn a_task_that_was_final_already_readdresses_nothing_again() {
    assert!(!readdresses(
        &task(Completed),
        TaskEvent::MarkedDone(DoneBy::Merge {
            login: "ada".into()
        })
    ));
    assert!(!readdresses(&task(Failed), run_end(RunOutcome::Failed)));
    assert!(!readdresses(&task(Cancelled), run_end(RunOutcome::EndTurn)));
    assert!(!readdresses(
        &task(Completed),
        run_end(RunOutcome::Completed)
    ));
}

#[test]
fn a_task_that_is_not_final_readdresses_nothing() {
    for event in [
        TaskEvent::MessageQueued,
        TaskEvent::TurnEnded,
        run_end(RunOutcome::EndTurn),
        run_end(RunOutcome::Blocked),
    ] {
        assert!(!readdresses(&task(Running), event));
    }
}
