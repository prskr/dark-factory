//! The run end of a read-only subtask (`run-orchestration`, "Run end maps to task status" and "Run
//! end of a read-only subtask"; `task-delegation`, "Parent wakes when a child ends" and
//! "Read-only child completes once"), container-backed.

use std::collections::HashMap;

use df_core::{DependencyKind, QuestionSpec, TaskStatus};

use super::*;
use crate::requests::{Addressee, Raise, raise_question};
use crate::tasks::tests::{child_ended_messages, human, text};
use crate::{TaskPlacement, create_task_on, mark_task_done, queue_message};

/// A read-only subtask of a new base task, with `parent` as parent; its assignment prompt is
/// delivered and its run `running`.
struct Subtask {
    task: TaskRow,
    run: RunId,
}

async fn subtask_of(env: &Env, parent: Option<TaskId>) -> Subtask {
    let (base, _) = create_task_on(
        &env.pool,
        new_task_input(env.project_id, env.persona_id, "Implement"),
        TaskPlacement::default(),
    )
    .await
    .unwrap();
    let mut input = new_task_input(env.project_id, env.persona_id, "Look at it");
    input.parent_id = parent;
    let (task, _) = create_task_on(
        &env.pool,
        input,
        TaskPlacement {
            base_task: Some(base.key),
            read_only: true,
            ..TaskPlacement::default()
        },
    )
    .await
    .unwrap();
    deliver_all(&env.pool, task.id).await;
    let run = env.insert_run(task.id, 1, "running").await;
    set_status(&env.pool, task.id, "running").await;
    Subtask { task, run }
}

async fn set_status(pool: &PgPool, task: TaskId, status: &str) {
    sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
        .bind(task.as_uuid())
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
}

async fn dependent_on(env: &Env, subtask: &TaskRow, kind: DependencyKind) -> TaskRow {
    let mut input = new_task_input(env.project_id, env.persona_id, "Dependent");
    input.depends_on = vec![df_db::NewDependency {
        key: subtask.key.clone(),
        kind,
    }];
    let (task, _) = create_task(&env.pool, input).await.unwrap();
    assert_eq!(task.status, TaskStatus::AwaitingDependencies);
    task
}

async fn complete(env: &Env, run: RunId) {
    end_run(&env.pool, &end_with(run, RunOutcome::Completed), &config())
        .await
        .unwrap();
}

// Scenario "Read-only subtask completes".
#[tokio::test]
async fn a_completed_run_makes_a_read_only_subtask_done_without_pr_job_or_audit() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, None).await;

    complete(&env, sub.run).await;

    assert_eq!(status_of(&pool, sub.task.id).await, "completed");
    let firsts: (bool, bool) = sqlx::query_as(
        "SELECT first_completed_at IS NOT NULL, first_done_at IS NOT NULL FROM tasks WHERE id = $1",
    )
    .bind(sub.task.id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(firsts, (true, true));
    assert_eq!(pr_sync_jobs(&pool).await, []);
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'task.done'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audited, 0);
}

// Scenario "Dependents of both kinds start".
#[tokio::test]
async fn both_kinds_of_dependents_start_when_a_read_only_subtask_completes() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, None).await;
    let done = dependent_on(&env, &sub.task, DependencyKind::Done).await;
    let completion = dependent_on(&env, &sub.task, DependencyKind::Completion).await;

    complete(&env, sub.run).await;

    assert_eq!(status_of(&pool, done.id).await, "queued");
    assert_eq!(status_of(&pool, completion.id).await, "queued");
}

// Scenario "Queued instead of Done".
#[tokio::test]
async fn an_undelivered_message_queues_the_subtask_and_keeps_done_dependents_waiting() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, None).await;
    let done = dependent_on(&env, &sub.task, DependencyKind::Done).await;
    let completion = dependent_on(&env, &sub.task, DependencyKind::Completion).await;
    queue_message(&pool, sub.task.id, human(), text("one more thing"))
        .await
        .unwrap();

    complete(&env, sub.run).await;

    assert_eq!(status_of(&pool, sub.task.id).await, "queued");
    assert_eq!(status_of(&pool, done.id).await, "awaiting_dependencies");
    assert_eq!(status_of(&pool, completion.id).await, "queued");
}

