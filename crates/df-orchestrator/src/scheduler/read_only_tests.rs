//! Read-only subtasks run in task slots (`run-orchestration` "Read-only subtasks run in task
//! slots"). They are pinning tests: they fail if the slot follows the read-only property instead
//! of the kind.

use super::*;
use crate::testing::Env;
use df_core::config::RunsConfig;
use df_core::{TaskId, TaskStatus};
use sqlx::PgPool;

async fn tick(scheduler: &Scheduler) {
    let mut provisions = JoinSet::new();
    scheduler
        .tick(&mut provisions, Timestamp::now())
        .await
        .unwrap();
    while provisions.join_next().await.is_some() {}
}

async fn set_status(pool: &PgPool, task: TaskId, status: &str) {
    sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
        .bind(task.as_uuid())
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
}

async fn runs_of(pool: &PgPool, task: TaskId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM runs WHERE task_id = $1")
        .bind(task.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

fn with_slots(env: &mut Env, max_concurrent: u32, max_concurrent_chats: u32) {
    env.ctx.config = Arc::new(crate::OrchestratorConfig {
        runs: RunsConfig {
            max_concurrent,
            max_concurrent_chats,
            ..RunsConfig::default()
        },
        ..crate::OrchestratorConfig::default()
    });
}

// Scenario "Chat slots full".
#[tokio::test]
async fn a_read_only_subtask_starts_in_a_free_task_slot_while_the_chat_slots_are_full() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    with_slots(&mut env, 1, 1);
    set_status(&pool, env.task.id, "waiting").await;
    let chat = env.chat().await;
    set_status(&pool, chat.id, "running").await;
    env.insert_run(chat.id, 1, "running").await;
    let subtask = env.read_only_subtask(&env.task, &env.task).await;

    tick(&Scheduler::new(env.ctx.clone())).await;

    assert_eq!(runs_of(&pool, subtask.id).await, 1);
}

// Scenario "Task slots full".
#[tokio::test]
async fn a_read_only_subtask_waits_while_the_task_slots_are_full_although_a_chat_slot_is_free() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    with_slots(&mut env, 1, 1);
    set_status(&pool, env.task.id, "running").await;
    env.insert_run(env.task.id, 1, "running").await;
    let subtask = env.read_only_subtask(&env.task, &env.task).await;

    tick(&Scheduler::new(env.ctx.clone())).await;

    assert_eq!(runs_of(&pool, subtask.id).await, 0);
    let stored = df_db::get_task(&pool, subtask.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Queued);
}
