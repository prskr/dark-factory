//! Tests of the session state storage: overwrite, deletion and the rule of which state a run gets.

use df_core::{ProjectKey, RunId, TaskId, UserId};
use sqlx::PgPool;

use super::*;
use crate::chats::{NewChat, create_chat};
use crate::tasks::tests::{insert_run, seed_project_and_persona};

/// A chat with a read-only workspace and its first run (number 1).
async fn chat_with_a_run(pool: &PgPool) -> (TaskId, RunId) {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Grace").await.unwrap();
    let (chat, _) = create_chat(
        pool,
        NewChat {
            project_id,
            persona_id,
            author: df_core::Principal::human(UserId::new(), "Ada"),
            text: "Plan".into(),
        },
    )
    .await
    .unwrap();
    let run = insert_run(pool, chat.id).await;
    (chat.id, run)
}

async fn turn_started(pool: &PgPool, task: TaskId, run: RunId) {
    let event = df_proto::transcript::v1::Event {
        schema_version: 1,
        kind: Some(df_proto::transcript::v1::event::Kind::TurnStarted(
            df_proto::transcript::v1::TurnStarted::default(),
        )),
        ..Default::default()
    };
    crate::transcript::testing::store_event(pool, task, run, 1, event)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_stored_state_is_overwritten_by_the_next_one() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    let second = insert_run(&pool, task).await;

    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    store(&pool, task, second, "session-2", b"two!")
        .await
        .unwrap();

    let state = for_assign(&pool, task, 3).await.unwrap().expect("a state");
    assert_eq!(state.harness_session_id, "session-2");
    assert_eq!(state.data, b"two!");
    let (rows, size): (i64, i32) =
        sqlx::query_as("SELECT count(*), max(size_bytes) FROM task_session_states")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((rows, size), (1, 4));
}

#[tokio::test]
async fn a_deleted_state_is_gone_and_deleting_twice_is_harmless() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, run) = chat_with_a_run(&pool).await;
    store(&pool, task, run, "session-1", b"one").await.unwrap();

    delete(&pool, task).await.unwrap();
    delete(&pool, task).await.unwrap();

    assert!(for_assign(&pool, task, 2).await.unwrap().is_none());
}

#[tokio::test]
async fn a_later_run_without_a_started_turn_still_gets_the_state() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    // Run 2 failed before its first turn: no `turn_started` event.
    insert_run(&pool, task).await;

    let state = for_assign(&pool, task, 3).await.unwrap();

    assert_eq!(
        state.map(|s| s.harness_session_id).as_deref(),
        Some("session-1")
    );
}

#[tokio::test]
async fn a_later_run_with_a_started_turn_makes_the_state_stale() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    // Run 2 started a turn but its report was lost: the state misses that turn.
    let lost = insert_run(&pool, task).await;
    turn_started(&pool, task, lost).await;

    assert!(for_assign(&pool, task, 3).await.unwrap().is_none());
}

#[tokio::test]
async fn the_turns_of_the_run_that_asks_do_not_make_the_state_stale() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    store(&pool, task, first, "session-1", b"one")
        .await
        .unwrap();
    let current = insert_run(&pool, task).await;
    turn_started(&pool, task, current).await;

    // Run 2 asks again after a reconnect: the answer is the one of its first `Assign`.
    assert!(for_assign(&pool, task, 2).await.unwrap().is_some());
}

#[tokio::test]
async fn a_state_newer_than_the_started_turn_is_not_stale() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = chat_with_a_run(&pool).await;
    turn_started(&pool, task, first).await;
    let second = insert_run(&pool, task).await;
    store(&pool, task, second, "session-2", b"two")
        .await
        .unwrap();

    assert!(for_assign(&pool, task, 3).await.unwrap().is_some());
}
