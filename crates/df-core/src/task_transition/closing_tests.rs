//! Tests of the closing of a subtask whose parent task became Done (design D3, D5):
//! the pure [`closing`] rule and the effects of `DoneBy::Parent`.

use serde_json::json;

use super::*;
use crate::seams::PullRequestState;
use TaskStatus::*;

fn snapshot(status: TaskStatus) -> TaskSnapshot {
    TaskSnapshot {
        status,
        ..TaskSnapshot::new_task()
    }
}

fn apply(task: &TaskSnapshot, event: TaskEvent) -> Transition {
    transition(task, event).unwrap()
}

fn has(next: &Transition, effect: &Effect) -> bool {
    next.effects.contains(effect)
}

/// The pull request facts of a subtask at a closing (`task-tree`), each named by its spec
/// scenario: no pull request, a pending opening job, a recorded merge, and the forge's open,
/// merged, closed and no answer.
fn pr_cases() -> [(&'static str, ClosingPr); 7] {
    [
        (
            "Finished review / Pull request never opened",
            ClosingPr::NoPr,
        ),
        ("Pull request about to open", ClosingPr::Opening),
        ("Reopened after a recorded merge", ClosingPr::RecordedMerge),
        ("Forge gives no answer", ClosingPr::Forge(None)),
        (
            "Open pull request",
            ClosingPr::Forge(Some(PullRequestState::Open)),
        ),
        (
            "Merged without a webhook / Merged while the subtask runs",
            ClosingPr::Forge(Some(PullRequestState::Merged)),
        ),
        (
            "Closed without a merge / Attached pull request",
            ClosingPr::Forge(Some(PullRequestState::Closed)),
        ),
    ]
}

// Scenario "Already final subtasks": the final ones never change, whatever the pull request
// facts are.
#[test]
fn final_subtasks_stay_unchanged_whatever_the_pull_request() {
    for status in [Completed, Cancelled, Failed] {
        for (scenario, pr) in pr_cases() {
            assert_eq!(
                closing(status, pr),
                Closing::Unchanged,
                "Already final subtasks: {scenario} with {status:?}"
            );
        }
    }
}

// Scenarios "Pull request about to open", "Open pull request" and "Forge gives no answer":
// an opening job, an open pull request or no answer from the forge keeps every non-final
// subtask open.
#[test]
fn an_opening_open_or_unanswered_pull_request_stays_open() {
    let cases = [
        ("Pull request about to open", ClosingPr::Opening),
        (
            "Open pull request",
            ClosingPr::Forge(Some(PullRequestState::Open)),
        ),
        ("Forge gives no answer", ClosingPr::Forge(None)),
    ];
    for status in TaskStatus::ALL {
        let status = *status;
        if status.is_done() {
            continue;
        }
        for (scenario, pr) in cases {
            assert_eq!(
                closing(status, pr),
                Closing::StaysOpen,
                "{scenario} with {status:?}"
            );
        }
    }
}

// Scenarios "Merged without a webhook" and "Merged while the subtask runs".
#[test]
fn a_merged_pull_request_marks_every_non_final_subtask_done_and_records_the_merge() {
    for status in TaskStatus::ALL {
        let status = *status;
        if status.is_done() {
            continue;
        }
        assert_eq!(
            closing(status, ClosingPr::Forge(Some(PullRequestState::Merged))),
            Closing::Done { merged: true },
            "Merged without a webhook / Merged while the subtask runs with {status:?}"
        );
    }
}

// Scenarios "Closed without a merge" and "Attached pull request".
#[test]
fn a_closed_pull_request_cancels_every_non_final_subtask() {
    for status in TaskStatus::ALL {
        let status = *status;
        if status.is_done() {
            continue;
        }
        assert_eq!(
            closing(status, ClosingPr::Forge(Some(PullRequestState::Closed))),
            Closing::Cancelled,
            "Closed without a merge / Attached pull request with {status:?}"
        );
    }
}

// Scenarios "Finished review" and "Pull request never opened" (no pull request), and
// "Reopened after a recorded merge" (a recorded merge counts as no pull request).
#[test]
fn without_a_pull_request_only_an_in_review_subtask_becomes_done() {
    let cases = [
        (
            "Finished review / Pull request never opened",
            ClosingPr::NoPr,
        ),
        ("Reopened after a recorded merge", ClosingPr::RecordedMerge),
    ];
    for status in TaskStatus::ALL {
        let status = *status;
        if status.is_done() {
            continue;
        }
        for (scenario, pr) in cases {
            let expected = if status == InReview {
                Closing::Done { merged: false }
            } else {
                Closing::Cancelled
            };
            assert_eq!(closing(status, pr), expected, "{scenario} with {status:?}");
        }
    }
}

// The effects of `DoneBy::Parent` (design D5): the run is stopped, the audit entry names
// `via` instead of a login, the dependents are released and the parent is told; no
// `pr.sync` job is enqueued.
#[test]
fn a_subtask_closed_by_its_parent_has_the_effects_of_a_merge() {
    let task = TaskSnapshot {
        status: Running,
        active_run: ActiveRun::Connected,
        pr: PrState::Unmerged,
        has_parent: true,
        ..snapshot(Running)
    };
    let next = apply(
        &task,
        TaskEvent::MarkedDone(DoneBy::Parent {
            via: "DF-30".to_string(),
        }),
    );
    assert_eq!(next.status, Completed);
    assert!(has(&next, &Effect::StopRun(StopScope::ActiveOnly)));
    assert!(has(
        &next,
        &Effect::CloseRequests {
            reason: "task-completed"
        }
    ));
    assert!(has(
        &next,
        &Effect::Audit {
            action: "task.done",
            details: json!({ "old_status": Running, "via": "DF-30" }),
        }
    ));
    assert!(has(&next, &Effect::Publish(Notice::TaskChanged)));
    assert!(has(&next, &Effect::Publish(Notice::ParentTaskChanged)));
    assert!(has(&next, &Effect::RecordFirst(First::Done)));
    assert!(has(&next, &Effect::NotifyDependents));
    assert!(has(&next, &Effect::NotifyParent(ChildEnd::Done)));
    assert!(
        !next
            .effects
            .iter()
            .any(|e| matches!(e, Effect::EnqueuePrSync { .. })),
        "no pr.sync job: {:?}",
        next.effects
    );
}

// A task that is already `completed` or `cancelled` is unchanged, as for a merge
// (scenario "Already final subtasks").
#[test]
fn a_final_subtask_is_unchanged_when_its_parent_closes_it() {
    for status in [Completed, Cancelled] {
        let task = snapshot(status);
        let next = apply(
            &task,
            TaskEvent::MarkedDone(DoneBy::Parent {
                via: "DF-30".to_string(),
            }),
        );
        assert!(
            !next.changes(&task) && next.effects.is_empty(),
            "Already final subtasks: {status:?}"
        );
    }
}
