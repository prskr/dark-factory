//! Tests of closing the subtasks of a task that became Done (`task-tree` "Closing subtasks with
//! their parent", "Closing a subtask with a pull request", "Reading pull request states"; design
//! D3, D5). Container-backed.

use std::collections::HashMap;
use std::time::Duration;

use df_core::run_transition::RunEnd;
use df_core::seams::PullRequestState;
use df_core::{DependencyKind, Principal, RunOutcome, TaskStatus};

use super::tree::{Env, env};
use super::*;
use super::{child_ended_messages, human, new_task, status_of, text};
use crate::run_events::RunEnv;
use crate::task_events::PrSyncJob;

async fn stored(env: &Env, task: &TaskRow) -> TaskStatus {
    status_of(&env.pool, task.id).await
}

/// Gives `task` a pull request number whose merge is not recorded.
async fn with_pr(env: &Env, task: &TaskRow, number: i64) {
    sqlx::query(
        "UPDATE tasks SET pr_number = $2, pr_url = 'https://forge/pr/' || $2 WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .bind(number)
    .execute(&env.pool)
    .await
    .unwrap();
}

/// Records the merge of `task`'s pull request.
async fn record_merge(env: &Env, task: &TaskRow) {
    sqlx::query("UPDATE tasks SET pr_merged_at = now() WHERE id = $1")
        .bind(task.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
}

/// A `running` run of the task.
async fn running_run(env: &Env, task: &TaskRow) -> RunId {
    let id = RunId::new();
    sqlx::query(
        "INSERT INTO runs (id, task_id, number, state, pod_ip) VALUES ($1, $2, 1, 'running', '10.0.0.1')",
    )
    .bind(id.as_uuid())
    .bind(task.id.as_uuid())
    .execute(&env.pool)
    .await
    .unwrap();
    id
}

async fn stop_requested(env: &Env, run: RunId) -> bool {
    sqlx::query_scalar("SELECT stop_requested_at IS NOT NULL FROM runs WHERE id = $1")
        .bind(run.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap()
}

/// The job that opens the draft pull request of `task`, pending (`done`: finished, `gave_up`:
/// given up).
async fn pr_open_job(env: &Env, task: &TaskRow, done: bool, gave_up: bool) {
    let payload = serde_json::to_value(PrSyncJob {
        task_id: task.id,
        run_id: None,
        open: true,
        ready: None,
    })
    .unwrap();
    sqlx::query(
        "INSERT INTO outbox (kind, payload, done_at, gave_up_at) VALUES ('pr.sync', $1, CASE WHEN $2 THEN now() END, CASE WHEN $3 THEN now() END)",
    )
    .bind(payload)
    .bind(done)
    .bind(gave_up)
    .execute(&env.pool)
    .await
    .unwrap();
}

/// Marks `root` done with the forge's `states` by pull request number (design D7, step 3: the
/// states were read before the transaction, the rows are read again under the locks), confirmed:
/// the closing happens by the current state without another question (design D8).
async fn mark_done_with_states(
    env: &Env,
    root: &TaskRow,
    states: &HashMap<u64, PullRequestState>,
    actor: &Principal,
) -> Result<(), DbError> {
    mark_task_done(&env.pool, root.id, states, true, actor.clone()).await
}

// Scenario "Finished review".
#[tokio::test]
async fn a_subtask_in_review_without_a_pull_request_becomes_completed_with_its_parent() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let review = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&review, TaskStatus::InReview).await;

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &review).await, TaskStatus::Completed);
}

