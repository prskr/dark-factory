//! `Assign` of a run with a read-only workspace (`read-only-workspace-emptydir`).

use super::skills::acp;
use super::*;

async fn context(env: &Env, task: TaskId, number: i64) -> RunContext {
    let run_id = env.insert_run(task, number, "connecting").await;
    let run = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    load_run_context(&env.ctx.pool, run).await.unwrap()
}

/// Gives `task` a first run that reported `session` and a stored session state, and returns the
/// context of its second run.
async fn second_run_after_a_reported_session(env: &Env, task: TaskId, session: &str) -> RunContext {
    let first = env.insert_run(task, 1, "succeeded").await;
    sqlx::query("UPDATE runs SET harness_session_id = $2 WHERE id = $1")
        .bind(first.as_uuid())
        .bind(session)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET harness_session_id = $2 WHERE id = $1")
        .bind(task.as_uuid())
        .bind(session)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    df_db::task_session_states::store(&env.ctx.pool, task, first, session, b"archive")
        .await
        .unwrap();
    context(env, task, 2).await
}

fn continuation_of(assign: Assign) -> Continuation {
    assign.continuation.expect("a continuation")
}

#[tokio::test]
async fn a_read_only_run_gets_the_stored_session_state_with_its_session_id_and_the_directories() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let chat = env.chat().await;
    let rc = second_run_after_a_reported_session(&env, chat.id, "session-1").await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    let dirs = acp(assign.clone()).session_state_dirs;
    assert_eq!(dirs, [".claude/projects"]);
    let continuation = continuation_of(assign);
    assert_eq!(continuation.harness_session_id, "session-1");
    assert_eq!(continuation.session_state.as_ref(), b"archive");
}

#[tokio::test]
async fn a_read_only_run_without_a_session_state_gets_no_session_id_even_if_the_task_has_one() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let chat = env.chat().await;
    let rc = second_run_after_a_reported_session(&env, chat.id, "session-1").await;
    df_db::task_session_states::delete(&pool, chat.id)
        .await
        .unwrap();

    let continuation = continuation_of(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(continuation.harness_session_id, "");
    assert!(continuation.session_state.is_empty());
}

#[tokio::test]
async fn a_read_only_run_after_a_lost_run_with_a_started_turn_gets_neither_state_nor_session_id() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let chat = env.chat().await;
    let first = env.insert_run(chat.id, 1, "succeeded").await;
    df_db::task_session_states::store(&pool, chat.id, first, "session-1", b"archive")
        .await
        .unwrap();
    let lost = env.insert_run(chat.id, 2, "failed").await;
    sqlx::query("UPDATE runs SET harness_session_id = 'session-2' WHERE id = $1")
        .bind(lost.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let started = df_proto::transcript::v1::Event {
        schema_version: 1,
        kind: Some(df_proto::transcript::v1::event::Kind::TurnStarted(
            df_proto::transcript::v1::TurnStarted::default(),
        )),
        ..Default::default()
    };
    df_db::transcript::testing::store_event(&pool, chat.id, lost, 1, started)
        .await
        .unwrap();
    let rc = context(&env, chat.id, 3).await;

    let continuation = continuation_of(build_assign(&env.ctx, &rc).await.unwrap());

    assert_eq!(continuation.harness_session_id, "");
    assert!(continuation.session_state.is_empty());
}

#[tokio::test]
async fn a_writable_run_keeps_its_session_id_and_gets_no_session_state_or_directories() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let rc = second_run_after_a_reported_session(&env, env.task.id, "session-1").await;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    assert!(acp(assign.clone()).session_state_dirs.is_empty());
    let continuation = continuation_of(assign);
    assert_eq!(continuation.harness_session_id, "session-1");
    assert!(continuation.session_state.is_empty());
}

#[tokio::test]
async fn the_workspace_is_read_only_by_the_property_of_the_task_not_by_its_key() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let mut rc = context(&env, env.task.id, 1).await;
    rc.task.read_only_workspace = true;

    let assign = build_assign(&env.ctx, &rc).await.unwrap();

    let workspace = assign.workspace.clone().expect("workspace");
    assert!(workspace.read_only);
    assert_eq!(workspace.task_branch, "");
    assert_eq!(workspace.wip_branch, "");
    // Tools and instructions keep following the kind: this is no chat.
    assert!(assign.tools.iter().any(|t| t.name == "complete_task"));
    assert!(!prompt_file(&assign, &env).contains(&chat_instructions(true)));
}
