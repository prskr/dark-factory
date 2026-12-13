//! Tests of the shutdown drain: the teardown and the tool calls run next to the session and are
//! covered by it.

use super::tests::{msg, report, session_for, text_event};
use super::*;
use crate::testing::{Env, wait_until};
use df_core::testing::SandboxCall;

#[tokio::test]
async fn a_slow_teardown_does_not_hold_up_the_acks_after_the_run_report() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    let teardown_gate = env.provider.hold_teardowns();
    let within = Duration::from_secs(10);

    let ended = tokio::time::timeout(
        within,
        session.handle_batch(vec![msg(1, report(WireOutcome::EndTurn))]),
    )
    .await;
    assert!(
        ended
            .expect("the teardown must not block the session")
            .unwrap(),
        "the session ends only when the peer is gone"
    );
    let torn_down = |calls: Vec<SandboxCall>| {
        calls
            .iter()
            .any(|call| matches!(call, SandboxCall::Teardown(id) if *id == run_id))
    };
    wait_until("the teardown", || torn_down(env.provider.calls())).await;
    let next = tokio::time::timeout(within, session.handle_batch(vec![msg(2, text_event())])).await;
    next.expect("the next batch is read while the teardown waits")
        .unwrap();
    let acks: Vec<u64> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(Result::ok)
        .map(|control| control.ack)
        .collect();
    assert_eq!(acks.last(), Some(&2), "{acks:?}");

    // The drain covers the teardown: released, it finishes before the drain returns.
    teardown_gate.add_permits(1);
    session.drain().await;
    assert!(session.tasks.is_empty());
    assert_eq!(
        teardown_gate.available_permits(),
        0,
        "the teardown ran to its end"
    );
}

#[tokio::test]
async fn a_call_still_running_when_the_drain_ends_stores_an_interrupted_by_shutdown_error() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    sqlx::query("UPDATE tasks SET issue_number = 42 WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (mut session, _rx) = session_for(&env, run_id).await;
    let _never_released = env.forge.hold_issue_comments();
    let call = ToolCallRequest {
        call_id: uuid::Uuid::now_v7().to_string(),
        tool_name: "comment_on_issue".into(),
        arguments_json: r#"{"body":"hello"}"#.into(),
        attachment: Vec::new().into(),
    };
    session
        .handle_batch(vec![msg(1, agent_message::Body::ToolCallRequest(call))])
        .await
        .unwrap();
    wait_until("the forge call", || !env.forge.calls().is_empty()).await;

    session.drain_within(Duration::from_millis(100)).await;

    let stored: serde_json::Value =
        sqlx::query_scalar("SELECT result FROM tool_calls WHERE result IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        stored.to_string().contains("interrupted by shutdown"),
        "{stored}"
    );
    assert!(session.tasks.is_empty());
}

#[test]
fn the_session_drain_ends_before_the_server_aborts_sessions() {
    assert!(DRAIN_TIMEOUT + STORE_GRACE <= SESSION_DRAIN);
}