// Scenario "Already final subtasks": final subtasks never change, however their pull request
// stands, and get no audit entry.
#[tokio::test]
async fn final_subtasks_are_left_alone_whatever_their_pull_request() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let completed = env.task(Some(root.id), None, None).await.unwrap();
    let failed = env.task(Some(root.id), None, None).await.unwrap();
    let cancelled = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&completed, TaskStatus::Completed).await;
    env.set_status(&failed, TaskStatus::Failed).await;
    env.set_status(&cancelled, TaskStatus::Cancelled).await;
    for (task, number) in [(&completed, 5_i64), (&failed, 6), (&cancelled, 7)] {
        with_pr(&env, task, number).await;
    }

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &completed).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &failed).await, TaskStatus::Failed);
    assert_eq!(stored(&env, &cancelled).await, TaskStatus::Cancelled);
    for task in [&completed, &failed, &cancelled] {
        let entries: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log WHERE resource_id = $1 AND action IN ('task.done', 'task.cancel')",
        )
        .bind(task.id.to_string())
        .fetch_one(&env.pool)
        .await
        .unwrap();
        assert_eq!(entries, 0, "{}", task.key);
    }
}

// Scenario "Board member marks done".
#[tokio::test]
async fn a_board_member_marks_a_task_done_and_its_open_subtask_is_cancelled() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let open = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&open, TaskStatus::Waiting).await;

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &open).await, TaskStatus::Cancelled);
}

// Scenario "Open pull request".
#[tokio::test]
async fn a_subtask_with_an_open_pull_request_stays_open_and_its_run_goes_on() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::Running).await;
    with_pr(&env, &subtask, 5).await;
    let run = running_run(&env, &subtask).await;
    let states = HashMap::from([(5, PullRequestState::Open)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &subtask).await, TaskStatus::Running);
    assert!(!stop_requested(&env, run).await);
}

// Scenario "Merged without a webhook": the forge's answer completes the subtask and records the
// merge; a later merge webhook for the pull request changes nothing.
#[tokio::test]
async fn a_merged_pull_request_completes_the_subtask_and_records_the_merge() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::InReview).await;
    with_pr(&env, &subtask, 5).await;
    let states = HashMap::from([(5, PullRequestState::Merged)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::Completed);
    let merged: bool =
        sqlx::query_scalar("SELECT pr_merged_at IS NOT NULL FROM tasks WHERE id = $1")
            .bind(subtask.id.as_uuid())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert!(merged);
    let mut tx = env.pool.begin().await.unwrap();
    let applied = complete_on_merge_tx(&mut tx, subtask.id, "alice", &HashMap::new())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(!applied, "a later merge webhook changes nothing");
}

// Scenario "Merged while the subtask runs".
#[tokio::test]
async fn a_merged_pull_request_completes_a_running_subtask_and_stops_its_run() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::Running).await;
    with_pr(&env, &subtask, 5).await;
    let run = running_run(&env, &subtask).await;
    let states = HashMap::from([(5, PullRequestState::Merged)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::Completed);
    assert!(stop_requested(&env, run).await);
}

// Scenario "Closed without a merge": cancelled, and a `done` dependency on it stays unsatisfied.
#[tokio::test]
async fn a_closed_pull_request_cancels_the_subtask_and_its_done_dependent_keeps_waiting() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::InReview).await;
    with_pr(&env, &subtask, 5).await;
    let mut input = new_task(env.project, env.persona, Some("Dependent"));
    input.depends_on = vec![NewDependency {
        key: subtask.key.clone(),
        kind: DependencyKind::Done,
    }];
    let (dependent, _) = create_task(&env.pool, input).await.unwrap();
    assert_eq!(dependent.status, TaskStatus::AwaitingDependencies);
    let states = HashMap::from([(5, PullRequestState::Closed)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::Cancelled);
    assert_eq!(
        stored(&env, &dependent).await,
        TaskStatus::AwaitingDependencies
    );
}

// Scenario "Attached pull request": the same rules apply, no exception.
#[tokio::test]
async fn an_attached_pull_request_closed_by_its_author_cancels_the_subtask() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let mut input = new_task(env.project, env.persona, Some("Attached"));
    input.parent_id = Some(root.id);
    let (subtask, _) = create_task_on(
        &env.pool,
        input,
        TaskPlacement {
            branch: Some(ExistingBranch::parse("renovate/serde-1.x", "main").unwrap()),
            attached_pr: Some(AttachedPr {
                number: 40,
                url: "https://forge/pr/40".into(),
                base: "main".into(),
            }),
            ..TaskPlacement::default()
        },
    )
    .await
    .unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::InReview).await;
    let states = HashMap::from([(40, PullRequestState::Closed)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::Cancelled);
}

