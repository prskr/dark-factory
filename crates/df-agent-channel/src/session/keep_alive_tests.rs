//! The idle deadline of a run: `runs.chatKeepAliveSeconds` for a chat, `runs.keepAliveSeconds`
//! for every other task (`read-only-workspace-emptydir` design D9).

use df_core::RunId;
use df_core::config::RunsConfig;

use super::release_idle_tests::serve;
use super::tests::{
    msg, phase, report, run_of_running_task, session_for, state_and_status, turn_ended,
    turn_started,
};
use super::*;
use crate::testing::Env;

const MINUTE: Duration = Duration::from_secs(60);

/// An `awaiting_input` run of `task` whose turn ended just now.
async fn idle_run(env: &Env, task: df_core::TaskId) -> RunId {
    let run = env.insert_run(task, 1, "awaiting_input").await;
    store_turn_end(env, task, run).await;
    run
}

/// A `TurnEnded` of `run`, persisted just now.
async fn store_turn_end(env: &Env, task: df_core::TaskId, run: RunId) {
    let ended = Event {
        schema_version: 1,
        kind: Some(event::Kind::TurnEnded(
            df_proto::transcript::v1::TurnEnded::default(),
        )),
        ..Default::default()
    };
    transcript::testing::store_event(&env.ctx.pool, task, run, 1, ended)
        .await
        .unwrap();
}

/// The run of the fixture's task, `awaiting_job` since a turn that ended `minutes` ago.
async fn run_waiting_for_a_job(env: &Env, minutes: i32) -> RunId {
    let run = run_of_running_task(env, "awaiting_job").await;
    store_turn_end(env, env.task.id, run).await;
    sqlx::query(
        "UPDATE transcript_items SET occurred_at = now() - make_interval(mins => $2)
         WHERE run_id = $1",
    )
    .bind(run.as_uuid())
    .bind(minutes)
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    run
}

fn keep_alive(env: &mut Env, runs: RunsConfig) {
    env.ctx.orch.config = Arc::new(OrchestratorConfig {
        runs,
        ..Default::default()
    });
}

// Scenario "Job longer than the keep-alive" of `run-orchestration`.
#[tokio::test]
async fn a_run_waiting_for_a_job_is_not_released_after_the_keep_alive_window() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    keep_alive(
        &mut env,
        RunsConfig {
            keep_alive_seconds: 600,
            ..Default::default()
        },
    );
    let run = run_waiting_for_a_job(&env, 40).await;
    let (mut session, mut rx) = session_for(&env, run).await;

    session.refresh_idle().await.unwrap();
    assert!(session.idle_at.is_none(), "no idle deadline");
    assert!(session.release_if_idle().await.unwrap());

    assert!(rx.try_recv().is_err(), "no `Release`");
    assert_eq!(
        state_and_status(&env, run).await,
        (RunState::AwaitingJob, "running".to_string())
    );
}

// Scenario "Keep-alive after the job's turn": the turn before the job wait does not count.
#[tokio::test]
async fn the_keep_alive_after_the_jobs_turn_starts_at_the_end_of_that_turn() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    keep_alive(
        &mut env,
        RunsConfig {
            keep_alive_seconds: 600,
            ..Default::default()
        },
    );
    let run = run_waiting_for_a_job(&env, 40).await;
    let (mut session, _rx) = session_for(&env, run).await;

    let job_turn = vec![
        msg(1, phase(RunPhase::Running)),
        msg(2, turn_started()),
        msg(3, turn_ended()),
        msg(4, phase(RunPhase::AwaitingInput)),
    ];
    assert!(session.handle_batch(job_turn).await.unwrap());

    let wait = session
        .idle_at
        .expect("an idle deadline")
        .saturating_duration_since(Instant::now());
    assert!(wait > 9 * MINUTE && wait <= 10 * MINUTE, "{wait:?}");
    assert_eq!(state_and_status(&env, run).await.0, RunState::AwaitingInput);
}

