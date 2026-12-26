//! Tests of the order of messages and the stop time.

use std::collections::HashMap;

use super::pr_sync::{pr_sync_jobs, task_with_pr};
use super::*;

/// Holds the task lock in an open transaction, starts `op` (its transaction starts now) and waits
/// until it blocks on that lock. Only then the message is queued and committed, so the message
/// is inserted after `op`'s transaction start but first in lock order.
async fn commit_a_message_while_blocked<F, Fut>(pool: &PgPool, task: TaskId, op: F)
where
    F: FnOnce(PgPool) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut message_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(task.as_uuid())
        .execute(&mut *message_tx)
        .await
        .unwrap();
    let blocked = tokio::spawn(op(pool.clone()));
    df_test_postgres::wait_for_lock_wait(pool).await;
    queue_message_tx(&mut message_tx, task, human(), text("waiting"), None)
        .await
        .unwrap();
    message_tx.commit().await.unwrap();
    blocked.await.unwrap();
}

async fn last_message_queued_at(pool: &PgPool, task: TaskId) -> Timestamp {
    sqlx::query_scalar::<_, jiff_sqlx::Timestamp>(
        "SELECT max(queued_at) FROM task_messages WHERE task_id = $1",
    )
    .bind(task.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap()
    .into()
}

async fn stop_requested_at(pool: &PgPool, task: TaskId) -> Timestamp {
    sqlx::query_scalar::<_, jiff_sqlx::Timestamp>(
        "SELECT stop_requested_at FROM runs WHERE task_id = $1",
    )
    .bind(task.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap()
    .into()
}

#[tokio::test]
async fn a_message_committed_before_the_stop_is_queued_before_the_stop_time() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::Running, "running").await;

    commit_a_message_while_blocked(&pool, task.id, |pool| async move {
        stop_run(&pool, task.id, human()).await.unwrap();
    })
    .await;

    assert!(last_message_queued_at(&pool, task.id).await < stop_requested_at(&pool, task.id).await);
}

#[tokio::test]
// Pins the ordinary direction; it also holds with `now()`, so it is no regression test.
async fn a_message_queued_after_the_stop_is_queued_after_the_stop_time() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_run(&pool, TaskStatus::Running, "running").await;
    stop_run(&pool, task.id, human()).await.unwrap();

    queue_message(&pool, task.id, human(), text("again"))
        .await
        .unwrap();

    assert!(last_message_queued_at(&pool, task.id).await > stop_requested_at(&pool, task.id).await);
}

#[tokio::test]
async fn a_message_after_mark_done_is_queued_after_the_ready_time() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_pr(&pool, TaskStatus::InReview, Some(12), false).await;
    // The message transaction starts before the completion and inserts after it. `ready` comes
    // from the DB clock; `Utc::now()` would differ only by clock skew, not testable here.
    let mut message_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1")
        .execute(&mut *message_tx)
        .await
        .unwrap();
    mark_task_done(&pool, task.id, &HashMap::new(), true, human())
        .await
        .unwrap();
    queue_message_tx(&mut message_tx, task.id, human(), text("later"), None)
        .await
        .unwrap();
    message_tx.commit().await.unwrap();

    let ready = pr_sync_jobs(&pool).await[0].ready.unwrap();
    assert!(ready < last_message_queued_at(&pool, task.id).await);
}