// Scenario "Pull request about to open": a pending job that opens the pull request counts as an
// open pull request.
#[tokio::test]
async fn a_subtask_whose_pull_request_job_is_pending_stays_open() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::InReview).await;
    pr_open_job(&env, &subtask, false, false).await;

    mark_done_with_states(&env, &root, &HashMap::new(), &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::InReview);
}

// Scenario "Pull request never opened": the job gave up, so no pull request counts and an
// `in_review` subtask without one becomes Done.
#[tokio::test]
async fn a_subtask_whose_pull_request_job_gave_up_becomes_completed() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::InReview).await;
    pr_open_job(&env, &subtask, false, true).await;

    mark_done_with_states(&env, &root, &HashMap::new(), &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::Completed);
}

// Scenario "Reopened after a recorded merge": a recorded merge counts as no pull request.
#[tokio::test]
async fn a_subtask_reopened_after_a_recorded_merge_is_cancelled() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::Running).await;
    with_pr(&env, &subtask, 5).await;
    record_merge(&env, &subtask).await;
    let states = HashMap::from([(5, PullRequestState::Open)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::Cancelled);
}

// Scenario "Slow forge" (the result): an answered pull request is closed by its answer, an
// unanswered one stays open.
#[tokio::test]
async fn an_unanswered_pull_request_keeps_its_subtask_open_while_an_answered_one_is_closed() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let merged = env.task(Some(root.id), None, None).await.unwrap();
    let unanswered = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&merged, TaskStatus::InReview).await;
    with_pr(&env, &merged, 5).await;
    env.set_status(&unanswered, TaskStatus::InReview).await;
    with_pr(&env, &unanswered, 6).await;
    let states = HashMap::from([(5, PullRequestState::Merged)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &merged).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &unanswered).await, TaskStatus::InReview);
}

// Scenario "Pull request appears in between": a pull request recorded after the states were read
// has no answer and stays open.
#[tokio::test]
async fn a_pull_request_recorded_after_the_states_were_read_stays_open() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::InReview).await;
    with_pr(&env, &subtask, 5).await;

    mark_done_with_states(&env, &root, &HashMap::new(), &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::InReview);
}

// Scenario "Subtask finishes in between": the statuses are read again under the locks and win
// over the forge's answer; what lies below the finished subtask is closed.
#[tokio::test]
async fn a_subtask_finished_after_the_forge_answered_stays_done_and_its_subtask_is_closed() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let finished = env.task(Some(root.id), None, None).await.unwrap();
    let below = env.task(Some(finished.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&finished, TaskStatus::Completed).await;
    with_pr(&env, &finished, 5).await;
    env.set_status(&below, TaskStatus::Running).await;
    let states = HashMap::from([(5, PullRequestState::Open)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &finished).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &below).await, TaskStatus::Cancelled);
}

// Scenario "Below a subtask that becomes done": the walk goes on below a subtask that becomes
// Done.
#[tokio::test]
async fn a_subtask_below_one_that_becomes_done_is_closed_too() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let review = env.task(Some(root.id), None, None).await.unwrap();
    let below = env.task(Some(review.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&review, TaskStatus::InReview).await;
    env.set_status(&below, TaskStatus::Waiting).await;

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &review).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &below).await, TaskStatus::Cancelled);
}

