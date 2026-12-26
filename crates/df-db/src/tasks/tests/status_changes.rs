//! Tests of message effects on the task status and of marking a task done.

use super::*;
use crate::notify::Notifier;
use std::collections::HashMap;
use std::time::Duration;

#[tokio::test]
async fn a_message_clears_the_resume_time_and_count() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::RateLimited, "succeeded").await;
    sqlx::query(
        "UPDATE tasks SET resume_at = now() + interval '40 minutes', auto_resumes = 2 WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    queue_message(&pool, task.id, human(), text("go on"))
        .await
        .unwrap();

    let (status, resume_at, count): (String, Option<jiff_sqlx::Timestamp>, i32) =
        sqlx::query_as("SELECT status, resume_at, auto_resumes FROM tasks WHERE id = $1")
            .bind(task.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "queued");
    assert_eq!(resume_at, None);
    assert_eq!(count, 0);
}

/// A transaction that holds the run row and then wants the task row (`persist_batch`) must
/// not deadlock with `mark_task_done`: that waits for the run row before taking the task row.
#[tokio::test]
async fn mark_done_takes_the_run_lock_before_the_task_lock() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::Waiting, "awaiting_input").await;
    let mut other = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM runs WHERE task_id = $1 FOR UPDATE")
        .bind(task.id.as_uuid())
        .execute(&mut *other)
        .await
        .unwrap();
    let done = {
        let pool = pool.clone();
        let id = task.id;
        tokio::spawn(async move { mark_task_done(&pool, id, &HashMap::new(), true, human()).await })
    };
    df_test_postgres::wait_for_lock_wait(&pool).await;

    // Without the run lock first, `mark_task_done` now holds the task row and this deadlocks.
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(task.id.as_uuid())
        .execute(&mut *other)
        .await
        .unwrap();
    other.commit().await.unwrap();
    done.await.unwrap().unwrap();
    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Completed);
}

#[tokio::test]
async fn a_message_on_a_task_with_an_idle_run_makes_it_running() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::Waiting, "awaiting_input").await;
    queue_message(&pool, task.id, human(), text("again"))
        .await
        .unwrap();
    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Running);
}

#[tokio::test]
async fn a_message_on_a_task_whose_run_is_finalizing_makes_it_queued() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::Running, "finalizing").await;
    queue_message(&pool, task.id, human(), text("too late"))
        .await
        .unwrap();
    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Queued);
}

#[tokio::test]
async fn a_message_on_a_task_in_review_makes_it_queued() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::InReview, "succeeded").await;
    queue_message(&pool, task.id, human(), text("one more"))
        .await
        .unwrap();
    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Queued);
}

#[tokio::test]
async fn mark_done_allows_the_statuses_that_wait_for_a_human() {
    for status in [
        TaskStatus::Waiting,
        TaskStatus::InReview,
        TaskStatus::RateLimited,
        TaskStatus::LimitReached,
        TaskStatus::Failed,
    ] {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let task = task_with_run(&pool, status, "succeeded").await;
        mark_task_done(&pool, task.id, &HashMap::new(), true, human())
            .await
            .unwrap();
        assert_eq!(status_of(&pool, task.id).await, TaskStatus::Completed);
        assert_eq!(audit_count(&pool, "task.done").await, 1);
    }
}

#[tokio::test]
async fn mark_done_is_rejected_for_queued_running_and_completed_tasks() {
    for status in [
        TaskStatus::Queued,
        TaskStatus::Running,
        TaskStatus::Completed,
    ] {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let task = task_with_run(&pool, status, "running").await;
        let err = mark_task_done(&pool, task.id, &HashMap::new(), true, human()).await;
        assert!(matches!(err, Err(DbError::Conflict(_))), "{status}");
        assert_eq!(status_of(&pool, task.id).await, status);
        assert_eq!(audit_count(&pool, "task.done").await, 0);
    }
}

#[tokio::test]
async fn mark_done_finalizes_an_idle_run_and_a_later_message_queues_the_task() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::Waiting, "awaiting_input").await;
    let notifier = Notifier::start(&pool).await.unwrap();
    let mut events = notifier.subscribe();

    mark_task_done(&pool, task.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    let state: String = sqlx::query_scalar("SELECT state FROM runs WHERE task_id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(state, "finalizing");
    let mut seen = Vec::new();
    while seen.len() < 2 {
        seen.push(
            tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap(),
        );
    }
    assert!(
        seen.iter()
            .any(|n| matches!(n, Notification::RunChanged { .. }))
    );
    assert!(seen.contains(&Notification::TaskChanged { task_id: task.id }));

    // The run is going away: a message queued now is for the next run.
    queue_message(&pool, task.id, human(), text("one more"))
        .await
        .unwrap();
    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Queued);
}