// Scenario "Open approval closed".
#[tokio::test]
async fn a_completed_run_closes_the_open_requests_of_a_read_only_subtask() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, None).await;
    let actor = Principal::system("test");
    raise_question(
        &pool,
        Raise {
            task_id: sub.task.id,
            run_id: None,
            actor: &actor,
            blocking: false,
        },
        QuestionSpec::text_question("Which one?"),
        Addressee::Human,
    )
    .await
    .unwrap();

    complete(&env, sub.run).await;

    let reason: Option<String> =
        sqlx::query_scalar("SELECT close_reason FROM agent_requests WHERE task_id = $1")
            .bind(sub.task.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(reason.as_deref(), Some("task-completed"));
    assert_eq!(status_of(&pool, sub.task.id).await, "completed");
}

// Scenario "Turn ended without completion".
#[tokio::test]
async fn an_ended_turn_leaves_a_read_only_subtask_waiting() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, None).await;

    end_run(&pool, &end_with(sub.run, RunOutcome::EndTurn), &config())
        .await
        .unwrap();

    assert_eq!(status_of(&pool, sub.task.id).await, "waiting");
}

// Scenario "Read-only child done".
#[tokio::test]
async fn the_parent_gets_one_message_with_the_summary_and_no_pr_link() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, Some(env.task.id)).await;
    set_completion_summary(&pool, sub.run, "Two findings, see PR #12")
        .await
        .unwrap();

    complete(&env, sub.run).await;

    let messages = child_ended_messages(&pool, env.task.id).await;
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("completed"), "{messages:?}");
    assert!(
        messages[0].contains("Two findings, see PR #12"),
        "{messages:?}"
    );
    assert!(!messages[0].contains("PR: "), "{messages:?}");
}

// Scenario "Look again".
#[tokio::test]
async fn a_message_to_the_done_subtask_queues_it_and_its_next_completion_tells_the_parent_again() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, Some(env.task.id)).await;
    complete(&env, sub.run).await;

    queue_message(&pool, sub.task.id, human(), text("please look again"))
        .await
        .unwrap();
    assert_eq!(status_of(&pool, sub.task.id).await, "queued");
    let second = env.insert_run(sub.task.id, 2, "running").await;
    set_status(&pool, sub.task.id, "running").await;
    deliver_all(&pool, sub.task.id).await;
    complete(&env, second).await;

    assert_eq!(child_ended_messages(&pool, env.task.id).await.len(), 2);
    assert_eq!(status_of(&pool, sub.task.id).await, "completed");
}

// Scenario "Marked Done later".
#[tokio::test]
async fn marking_a_waiting_subtask_done_tells_the_parent_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, Some(env.task.id)).await;
    end_run(&pool, &end_with(sub.run, RunOutcome::EndTurn), &config())
        .await
        .unwrap();
    assert!(child_ended_messages(&pool, env.task.id).await.is_empty());

    mark_task_done(&pool, sub.task.id, &HashMap::new(), true, env.human())
        .await
        .unwrap();

    let messages = child_ended_messages(&pool, env.task.id).await;
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("is done"), "{messages:?}");
}

// Scenario "Parent already Done".
#[tokio::test]
async fn a_done_parent_is_not_woken_by_its_read_only_child() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, Some(env.task.id)).await;
    set_status(&pool, env.task.id, "completed").await;

    complete(&env, sub.run).await;

    assert!(child_ended_messages(&pool, env.task.id).await.is_empty());
    assert_eq!(status_of(&pool, env.task.id).await, "completed");
}

// Scenario "Child cancelled before its run ended".
#[tokio::test]
async fn a_completion_after_the_cancel_sends_no_completion_message() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let sub = subtask_of(&env, Some(env.task.id)).await;
    df_db::cancel_task(&pool, sub.task.id, env.human())
        .await
        .unwrap();

    complete(&env, sub.run).await;

    let messages = child_ended_messages(&pool, env.task.id).await;
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("was cancelled"), "{messages:?}");
    assert_eq!(status_of(&pool, sub.task.id).await, "cancelled");
}