// Scenario "Pull request below a cancelled subtask": the walk goes on below a cancelled subtask;
// the subtask below follows its own pull request.
#[tokio::test]
async fn a_subtask_below_a_cancelled_one_follows_its_own_pull_request() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let middle = env.task(Some(root.id), None, None).await.unwrap();
    let below = env.task(Some(middle.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&middle, TaskStatus::Waiting).await;
    env.set_status(&below, TaskStatus::InReview).await;
    with_pr(&env, &below, 5).await;
    let states = HashMap::from([(5, PullRequestState::Open)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &middle).await, TaskStatus::Cancelled);
    assert_eq!(stored(&env, &below).await, TaskStatus::InReview);
}

// Scenario "Below a subtask that stays open".
#[tokio::test]
async fn a_subtask_below_one_that_stays_open_keeps_its_status() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let open = env.task(Some(root.id), None, None).await.unwrap();
    let below = env.task(Some(open.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&open, TaskStatus::InReview).await;
    with_pr(&env, &open, 5).await;
    env.set_status(&below, TaskStatus::Running).await;
    let states = HashMap::from([(5, PullRequestState::Open)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &open).await, TaskStatus::InReview);
    assert_eq!(stored(&env, &below).await, TaskStatus::Running);
}

// Scenario "Below a subtask that stays open", with a `completed` task between the two: the walk
// stays blocked through the final task in between.
#[tokio::test]
async fn a_subtask_below_one_that_stays_open_keeps_its_status_through_a_final_task_in_between() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let open = env.task(Some(root.id), None, None).await.unwrap();
    let finished = env.task(Some(open.id), None, None).await.unwrap();
    let below = env.task(Some(finished.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&open, TaskStatus::InReview).await;
    with_pr(&env, &open, 5).await;
    env.set_status(&finished, TaskStatus::Completed).await;
    env.set_status(&below, TaskStatus::Running).await;
    let states = HashMap::from([(5, PullRequestState::Open)]);

    mark_done_with_states(&env, &root, &states, &human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &open).await, TaskStatus::InReview);
    assert_eq!(stored(&env, &finished).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &below).await, TaskStatus::Running);
}

// Scenario "Below a subtask that was done before": the walk goes on below a final subtask.
#[tokio::test]
async fn a_subtask_below_one_that_was_done_before_is_closed() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let done = env.task(Some(root.id), None, None).await.unwrap();
    let below = env.task(Some(done.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&done, TaskStatus::Completed).await;
    env.set_status(&below, TaskStatus::Running).await;

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &done).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &below).await, TaskStatus::Cancelled);
}

// Scenario "Audit entries": the closed subtasks are audited with the board member and the key of
// the task that became Done.
#[tokio::test]
async fn the_closed_subtasks_are_audited_with_the_actor_and_the_parent_key() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let review = env.task(Some(root.id), None, None).await.unwrap();
    let waiting = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&review, TaskStatus::InReview).await;
    env.set_status(&waiting, TaskStatus::Waiting).await;
    let actor = human();

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, actor.clone())
        .await
        .unwrap();

    let entry = |action: &str, task: &TaskRow| {
        let (pool, action, id) = (env.pool.clone(), action.to_string(), task.id.to_string());
        async move {
            sqlx::query_as::<_, (serde_json::Value, serde_json::Value)>(
                "SELECT actor, details FROM audit_log WHERE action = $1 AND resource_id = $2",
            )
            .bind(action)
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let (actor_json, details) = entry("task.done", &review).await;
    assert_eq!(actor_json, serde_json::to_value(&actor).unwrap());
    assert_eq!(details["via"], root.key.to_string());
    let (actor_json, details) = entry("task.cancel", &waiting).await;
    assert_eq!(actor_json, serde_json::to_value(&actor).unwrap());
    assert_eq!(details["via"], root.key.to_string());
}

// Scenario "Waiting sibling": a subtask that awaits a sibling closed with its parent is
// cancelled in the same transaction; its audit entry shows the true old status and no run
// starts.
#[tokio::test]
async fn a_waiting_sibling_is_cancelled_with_its_old_status_and_never_runs() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let review = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&review, TaskStatus::InReview).await;
    let mut input = new_task(env.project, env.persona, Some("Sibling"));
    input.parent_id = Some(root.id);
    input.depends_on = vec![NewDependency {
        key: review.key.clone(),
        kind: DependencyKind::Done,
    }];
    let (sibling, _) = create_task(&env.pool, input).await.unwrap();
    assert_eq!(sibling.status, TaskStatus::AwaitingDependencies);

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &review).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &sibling).await, TaskStatus::Cancelled);
    let old_status: String = sqlx::query_scalar(
        "SELECT details ->> 'old_status' FROM audit_log
         WHERE action = 'task.cancel' AND resource_id = $1",
    )
    .bind(sibling.id.to_string())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(old_status, "awaiting_dependencies");
    let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM runs WHERE task_id = $1")
        .bind(sibling.id.as_uuid())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(runs, 0);
}

