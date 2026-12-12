//! The idle deadline of a run: `runs.chatKeepAliveSeconds` for a chat, `runs.keepAliveSeconds`
//! for every other task (`read-only-workspace-emptydir` design D9).

use df_core::RunId;
use df_core::config::RunsConfig;

use super::tests::session_for;
use super::*;
use crate::testing::Env;

const MINUTE: Duration = Duration::from_secs(60);

/// An `awaiting_input` run of `task` whose turn ended just now.
async fn idle_run(env: &Env, task: df_core::TaskId) -> RunId {
    let run = env.insert_run(task, 1, "awaiting_input").await;
    sqlx::query(
        "INSERT INTO transcript_events (task_id, run_id, seq, occurred_at, kind, payload)
         VALUES ($1, $2, 1, now(), 'turn_ended', '{}')",
    )
    .bind(task.as_uuid())
    .bind(run.as_uuid())
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    run
}

/// How long until the session would release the idle run of `task`, with a keep-alive of 10
/// minutes for tasks and 30 for chats.
async fn wait_until_release(env: &mut Env, task: df_core::TaskId) -> Duration {
    env.ctx.orch.config = Arc::new(OrchestratorConfig {
        runs: RunsConfig {
            keep_alive_seconds: 600,
            chat_keep_alive_seconds: 1800,
            ..Default::default()
        },
        ..Default::default()
    });
    let run = idle_run(env, task).await;
    let (mut session, _rx) = session_for(env, run).await;
    session.refresh_idle().await.unwrap();
    session
        .idle_at
        .expect("an idle deadline")
        .saturating_duration_since(Instant::now())
}

#[tokio::test]
async fn a_chat_run_is_not_released_at_10_minutes_and_is_released_at_30() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    let chat = env.chat().await;

    let wait = wait_until_release(&mut env, chat.id).await;

    assert!(wait > 10 * MINUTE, "{wait:?}");
    assert!(wait <= 30 * MINUTE, "{wait:?}");
}

#[tokio::test]
async fn a_task_run_is_released_at_10_minutes() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    let task = env.task.id;

    let wait = wait_until_release(&mut env, task).await;

    assert!(wait > 9 * MINUTE, "{wait:?}");
    assert!(wait <= 10 * MINUTE, "{wait:?}");
}

#[tokio::test]
async fn a_chat_keep_alive_of_zero_releases_right_after_the_turn() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    let chat = env.chat().await;
    env.ctx.orch.config = Arc::new(OrchestratorConfig {
        runs: RunsConfig {
            chat_keep_alive_seconds: 0,
            ..Default::default()
        },
        ..Default::default()
    });
    let run = idle_run(&env, chat.id).await;
    let (mut session, _rx) = session_for(&env, run).await;

    session.refresh_idle().await.unwrap();

    let wait = session
        .idle_at
        .expect("an idle deadline")
        .saturating_duration_since(Instant::now());
    assert!(wait < Duration::from_secs(1), "{wait:?}");
}
