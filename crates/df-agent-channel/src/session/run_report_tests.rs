//! What the control plane does with `RunReport.session_state` (`read-only-workspace-emptydir`
//! design D5, D6): stored, replaced, deleted or kept, only for a read-only workspace.

use df_core::harness::SESSION_STATE_MAX_BYTES;
use df_core::{RunId, TaskId};
use df_db::task_session_states::{StoredSessionState, for_assign, store};
use df_proto::agent::v1::SessionState;

use super::tests::{hello, msg, run_session};
use super::*;
use crate::testing::Env;

/// A chat with a finished run 1 and a `connecting` run 2 whose pod the provider resolves.
async fn chat_runs(env: &Env) -> (TaskId, RunId, RunId) {
    let chat = env.chat().await;
    let first = env.insert_run(chat.id, 1, "succeeded").await;
    let second = env.insert_run(chat.id, 2, "connecting").await;
    env.bind_pod(second);
    (chat.id, first, second)
}

async fn report(
    env: &Env,
    run: RunId,
    session_id: &str,
    session_state: Option<Vec<u8>>,
) -> Result<(), Status> {
    let body = agent_message::Body::RunReport(RunReport {
        outcome: WireOutcome::EndTurn as i32,
        harness_session_id: session_id.into(),
        session_state: session_state.map(|archive| SessionState {
            archive: archive.into(),
        }),
        ..RunReport::default()
    });
    run_session(env, run, vec![hello(), msg(1, body)]).await
}

/// The state the next run (3) of `task` would get.
async fn stored(env: &Env, task: TaskId) -> Option<StoredSessionState> {
    for_assign(&env.ctx.pool, task, 3).await.unwrap()
}

#[tokio::test]
async fn a_non_empty_archive_of_a_read_only_run_is_stored_with_its_session_id() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (task, _, run) = chat_runs(&env).await;

    report(&env, run, "session-1", Some(b"archive".to_vec()))
        .await
        .unwrap();

    let state = stored(&env, task).await.expect("a stored state");
    assert_eq!(state.harness_session_id, "session-1");
    assert_eq!(state.data, b"archive");
    assert_eq!(state.run_id, run);
}

#[tokio::test]
async fn a_new_archive_replaces_the_stored_state() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (task, first, run) = chat_runs(&env).await;
    store(&env.ctx.pool, task, first, "old", b"old")
        .await
        .unwrap();

    report(&env, run, "session-1", Some(b"new".to_vec()))
        .await
        .unwrap();

    let state = stored(&env, task).await.expect("a stored state");
    assert_eq!(
        (state.harness_session_id.as_str(), state.data.as_slice()),
        ("session-1", &b"new"[..])
    );
}

#[tokio::test]
async fn an_empty_archive_deletes_the_stored_state() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (task, first, run) = chat_runs(&env).await;
    store(&env.ctx.pool, task, first, "old", b"old")
        .await
        .unwrap();

    report(&env, run, "session-1", Some(Vec::new()))
        .await
        .unwrap();

    assert_eq!(stored(&env, task).await, None);
}

#[tokio::test]
async fn an_archive_above_the_limit_deletes_the_stored_state() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (task, first, run) = chat_runs(&env).await;
    store(&env.ctx.pool, task, first, "old", b"old")
        .await
        .unwrap();

    report(
        &env,
        run,
        "session-1",
        Some(vec![0; SESSION_STATE_MAX_BYTES + 1]),
    )
    .await
    .unwrap();

    assert_eq!(stored(&env, task).await, None);
}

#[tokio::test]
async fn an_archive_of_exactly_the_limit_is_stored() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (task, _, run) = chat_runs(&env).await;

    report(
        &env,
        run,
        "session-1",
        Some(vec![0; SESSION_STATE_MAX_BYTES]),
    )
    .await
    .unwrap();

    assert!(stored(&env, task).await.is_some());
}

#[tokio::test]
async fn an_unset_session_state_keeps_the_stored_one() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let (task, first, run) = chat_runs(&env).await;
    store(&env.ctx.pool, task, first, "old", b"old")
        .await
        .unwrap();

    report(&env, run, "", None).await.unwrap();

    let state = stored(&env, task).await.expect("the state stays");
    assert_eq!(
        (state.harness_session_id.as_str(), state.data.as_slice()),
        ("old", &b"old"[..])
    );
}

#[tokio::test]
async fn the_report_of_a_run_with_a_writable_workspace_never_touches_the_table() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run = env.running_run().await;

    report(&env, run, "session-1", Some(b"archive".to_vec()))
        .await
        .unwrap();

    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM task_session_states")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}