// Scenarios "Dependent outside the tree" and "Target closed with its parent": a subtask that
// becomes Done with its parent satisfies a `done` dependency outside the tree.
#[tokio::test]
async fn a_done_dependency_on_a_subtask_closed_with_its_parent_is_satisfied() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let review = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&review, TaskStatus::InReview).await;
    let mut input = new_task(env.project, env.persona, Some("Dependent"));
    input.depends_on = vec![NewDependency {
        key: review.key.clone(),
        kind: DependencyKind::Done,
    }];
    let (dependent, _) = create_task(&env.pool, input).await.unwrap();
    assert_eq!(dependent.status, TaskStatus::AwaitingDependencies);

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &review).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &dependent).await, TaskStatus::Queued);
}

// Scenario "Wake-ups": only the parent of the task that became Done is woken; no task inside the
// closed tree gets a child-ended message.
#[tokio::test]
async fn only_the_parent_of_the_task_that_became_done_is_woken() {
    let env = env().await;
    let grandparent = env.task(None, None, None).await.unwrap();
    let root = env.task(Some(grandparent.id), None, None).await.unwrap();
    let first = env.task(Some(root.id), None, None).await.unwrap();
    let second = env.task(Some(root.id), None, None).await.unwrap();
    let third = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&grandparent, TaskStatus::Waiting).await;
    env.set_status(&root, TaskStatus::Waiting).await;
    for task in [&first, &second, &third] {
        env.set_status(task, TaskStatus::Waiting).await;
    }

    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    let woken = child_ended_messages(&env.pool, grandparent.id).await;
    assert_eq!(woken.len(), 1, "{woken:?}");
    assert!(
        woken[0].contains(&root.key.to_string()) && woken[0].contains("is done"),
        "{}",
        woken[0]
    );
    assert!(child_ended_messages(&env.pool, root.id).await.is_empty());
    for task in [&first, &second, &third] {
        assert!(
            child_ended_messages(&env.pool, task.id).await.is_empty(),
            "{}",
            task.key
        );
    }
}

// Scenario "Rejected with open subtasks" (`task-management`): a task that cannot be marked done
// is rejected and its subtasks stay.
#[tokio::test]
async fn a_running_task_cannot_be_marked_done_and_its_subtask_stays() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Running).await;
    env.set_status(&subtask, TaskStatus::Waiting).await;

    let err = mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap_err();

    assert!(matches!(err, DbError::Conflict(_)), "{err:?}");
    assert_eq!(stored(&env, &root).await, TaskStatus::Running);
    assert_eq!(stored(&env, &subtask).await, TaskStatus::Waiting);
}

// Scenario "Read-only subtask completes": a Completion that makes a read-only subtask Done does
// not close its subtasks.
#[tokio::test]
async fn a_read_only_subtask_completing_leaves_its_own_subtask_open() {
    let env = env().await;
    let base = env.task(None, None, None).await.unwrap();
    let parent = env.task(None, None, None).await.unwrap();
    let mut input = new_task(env.project, env.persona, Some("Review"));
    input.parent_id = Some(parent.id);
    let (review, _) = create_task_on(
        &env.pool,
        input,
        TaskPlacement {
            base_task: Some(base.key.clone()),
            read_only: true,
            ..TaskPlacement::default()
        },
    )
    .await
    .unwrap();
    let below = env.task(Some(review.id), None, None).await.unwrap();
    env.set_status(&below, TaskStatus::InReview).await;
    let run = running_run(&env, &review).await;
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(review.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    let end = RunEnd::failure(run, RunOutcome::Completed, "");
    crate::runs::end_run(&env.pool, &end, &RunEnv::none())
        .await
        .unwrap();

    assert_eq!(stored(&env, &review).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &below).await, TaskStatus::InReview);
}