// Scenario "Reconnect while waiting for a job": a new stream, as on another replica, computes no
// idle deadline. With a keep-alive of 0 a deadline would fire before the prompt below is sent.
#[tokio::test]
async fn a_reconnect_while_waiting_for_a_job_sends_no_release() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    keep_alive(
        &mut env,
        RunsConfig {
            keep_alive_seconds: 0,
            ..Default::default()
        },
    );
    let run = run_waiting_for_a_job(&env, 40).await;
    let mut served = serve(&env, run).await;

    df_db::queue_message(
        &env.ctx.pool,
        env.task.id,
        df_core::Principal::human(df_core::UserId::new(), "Ada"),
        vec![df_proto::transcript::v1::ContentBlock::text("still there?")],
    )
    .await
    .unwrap();
    let seen = served
        .until(|body| matches!(body, control_message::Body::Prompts(_)))
        .await;

    assert!(
        !seen
            .iter()
            .any(|body| matches!(body, control_message::Body::Release(_))),
        "{seen:?}"
    );
    assert_eq!(state_and_status(&env, run).await.0, RunState::AwaitingJob);
    served.finish().await;
}

// Scenario "Budget while waiting for a job".
#[tokio::test]
async fn the_budget_cancels_a_run_that_waits_for_a_job() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    keep_alive(
        &mut env,
        RunsConfig {
            keep_alive_seconds: 0,
            // The budget passes while the stream is open.
            max_wall_clock_seconds: 1,
            cancel_grace_seconds: 0,
            ..Default::default()
        },
    );
    let run = run_waiting_for_a_job(&env, 0).await;
    let mut served = serve(&env, run).await;

    let seen = served
        .until(|body| matches!(body, control_message::Body::Cancel(_)))
        .await;
    assert!(
        !seen
            .iter()
            .any(|body| matches!(body, control_message::Body::Release(_))),
        "{seen:?}"
    );
    served
        .to_session
        .send(Ok(msg(1, report(WireOutcome::Cancelled))))
        .await
        .unwrap();
    served.finish().await;

    let ended = get_run(&env.ctx.pool, run).await.unwrap().unwrap();
    assert_eq!(ended.state, RunState::Cancelled);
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

// Scenario "Message within the keep-alive window" of `run-orchestration`: the keep-alive follows
// the kind, so a read-only subtask keeps its run for `runs.keepAliveSeconds`, and a message
// within the window goes to that run: no new run, no new `Assign`.
#[tokio::test]
async fn a_message_within_the_keep_alive_window_goes_to_the_same_run_of_a_read_only_subtask() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    let subtask = env.read_only_subtask(&env.task, &env.task).await;
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(subtask.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    // The base task `DF-1` and the subtask wait: only a new run of the subtask could start.
    sqlx::query("UPDATE tasks SET status = 'waiting'")
        .execute(&pool)
        .await
        .unwrap();
    env.ctx.orch.config = Arc::new(OrchestratorConfig {
        runs: RunsConfig {
            keep_alive_seconds: 600,
            ..Default::default()
        },
        ..Default::default()
    });
    let run = idle_run(&env, subtask.id).await;
    let (mut session, mut rx) = session_for(&env, run).await;
    session.refresh_idle().await.unwrap();
    let wait = session
        .idle_at
        .expect("an idle deadline")
        .saturating_duration_since(Instant::now());
    assert!(wait > 9 * MINUTE && wait <= 10 * MINUTE, "{wait:?}");
    let author = df_core::Principal::human(df_core::UserId::new(), "Ada");
    let prompt = df_db::queue_message(
        &pool,
        subtask.id,
        author,
        vec![df_proto::transcript::v1::ContentBlock::text(
            "please look again",
        )],
    )
    .await
    .unwrap();

    assert!(
        df_db::runs::start_queued_runs(&pool, 10, 100, 100, &df_core::ImageSources::default())
            .await
            .unwrap()
            .is_empty(),
        "no new run starts"
    );
    assert!(session.send_new_prompts().await.unwrap());
    let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|control| control.unwrap().body.unwrap())
        .collect();
    assert!(
        matches!(&sent[..], [control_message::Body::Prompts(batch)]
            if batch.prompts.iter().map(|p| p.prompt_id.clone()).collect::<Vec<_>>()
                == [prompt.id.to_string()]),
        "only the prompt, no Assign: {sent:?}"
    );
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