// Scenario "Chat archived": archiving a chat does not close its subtasks.
#[tokio::test]
async fn archiving_a_chat_leaves_its_running_subtask_alone() {
    let env = env().await;
    let chat = crate::chats::create_chat(
        &env.pool,
        crate::chats::NewChat {
            project_id: env.project,
            persona_id: env.persona,
            author: human(),
            text: "Hello".into(),
        },
    )
    .await
    .unwrap()
    .0;
    env.set_status(&chat, TaskStatus::Waiting).await;
    let subtask = env.task(Some(chat.id), None, None).await.unwrap();
    env.set_status(&subtask, TaskStatus::Running).await;
    running_run(&env, &subtask).await;

    crate::chats::archive_chat(&env.pool, chat.id, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &subtask).await, TaskStatus::Running);
}

// Scenario "Parent reopened": a message that reopens the task does not reopen the subtasks
// closed with it.
#[tokio::test]
async fn reopening_the_parent_does_not_reopen_its_closed_subtask() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&subtask, TaskStatus::Waiting).await;
    mark_task_done(&env.pool, root.id, &HashMap::new(), true, human())
        .await
        .unwrap();
    assert_eq!(stored(&env, &subtask).await, TaskStatus::Cancelled);

    queue_message(&env.pool, root.id, human(), text("reopen"))
        .await
        .unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Queued);
    assert_eq!(stored(&env, &subtask).await, TaskStatus::Cancelled);
}

// Scenario "Unfinished subtasks" (`task-tree`): a merge closes every unfinished subtask without
// a pull request, whatever its status, and stops the active run of the running one.
#[tokio::test]
async fn a_merge_cancels_every_unfinished_subtask_without_a_pull_request() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    env.set_status(&root, TaskStatus::InReview).await;
    with_pr(&env, &root, 12).await;
    let statuses = [
        TaskStatus::Running,
        TaskStatus::Queued,
        TaskStatus::Waiting,
        TaskStatus::Blocked,
        TaskStatus::AwaitingDependencies,
        TaskStatus::RateLimited,
        TaskStatus::LimitReached,
    ];
    let mut subtasks = Vec::new();
    for status in statuses {
        let subtask = env.task(Some(root.id), None, None).await.unwrap();
        env.set_status(&subtask, status).await;
        subtasks.push(subtask);
    }
    let run = running_run(&env, &subtasks[0]).await;

    let mut tx = env.pool.begin().await.unwrap();
    let applied = complete_on_merge_tx(&mut tx, root.id, "alice", &HashMap::new())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(applied);
    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    for subtask in &subtasks {
        assert_eq!(
            stored(&env, subtask).await,
            TaskStatus::Cancelled,
            "{}",
            subtask.key
        );
    }
    assert!(stop_requested(&env, run).await);
}

// Scenario "Merge on a cancelled task" (`task-tree`) and "Merged after cancel"
// (`task-management`): the cancelled task stays cancelled, its reopened subtask keeps running,
// and the merge time is remembered.
#[tokio::test]
async fn a_merge_on_a_cancelled_task_closes_nothing_and_remembers_the_merge() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Cancelled).await;
    with_pr(&env, &root, 12).await;
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&subtask, TaskStatus::Running).await;
    let run = running_run(&env, &subtask).await;

    let mut tx = env.pool.begin().await.unwrap();
    let applied = complete_on_merge_tx(&mut tx, root.id, "alice", &HashMap::new())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(applied);
    assert_eq!(stored(&env, &root).await, TaskStatus::Cancelled);
    assert_eq!(stored(&env, &subtask).await, TaskStatus::Running);
    assert!(!stop_requested(&env, run).await);
    let merged: bool =
        sqlx::query_scalar("SELECT pr_merged_at IS NOT NULL FROM tasks WHERE id = $1")
            .bind(root.id.as_uuid())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert!(merged, "the merge time is remembered");
}

// Scenario "Merged with an unfinished subtask" (`task-management`): the merged task is
// completed, its running subtask without a pull request is cancelled, and the subtask's audit
// entry names the merge reason and the key of the task that became Done.
#[tokio::test]
async fn a_merge_completes_the_task_and_cancels_its_running_subtask_with_the_merge_reason() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    env.set_status(&root, TaskStatus::InReview).await;
    with_pr(&env, &root, 12).await;
    let subtask = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&subtask, TaskStatus::Running).await;
    let run = running_run(&env, &subtask).await;

    let mut tx = env.pool.begin().await.unwrap();
    complete_on_merge_tx(&mut tx, root.id, "alice", &HashMap::new())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &subtask).await, TaskStatus::Cancelled);
    assert!(stop_requested(&env, run).await);
    let (actor, details): (serde_json::Value, serde_json::Value) = sqlx::query_as(
        "SELECT actor, details FROM audit_log WHERE action = 'task.cancel' AND resource_id = $1",
    )
    .bind(subtask.id.to_string())
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(actor["reason"], "pr.merged");
    assert_eq!(details["via"], root.key.to_string());
}

// A run end of a descendant races with the "Mark done" of the root: the closing locks the run
// rows of the whole subtree before any task row (design D7), so the run end's next locks — the
// descendant's task row and its parent's — are free while the closing waits for the run row.
#[tokio::test]
async fn a_run_end_of_a_descendant_and_a_mark_done_of_the_root_do_not_deadlock() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let child = env.task(Some(root.id), None, None).await.unwrap();
    let grandchild = env.task(Some(child.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&grandchild, TaskStatus::Running).await;
    running_run(&env, &grandchild).await;
    let mut holder = env.pool.begin().await.unwrap();
    // The run end holds the descendant's run row and wants its task row, then its parent's.
    sqlx::query("SELECT id FROM runs WHERE task_id = $1 FOR UPDATE")
        .bind(grandchild.id.as_uuid())
        .fetch_all(&mut *holder)
        .await
        .unwrap();

    let states = HashMap::new();
    let marking = mark_task_done(&env.pool, root.id, &states, true, human());
    let holding = async {
        df_test_postgres::wait_for_lock_wait(&env.pool).await;
        sqlx::query("SELECT id FROM tasks WHERE id = $1 FOR UPDATE")
            .bind(grandchild.id.as_uuid())
            .fetch_one(&mut *holder)
            .await?;
        sqlx::query("SELECT id FROM tasks WHERE id = $1 FOR UPDATE")
            .bind(child.id.as_uuid())
            .fetch_one(&mut *holder)
            .await?;
        holder.commit().await
    };
    let (marked, held) = tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(marking, holding)
    })
    .await
    .expect("no deadlock");

    held.unwrap();
    marked.unwrap();
    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &grandchild).await, TaskStatus::Cancelled);
}

/// A mixed tree for the confirmation of "Mark done" (design D8): an unfinished subtask without a
/// pull request, one whose pull request was closed without a merge, one with an open pull request
/// and one whose pull request the forge did not answer.
async fn mixed_tree(env: &Env) -> (TaskRow, TaskRow, TaskRow, TaskRow, TaskRow) {
    let root = env.task(None, None, None).await.unwrap();
    let unfinished = env.task(Some(root.id), None, None).await.unwrap();
    let closed_pr = env.task(Some(root.id), None, None).await.unwrap();
    let open_pr = env.task(Some(root.id), None, None).await.unwrap();
    let unknown_pr = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&unfinished, TaskStatus::Running).await;
    env.set_status(&closed_pr, TaskStatus::InReview).await;
    env.set_status(&open_pr, TaskStatus::InReview).await;
    env.set_status(&unknown_pr, TaskStatus::InReview).await;
    with_pr(env, &closed_pr, 5).await;
    with_pr(env, &open_pr, 6).await;
    with_pr(env, &unknown_pr, 7).await;
    (root, unfinished, closed_pr, open_pr, unknown_pr)
}

// Design D8: without `confirmed` nothing is written, and the lists of `ConfirmClosing` are what
// the closing does for the mixed tree — the cancelled ones with their reason, the unanswered one.
#[tokio::test]
async fn mark_done_without_confirmation_writes_nothing_and_lists_the_closing() {
    let env = env().await;
    let (root, unfinished, closed_pr, open_pr, unknown_pr) = mixed_tree(&env).await;
    let states = HashMap::from([(5, PullRequestState::Closed), (6, PullRequestState::Open)]);

    let err = mark_task_done(&env.pool, root.id, &states, false, human())
        .await
        .unwrap_err();

    let DbError::ConfirmClosing { cancelled, unknown } = err else {
        panic!("expected ConfirmClosing, got {err:?}");
    };
    assert_eq!(
        cancelled,
        [
            ClosingCancel {
                key: unfinished.key.clone(),
                reason: ClosingCancelReason::Unfinished,
            },
            ClosingCancel {
                key: closed_pr.key.clone(),
                reason: ClosingCancelReason::PrClosedWithoutMerge,
            },
        ]
    );
    assert_eq!(unknown.len(), 1, "{unknown:?}");
    assert_eq!(unknown[0], unknown_pr.key);

    // Nothing is written: no status changed and no audit entry exists.
    assert_eq!(stored(&env, &root).await, TaskStatus::Waiting);
    assert_eq!(stored(&env, &unfinished).await, TaskStatus::Running);
    assert_eq!(stored(&env, &closed_pr).await, TaskStatus::InReview);
    assert_eq!(stored(&env, &open_pr).await, TaskStatus::InReview);
    assert_eq!(stored(&env, &unknown_pr).await, TaskStatus::InReview);
    let entries: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(entries, 0);
}

// Design D8: with `confirmed` the current state decides and no second question is asked: the
// cancelled ones of the lists are cancelled, the rest stays as it is.
#[tokio::test]
async fn mark_done_with_confirmation_closes_by_the_current_state() {
    let env = env().await;
    let (root, unfinished, closed_pr, open_pr, unknown_pr) = mixed_tree(&env).await;
    let states = HashMap::from([(5, PullRequestState::Closed), (6, PullRequestState::Open)]);

    mark_task_done(&env.pool, root.id, &states, true, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &unfinished).await, TaskStatus::Cancelled);
    assert_eq!(stored(&env, &closed_pr).await, TaskStatus::Cancelled);
    assert_eq!(stored(&env, &open_pr).await, TaskStatus::InReview);
    assert_eq!(stored(&env, &unknown_pr).await, TaskStatus::InReview);
}

// Design D8: when nothing would be cancelled and no state is unknown, "Mark done" works without
// a confirmation, also without `confirmed`.
#[tokio::test]
async fn mark_done_without_confirmation_marks_done_when_nothing_would_be_closed() {
    let env = env().await;
    let root = env.task(None, None, None).await.unwrap();
    let review = env.task(Some(root.id), None, None).await.unwrap();
    env.set_status(&root, TaskStatus::Waiting).await;
    env.set_status(&review, TaskStatus::InReview).await;

    mark_task_done(&env.pool, root.id, &HashMap::new(), false, human())
        .await
        .unwrap();

    assert_eq!(stored(&env, &root).await, TaskStatus::Completed);
    assert_eq!(stored(&env, &review).await, TaskStatus::Completed);
}
