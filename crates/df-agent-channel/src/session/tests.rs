//! Tests of the agent session.

use std::collections::HashMap;

use super::*;
use crate::testing::Env;
use df_core::testing::SandboxCall;
use df_proto::agent::v1::{PushStatus, PushTarget, RuntimeOperation, RuntimeTiming};
use df_proto::transcript::v1 as wire;
use df_telemetry::testing::Probe;

pub(super) fn msg(seq: u64, body: agent_message::Body) -> AgentMessage {
    AgentMessage {
        seq,
        body: Some(body),
    }
}

pub(super) fn hello() -> AgentMessage {
    msg(
        0,
        agent_message::Body::Hello(df_proto::agent::v1::Hello::default()),
    )
}

pub(super) fn text_event() -> agent_message::Body {
    text_chunk("x")
}

fn text_chunk(text: &str) -> agent_message::Body {
    agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t".into(),
        kind: Some(event::Kind::AgentMessageChunk(wire::AgentMessageChunk {
            message_id: "m".into(),
            content: Some(wire::ContentBlock::text(text)),
        })),
    })
}

pub(super) fn report(outcome: WireOutcome) -> agent_message::Body {
    agent_message::Body::RunReport(RunReport {
        outcome: outcome as i32,
        ..RunReport::default()
    })
}

/// Runs a session over a fixed list of inbound messages that are all available at once, so
/// they form a single batch.
pub(super) async fn run_session(
    env: &Env,
    run_id: df_core::RunId,
    messages: Vec<AgentMessage>,
) -> Result<(), Status> {
    run_session_with_output(env, run_id, messages).await.0
}

/// Like [`run_session`], also returning what the session sent.
pub(super) async fn run_session_with_output(
    env: &Env,
    run_id: df_core::RunId,
    messages: Vec<AgentMessage>,
) -> (Result<(), Status>, Vec<ControlMessage>) {
    let row = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    let (tx, mut rx) = mpsc::channel(64);
    let inbound = futures::stream::iter(messages.into_iter().map(Ok));
    let result = run(env.ctx.clone(), row, inbound, tx, never_stops()).await;
    let sent = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(Result::ok)
        .collect();
    (result, sent)
}

fn never_stops() -> watch::Receiver<bool> {
    let (sender, stop) = watch::channel(false);
    // A dropped sender counts as a stop: keep this one alive for the rest of the test process.
    std::mem::forget(sender);
    stop
}

#[tokio::test]
async fn effects_before_a_sequence_gap_still_happen() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;

    // RunReport (seq 1) and a message after a gap (seq 3) arrive in one batch.
    let result = run_session(
        &env,
        run_id,
        vec![
            hello(),
            msg(1, report(WireOutcome::EndTurn)),
            msg(3, text_event()),
        ],
    )
    .await;

    assert_eq!(result.unwrap_err().code(), tonic::Code::DataLoss);
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.state, RunState::Succeeded);
    assert_eq!(run.last_persisted_seq, 1);
    assert!(
        env.provider
            .calls()
            .contains(&SandboxCall::Teardown(run_id))
    );
}

#[tokio::test]
async fn transcript_writes_wait_for_the_task_lock() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let row = get_run(&pool, run_id).await.unwrap().unwrap();
    let rc = load_run_context(&pool, row).await.unwrap();

    // A late batch of another run of the same task (e.g. a run marked lost while its sandbox
    // still sends) has taken an event id but not committed yet. If this run's batch committed
    // first, a reader already past its id would never see the other one.
    let earlier = env.insert_run(env.task.id, 2, "failed").await;
    let mut other = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO transcript_items (task_id, run_id, revision, first_seq, last_seq,
             schema_version, occurred_at, updated_at, kind, state, payload)
         VALUES ($1, $2, nextval('transcript_item_revisions'), 1, 1, 1, now(), now(),
                 'notice', 'complete', '{}')",
    )
    .bind(env.task.id.as_uuid())
    .bind(earlier.as_uuid())
    .execute(&mut *other)
    .await
    .unwrap();
    let ctx = env.ctx.clone();
    let write = tokio::spawn(async move {
        let mut stream = StreamState::new(0, None);
        persist_batch(&ctx, &rc, vec![msg(1, text_event())], &mut stream).await
    });

    df_test_postgres::wait_for_lock_wait(&pool).await;
    assert!(!write.is_finished());

    other.commit().await.unwrap();
    write.await.unwrap().unwrap();
    let ids: Vec<(i64, uuid::Uuid)> =
        sqlx::query_as("SELECT id, run_id FROM transcript_items ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let runs: Vec<_> = ids.iter().map(|(_, run)| *run).collect();
    assert_eq!(runs, [earlier.as_uuid(), run_id.as_uuid()]);
}

#[tokio::test]
async fn tool_calls_finish_after_the_stream_ended() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let call = ToolCallRequest {
        call_id: uuid::Uuid::now_v7().to_string(),
        tool_name: "report_progress".into(),
        arguments_json: r#"{"summary":"almost done"}"#.into(),
        attachment: Vec::new().into(),
    };

    // The stream ends right after the request, as when the runtime closes after RunReport.
    run_session(
        &env,
        run_id,
        vec![hello(), msg(1, agent_message::Body::ToolCallRequest(call))],
    )
    .await
    .unwrap();

    let line: String = sqlx::query_scalar("SELECT status_line FROM tasks WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(line, "almost done");
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tool_calls WHERE result IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, 1);
}

pub(super) fn phase(phase: RunPhase) -> agent_message::Body {
    agent_message::Body::PhaseChanged(df_proto::agent::v1::PhaseChanged {
        phase: phase as i32,
        detail: String::new(),
    })
}

pub(super) async fn state_and_status(env: &Env, run_id: df_core::RunId) -> (RunState, String) {
    let run = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    let status = sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    (run.state, status)
}

/// A run in `state` of a task that is `running`, without undelivered messages.
pub(super) async fn run_of_running_task(env: &Env, state: &str) -> df_core::RunId {
    let run_id = env.insert_run(env.task.id, 1, state).await;
    env.bind_pod(run_id);
    sqlx::query("UPDATE tasks SET status = 'running' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE task_id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    run_id
}

#[tokio::test]
async fn the_idle_phase_makes_the_run_awaiting_input_and_the_task_waiting() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "running").await;

    run_session(
        &env,
        run_id,
        vec![hello(), msg(1, phase(RunPhase::AwaitingInput))],
    )
    .await
    .unwrap();
    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::AwaitingInput, "waiting".to_string())
    );

    run_session(
        &env,
        run_id,
        vec![hello(), msg(2, phase(RunPhase::Running))],
    )
    .await
    .unwrap();
    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::Running, "running".to_string())
    );
}

#[tokio::test]
async fn the_idle_phase_keeps_the_task_running_while_a_message_is_undelivered() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "running").await;
    let prompt_id = queue_human(&env, "one more thing").await;

    let (result, sent) = run_session_with_output(
        &env,
        run_id,
        vec![hello(), msg(1, phase(RunPhase::AwaitingInput))],
    )
    .await;
    result.unwrap();
    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::AwaitingInput, "running".to_string())
    );
    // The session forwards the message to the idle run.
    let prompts: Vec<_> = sent
        .into_iter()
        .filter_map(|control| match control.body {
            Some(control_message::Body::Prompts(batch)) => Some(batch.prompts),
            _ => None,
        })
        .flatten()
        .map(|prompt| prompt.prompt_id)
        .collect();
    assert_eq!(prompts, [prompt_id]);
}

#[tokio::test]
async fn idle_phases_do_not_reopen_a_finalizing_run() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "finalizing").await;
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    run_session(
        &env,
        run_id,
        vec![hello(), msg(1, phase(RunPhase::Running))],
    )
    .await
    .unwrap();
    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::Finalizing, "completed".to_string())
    );
}

#[tokio::test]
async fn the_preparing_and_finalizing_phases_leave_a_running_run_unchanged() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "running").await;

    run_session(
        &env,
        run_id,
        vec![
            hello(),
            msg(1, phase(RunPhase::Preparing)),
            msg(2, phase(RunPhase::Finalizing)),
        ],
    )
    .await
    .unwrap();

    assert_eq!(
        state_and_status(&env, run_id).await,
        (RunState::Running, "running".to_string())
    );
    let run = get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.finalize_reason, None);
}

/// Persists a `TurnEnded` of the run that occurred at `at`.
async fn persist_turn_end(env: &Env, run_id: df_core::RunId, at: Timestamp) {
    sqlx::query(
        "INSERT INTO transcript_items (task_id, run_id, revision, first_seq, last_seq,
                 schema_version, occurred_at, updated_at, kind, state, payload)
             VALUES ($1, $2, nextval('transcript_item_revisions'), 1, 1, 1, $3, $3,
                     'turn_ended', 'complete', '{\"turnEnded\":{}}')",
    )
    .bind(env.task.id.as_uuid())
    .bind(run_id.as_uuid())
    .bind(jiff_sqlx::Timestamp::from(at))
    .execute(&env.ctx.pool)
    .await
    .unwrap();
}

fn with_keep_alive(env: &mut Env, seconds: u64) {
    env.ctx.orch.config = Arc::new(OrchestratorConfig {
        runs: df_core::config::RunsConfig {
            keep_alive_seconds: seconds,
            ..Default::default()
        },
        ..Default::default()
    });
}

/// Serves `run_id` on a stream that stays open and returns the time the first control
/// message accepted by `wanted` was sent, with the run state at that moment. Fails if none
/// comes within 30 s.
async fn serve_until(
    env: &Env,
    run_id: df_core::RunId,
    wanted: impl Fn(&control_message::Body) -> bool,
) -> (Timestamp, RunState) {
    let row = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    let (to_session, inbound) = mpsc::channel(8);
    let (tx, mut rx) = mpsc::channel(64);
    to_session.send(Ok(hello())).await.unwrap();
    let ctx = env.ctx.clone();
    let session = tokio::spawn(async move {
        run(
            ctx,
            row,
            tokio_stream::wrappers::ReceiverStream::new(inbound),
            tx,
            never_stops(),
        )
        .await
    });
    let found = tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(Ok(control)) = rx.recv().await {
            if control.body.as_ref().is_some_and(&wanted) {
                return Some(Timestamp::now());
            }
        }
        None
    })
    .await
    .expect("the command in time")
    .expect("the stream ended without the command");
    let (state, _) = state_and_status(env, run_id).await;
    drop(to_session);
    session.await.unwrap().unwrap();
    (found, state)
}

/// Serves an idle run whose turn ended at `turn_end` and returns when `Release` was sent,
/// with the run state at that moment. The deadline is wall-clock (a persisted timestamp plus
/// the keep-alive), so these tests wait in real time; the keep-alive is at most 1 s.
async fn wait_for_release(
    keep_alive: u64,
    turn_end: impl FnOnce() -> Timestamp,
) -> (Timestamp, RunState) {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    with_keep_alive(&mut env, keep_alive);
    let run_id = run_of_running_task(&env, "awaiting_input").await;
    persist_turn_end(&env, run_id, turn_end()).await;
    serve_until(&env, run_id, |b| {
        matches!(b, control_message::Body::Release(_))
    })
    .await
}

/// `persist_batch` holds the run row and then wants the task row; `start_finalizing` must
/// wait for the run row first instead of holding the task row, or both deadlock.
#[tokio::test]
async fn start_finalizing_takes_the_run_lock_before_the_task_lock() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "awaiting_input").await;
    let (session, _rx) = session_for(&env, run_id).await;
    let mut other = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM runs WHERE id = $1 FOR UPDATE")
        .bind(run_id.as_uuid())
        .execute(&mut *other)
        .await
        .unwrap();
    let task_id = env.task.id;
    let finalizing =
        tokio::spawn(async move { session.start_finalizing(FinalizeReason::Budget).await });
    df_test_postgres::wait_for_lock_wait(&pool).await;

    // Without the run lock first, `start_finalizing` now holds the task row: deadlock.
    df_db::runs::lock_task(&mut other, task_id).await.unwrap();
    other.commit().await.unwrap();
    assert!(finalizing.await.unwrap().unwrap());
}

#[tokio::test]
async fn a_budget_cancel_is_never_followed_by_a_release() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    env.ctx.orch.config = Arc::new(OrchestratorConfig {
        runs: df_core::config::RunsConfig {
            max_wall_clock_seconds: 0,
            cancel_grace_seconds: 0,
            ..Default::default()
        },
        ..Default::default()
    });
    let run_id = run_of_running_task(&env, "awaiting_input").await;
    persist_turn_end(&env, run_id, Timestamp::now()).await;
    let (mut session, mut rx) = session_for(&env, run_id).await;

    // The budget timer moves the run to `finalizing`; its stored reason is the budget.
    assert!(
        session
            .start_finalizing(FinalizeReason::Budget)
            .await
            .unwrap()
    );
    assert!(session.reconcile_finalizing().await.unwrap());
    // A replica that takes over later sends the same command.
    let (mut other, mut other_rx) = session_for(&env, run_id).await;
    assert!(other.reconcile_finalizing().await.unwrap());
    // Once per stream.
    assert!(session.reconcile_finalizing().await.unwrap());
    assert!(other.reconcile_finalizing().await.unwrap());

    for rx in [&mut rx, &mut other_rx] {
        let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|m| m.ok().and_then(|c| c.body))
            .collect();
        assert!(
            matches!(sent.as_slice(), [control_message::Body::Cancel(_)]),
            "{sent:?}"
        );
    }
}

#[tokio::test]
async fn the_budget_cancel_finalizes_the_run_first_and_no_prompt_follows() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    env.ctx.orch.config = Arc::new(OrchestratorConfig {
        runs: df_core::config::RunsConfig {
            max_wall_clock_seconds: 0,
            cancel_grace_seconds: 0,
            ..Default::default()
        },
        ..Default::default()
    });
    let run_id = run_of_running_task(&env, "running").await;

    // The run is `finalizing` when `Cancel` goes out.
    let (_, state) = serve_until(&env, run_id, |b| {
        matches!(b, control_message::Body::Cancel(_))
    })
    .await;
    assert_eq!(state, RunState::Finalizing);

    // A message queued afterwards is not forwarded to the cancelled run.
    let (mut session, mut rx) = session_for(&env, run_id).await;
    queue_human(&env, "too late").await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(sent_prompt_ids(&mut rx).is_empty());
    assert_eq!(state_and_status(&env, run_id).await.1, "queued");
}

#[tokio::test]
async fn the_idle_run_is_released_one_keep_alive_after_its_turn_end() {
    let turn_end = Timestamp::now();
    let (released_at, state) = wait_for_release(1, || turn_end).await;
    assert!(released_at - turn_end >= SignedDuration::from_secs(1));
    // `finalizing` is set before `Release` is sent.
    assert_eq!(state, RunState::Finalizing);
}

#[tokio::test]
async fn a_keep_alive_of_zero_releases_right_after_the_turn() {
    let turn_end = Timestamp::now();
    let (released_at, state) = wait_for_release(0, || turn_end).await;
    assert!(released_at - turn_end < SignedDuration::from_secs(30));
    assert_eq!(state, RunState::Finalizing);
}

#[tokio::test]
async fn a_new_session_after_the_deadline_releases_after_the_handshake() {
    let (_, state) =
        wait_for_release(600, || Timestamp::now() - SignedDuration::from_secs(3600)).await;
    assert_eq!(state, RunState::Finalizing);
}

#[tokio::test]
async fn a_run_with_a_message_in_flight_is_not_released() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool.clone()).await;
    with_keep_alive(&mut env, 0);
    let run_id = run_of_running_task(&env, "awaiting_input").await;
    persist_turn_end(&env, run_id, Timestamp::now()).await;
    let (mut session, mut rx) = session_for(&env, run_id).await;

    // A prompt was forwarded and its turn has not been confirmed yet.
    session.busy = true;
    session.refresh_idle().await.unwrap();
    assert!(session.idle_at.is_none());

    // The message was queued after the last forwarding: the deadline does not release.
    session.busy = false;
    queue_human(&env, "wait for me").await;
    assert!(session.release_if_idle().await.unwrap());
    assert!(rx.try_recv().is_err());
    assert_eq!(
        state_and_status(&env, run_id).await.0,
        RunState::AwaitingInput
    );
}

#[tokio::test]
async fn a_message_for_an_idle_run_starts_no_run_and_is_forwarded_at_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "awaiting_input").await;
    sqlx::query("UPDATE tasks SET status = 'waiting' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (mut session, mut rx) = session_for(&env, run_id).await;

    let prompt_id = queue_human(&env, "and one more thing").await;

    assert_eq!(state_and_status(&env, run_id).await.1, "running");
    assert!(
        df_db::runs::start_queued_runs(&pool, 10, 100, 100, &df_core::ImageSources::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(session.send_new_prompts().await.unwrap());
    assert_eq!(sent_prompt_ids(&mut rx), [prompt_id]);
}

#[tokio::test]
async fn marking_the_task_done_cancels_its_finalizing_run_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "awaiting_input").await;
    sqlx::query("UPDATE tasks SET status = 'waiting' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (mut session, mut rx) = session_for(&env, run_id).await;

    // Nothing to do while the run is idle.
    assert!(session.reconcile_finalizing().await.unwrap());
    assert!(rx.try_recv().is_err());

    df_db::mark_task_done(
        &pool,
        env.task.id,
        &HashMap::new(),
        true,
        df_core::Principal::human(df_core::UserId::new(), "Ada"),
    )
    .await
    .unwrap();
    assert!(session.reconcile_finalizing().await.unwrap());
    assert!(session.reconcile_finalizing().await.unwrap());

    let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|m| m.ok().and_then(|c| c.body))
        .collect();
    assert!(
        matches!(sent.as_slice(), [control_message::Body::Cancel(_)]),
        "{sent:?}"
    );
}

#[tokio::test]
async fn stopping_the_run_sends_cancel_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "running").await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(session.reconcile_finalizing().await.unwrap());
    assert!(rx.try_recv().is_err());

    df_db::stop_run(&pool, env.task.id, env.human())
        .await
        .unwrap();
    assert!(session.reconcile_finalizing().await.unwrap());
    assert!(session.reconcile_finalizing().await.unwrap());

    let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|m| m.ok().and_then(|c| c.body))
        .collect();
    assert!(
        matches!(sent.as_slice(), [control_message::Body::Cancel(_)]),
        "{sent:?}"
    );
}

#[tokio::test]
async fn no_prompt_is_sent_to_a_finalizing_run_and_its_end_queues_the_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = run_of_running_task(&env, "finalizing").await;
    let (mut session, mut rx) = session_for(&env, run_id).await;

    queue_human(&env, "too late").await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(sent_prompt_ids(&mut rx).is_empty());

    let end = RunEnd::failure(run_id, RunOutcome::EndTurn, "");
    let mut config = OrchestratorConfig::default();
    config.runs.max_auto_resumes = 3;
    df_orchestrator::runs::end_run(&pool, &end, &config)
        .await
        .unwrap();
    assert_eq!(state_and_status(&env, run_id).await.1, "queued");
}

pub(super) async fn session_for(
    env: &Env,
    run_id: df_core::RunId,
) -> (Session, mpsc::Receiver<Result<ControlMessage, Status>>) {
    let row = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    let rc = load_run_context(&env.ctx.pool, row).await.unwrap();
    let (tx, rx) = mpsc::channel(64);
    let stream = StreamState::new(rc.run.last_persisted_seq, None);
    let session = Session {
        stream,
        ctx: env.ctx.clone(),
        rc: Arc::new(rc),
        out: tx,
        sent_prompts: HashSet::new(),
        busy: false,
        tasks: JoinSet::new(),
        interrupt: watch::channel(false).0,
        ended: false,
        idle_at: None,
        command_sent: None,
    };
    (session, rx)
}

fn task_branch_push(status: PushStatus, ahead: u32) -> agent_message::Body {
    agent_message::Body::PushReport(PushReport {
        target: PushTarget::TaskBranch as i32,
        status: status as i32,
        commits_ahead_of_base: ahead,
        ..PushReport::default()
    })
}

/// Persists `pushes` as one batch of a running run and returns the `open` flags of the `pr.sync`
/// jobs enqueued; `has_pr` records a PR on the task first.
async fn pr_jobs_after(pushes: Vec<agent_message::Body>, has_pr: bool) -> (Env, Vec<bool>) {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    if has_pr {
        sqlx::query("UPDATE tasks SET pr_number = 7")
            .execute(&pool)
            .await
            .unwrap();
    }
    let (mut session, _rx) = session_for(&env, run_id).await;
    let batch = pushes
        .into_iter()
        .zip(1..)
        .map(|(push, seq)| msg(seq, push))
        .collect();
    session.handle_batch(batch).await.unwrap();
    let jobs: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT payload FROM outbox WHERE kind = 'pr.sync' ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    for job in &jobs {
        assert_eq!(job["run_id"], run_id.to_string());
        assert!(job["ready"].is_null());
    }
    let open = jobs.iter().map(|j| j["open"].as_bool().unwrap()).collect();
    (env, open)
}

#[tokio::test]
async fn a_task_branch_push_ahead_of_base_enqueues_one_open_job_per_push() {
    let ok = || task_branch_push(PushStatus::Ok, 2);
    let (env, open) = pr_jobs_after(vec![ok(), ok()], false).await;
    assert_eq!(open, [true, true]);
    assert!(
        env.forge.calls().is_empty(),
        "the session does not call the forge"
    );
}

#[tokio::test]
async fn a_push_without_commits_ahead_enqueues_no_job() {
    let (_env, open) = pr_jobs_after(vec![task_branch_push(PushStatus::Ok, 0)], false).await;
    assert!(open.is_empty());
}

#[tokio::test]
async fn a_push_enqueues_no_job_when_the_task_has_a_pr() {
    let (_env, open) = pr_jobs_after(vec![task_branch_push(PushStatus::Ok, 2)], true).await;
    assert!(open.is_empty());
}

#[tokio::test]
async fn a_push_of_another_target_enqueues_no_job() {
    let push = agent_message::Body::PushReport(PushReport {
        target: PushTarget::WipBranch as i32,
        status: PushStatus::Ok as i32,
        commits_ahead_of_base: 2,
        ..PushReport::default()
    });
    let (_env, open) = pr_jobs_after(vec![push], false).await;
    assert!(open.is_empty());
}

#[tokio::test]
async fn a_rejected_non_fast_forward_push_sets_diverged_in_the_batch() {
    let (env, open) = pr_jobs_after(
        vec![task_branch_push(PushStatus::RejectedNonFastForward, 0)],
        false,
    )
    .await;
    assert!(open.is_empty());
    let diverged: bool = sqlx::query_scalar("SELECT diverged FROM tasks WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert!(diverged);
}

#[tokio::test]
async fn tool_calls_are_refused_after_the_run_ended() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    // The scheduler ended the run (hard stop); the stream is still open.
    sqlx::query("UPDATE runs SET state = 'failed' WHERE id = $1")
        .bind(run_id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let call = ToolCallRequest {
        call_id: uuid::Uuid::now_v7().to_string(),
        tool_name: "report_progress".into(),
        arguments_json: r#"{"summary":"too late"}"#.into(),
        attachment: Vec::new().into(),
    };

    let batch = vec![msg(1, agent_message::Body::ToolCallRequest(call))];
    assert!(session.handle_batch(batch).await.unwrap());
    session.drain().await;

    let mut refused = false;
    while let Ok(Ok(control)) = rx.try_recv() {
        if let Some(control_message::Body::ToolCallResult(r)) = control.body {
            refused = r.is_error;
        }
    }
    assert!(refused);
    let line: String = sqlx::query_scalar("SELECT status_line FROM tasks WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_ne!(line, "too late");
}

#[tokio::test]
async fn a_stream_error_before_hello_is_reported() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run_id = env.running_run().await;
    let row = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    let inbound = futures::stream::iter([Err(Status::out_of_range("too large"))]);
    let (tx, _rx) = mpsc::channel(1);

    let status = run(env.ctx.clone(), row, inbound, tx, never_stops())
        .await
        .unwrap_err();

    assert_eq!(status.code(), tonic::Code::ResourceExhausted);
}

#[tokio::test]
async fn a_tool_call_in_flight_at_shutdown_stores_its_result() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    sqlx::query("UPDATE tasks SET issue_number = 42 WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let forge_reply = env.forge.hold_issue_comments();
    let call = ToolCallRequest {
        call_id: uuid::Uuid::now_v7().to_string(),
        tool_name: "comment_on_issue".into(),
        arguments_json: r#"{"body":"hello"}"#.into(),
        attachment: Vec::new().into(),
    };
    let row = get_run(&pool, run_id).await.unwrap().unwrap();
    let (inbound_tx, inbound_rx) = mpsc::channel(8);
    let (out_tx, _out_rx) = mpsc::channel(64);
    let (stop_tx, stop_rx) = watch::channel(false);
    let ctx = env.ctx.clone();
    let session = tokio::spawn(run(
        ctx,
        row,
        tokio_stream::wrappers::ReceiverStream::new(inbound_rx),
        out_tx,
        stop_rx,
    ));
    inbound_tx.send(Ok(hello())).await.unwrap();
    inbound_tx
        .send(Ok(msg(1, agent_message::Body::ToolCallRequest(call))))
        .await
        .unwrap();
    // The forge call is under way.
    while env.forge.calls().is_empty() {
        tokio::task::yield_now().await;
    }

    stop_tx.send_replace(true);
    forge_reply.add_permits(1);
    session.await.unwrap().unwrap();

    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tool_calls WHERE result IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, 1);
}

#[tokio::test]
async fn no_prompts_are_sent_once_the_run_ended() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;

    // Active run: the assignment prompt goes out.
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(rx.try_recv().is_ok());

    // Ended in this session.
    let (mut session, mut rx) = session_for(&env, run_id).await;
    session.ended = true;
    assert!(!session.send_new_prompts().await.unwrap());
    assert!(rx.try_recv().is_err());

    // Ended elsewhere (another replica): the database says so.
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(run_id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(!session.send_new_prompts().await.unwrap());
    assert!(rx.try_recv().is_err());
}
fn turn_event(kind: event::Kind) -> agent_message::Body {
    agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t".into(),
        kind: Some(kind),
    })
}

pub(super) fn turn_started() -> agent_message::Body {
    turn_event(event::Kind::TurnStarted(wire::TurnStarted::default()))
}

pub(super) fn turn_ended() -> agent_message::Body {
    turn_event(event::Kind::TurnEnded(wire::TurnEnded::default()))
}

fn turn_ended_with(stop_reason: wire::StopReason) -> agent_message::Body {
    turn_event(event::Kind::TurnEnded(wire::TurnEnded {
        stop_reason: stop_reason as i32,
        ..wire::TurnEnded::default()
    }))
}

/// Queues a board member's message and returns its prompt id.
async fn queue_human(env: &Env, text: &str) -> String {
    let content = vec![wire::ContentBlock::text(text)];
    let author = df_core::Principal::human(df_core::UserId::new(), "Ada");
    df_db::queue_message(&env.ctx.pool, env.task.id, author, content)
        .await
        .unwrap()
        .id
        .to_string()
}

fn sent_prompt_batches(
    rx: &mut mpsc::Receiver<Result<ControlMessage, Status>>,
) -> Vec<Vec<df_proto::agent::v1::Prompt>> {
    let mut batches = Vec::new();
    while let Ok(Ok(control)) = rx.try_recv() {
        if let Some(control_message::Body::Prompts(batch)) = control.body {
            batches.push(batch.prompts);
        }
    }
    batches
}

pub(super) fn sent_prompt_ids(
    rx: &mut mpsc::Receiver<Result<ControlMessage, Status>>,
) -> Vec<String> {
    sent_prompt_batches(rx)
        .into_iter()
        .flatten()
        .map(|prompt| prompt.prompt_id)
        .collect()
}

async fn forwarded(env: &Env, prompt_id: &str) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT forwarded_at IS NOT NULL FROM task_messages WHERE id = $1::uuid",
    )
    .bind(prompt_id)
    .fetch_one(&env.ctx.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn busy_follows_the_persisted_turn_events_of_the_run() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(!turn_open(&pool, run_id).await.unwrap());
    assert!(session.send_new_prompts().await.unwrap());
    sent_prompt_ids(&mut rx);

    session
        .handle_batch(vec![msg(1, turn_started())])
        .await
        .unwrap();
    // A reconnect during the turn derives the same state.
    assert!(session.busy);
    assert!(turn_open(&pool, run_id).await.unwrap());

    session
        .handle_batch(vec![msg(2, turn_ended())])
        .await
        .unwrap();
    assert!(!session.busy);
    assert!(!turn_open(&pool, run_id).await.unwrap());
}

#[tokio::test]
async fn a_message_queued_during_a_turn_is_sent_when_the_turn_ends() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(session.send_new_prompts().await.unwrap());
    let assignment = sent_prompt_ids(&mut rx);
    assert_eq!(assignment.len(), 1);
    session
        .handle_batch(vec![msg(1, turn_started())])
        .await
        .unwrap();

    let queued = queue_human(&env, "also check logout").await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(sent_prompt_ids(&mut rx).is_empty());
    assert!(!forwarded(&env, &queued).await);

    session
        .handle_batch(vec![msg(2, turn_ended())])
        .await
        .unwrap();
    assert_eq!(sent_prompt_ids(&mut rx), vec![queued.clone()]);
    assert!(forwarded(&env, &queued).await);
}

#[tokio::test]
async fn messages_queued_during_a_turn_are_released_in_one_ordered_batch() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(session.send_new_prompts().await.unwrap());
    let assignment = sent_prompt_batches(&mut rx);
    assert_eq!(assignment.len(), 1);
    assert_eq!(assignment[0][0].author_name, "Task assignment");
    session
        .handle_batch(vec![msg(1, turn_started())])
        .await
        .unwrap();

    let first = queue_human(&env, "first follow-up").await;
    let second = queue_human(&env, "second follow-up").await;
    assert!(session.send_new_prompts().await.unwrap());
    assert!(sent_prompt_batches(&mut rx).is_empty());
    assert!(!forwarded(&env, &first).await);
    assert!(!forwarded(&env, &second).await);

    session
        .handle_batch(vec![msg(2, turn_ended())])
        .await
        .unwrap();

    assert!(!turn_open(&pool, run_id).await.unwrap());
    let batches = sent_prompt_batches(&mut rx);
    assert_eq!(batches.len(), 1);
    let prompts = &batches[0];
    assert_eq!(
        prompts
            .iter()
            .map(|prompt| prompt.prompt_id.as_str())
            .collect::<Vec<_>>(),
        [first.as_str(), second.as_str()]
    );
    assert!(prompts.iter().all(|prompt| prompt.author_name == "Ada"));
    assert!(forwarded(&env, &first).await);
    assert!(forwarded(&env, &second).await);
}

#[tokio::test]
async fn a_message_queued_before_the_turn_start_is_persisted_is_held_back() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(session.send_new_prompts().await.unwrap());
    sent_prompt_ids(&mut rx);

    // The runtime is in the turn for the assignment, its `TurnStarted` not persisted yet.
    let queued = queue_human(&env, "quick follow-up").await;
    assert!(session.send_new_prompts().await.unwrap());

    assert!(sent_prompt_ids(&mut rx).is_empty());
    assert!(!forwarded(&env, &queued).await);
}

#[tokio::test]
async fn a_message_on_an_idle_run_is_forwarded_at_once() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(session.send_new_prompts().await.unwrap());
    sent_prompt_ids(&mut rx);
    let batch = vec![msg(1, turn_started()), msg(2, turn_ended())];
    session.handle_batch(batch).await.unwrap();

    let queued = queue_human(&env, "next").await;
    assert!(session.send_new_prompts().await.unwrap());

    assert_eq!(sent_prompt_ids(&mut rx), vec![queued.clone()]);
    assert!(forwarded(&env, &queued).await);
}

#[tokio::test]
async fn a_forwarded_undelivered_message_is_sent_again_on_reconnect() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run_id = env.running_run().await;
    let (mut first, mut first_rx) = session_for(&env, run_id).await;
    assert!(first.send_new_prompts().await.unwrap());
    let sent = sent_prompt_ids(&mut first_rx);

    // The new stream is busy (turn open) yet repeats what was forwarded before.
    let (mut second, mut second_rx) = session_for(&env, run_id).await;
    second.busy = true;
    assert!(second.send_new_prompts().await.unwrap());

    assert_eq!(sent_prompt_ids(&mut second_rx), sent);
}

#[tokio::test]
async fn a_reconnect_before_the_turn_start_is_persisted_keeps_new_messages_held_back() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let (mut first, mut first_rx) = session_for(&env, run_id).await;
    assert!(first.send_new_prompts().await.unwrap());
    let sent = sent_prompt_ids(&mut first_rx);
    drop(first);
    let queued = queue_human(&env, "quick follow-up").await;

    // The runtime is in the turn for the assignment; no `TurnStarted` persisted.
    let (mut second, mut second_rx) = session_for(&env, run_id).await;
    second.busy = busy_on_connect(&pool, run_id, env.task.id).await.unwrap();
    assert!(second.send_new_prompts().await.unwrap());

    assert_eq!(sent_prompt_ids(&mut second_rx), sent);
    assert!(!forwarded(&env, &queued).await);
}

#[tokio::test]
async fn a_run_that_ends_during_a_turn_keeps_the_message_held_back() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run_id).await;
    assert!(session.send_new_prompts().await.unwrap());
    sent_prompt_ids(&mut rx);
    let batch = vec![msg(1, turn_started()), msg(2, report(WireOutcome::EndTurn))];
    session.handle_batch(batch).await.unwrap();
    let queued = queue_human(&env, "too late").await;

    assert!(!session.send_new_prompts().await.unwrap());

    assert!(sent_prompt_ids(&mut rx).is_empty());
    assert!(!forwarded(&env, &queued).await);
}

// --- metrics (`specs/telemetry/spec.md`) ---

/// An environment whose channel records into the returned probe.
pub(super) async fn metrics_env() -> (Env, Probe) {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    let probe = Probe::new();
    env.ctx.metrics = Arc::new(crate::Metrics::new(&probe.meter()));
    (env, probe)
}

fn timing(operation: RuntimeOperation, duration_ms: u64) -> agent_message::Body {
    agent_message::Body::RuntimeTiming(RuntimeTiming {
        operation: operation as i32,
        duration_ms,
        ok: true,
    })
}

fn tool_call(status: ToolCallStatus) -> agent_message::Body {
    turn_event(event::Kind::ToolCall(wire::ToolCall {
        tool_call_id: "call-1".into(),
        kind: ToolKind::Execute as i32,
        origin: ToolOrigin::Harness as i32,
        status: status as i32,
        ..wire::ToolCall::default()
    }))
}

fn tool_call_update(status: ToolCallStatus) -> agent_message::Body {
    turn_event(event::Kind::ToolCallUpdate(wire::ToolCallUpdate {
        tool_call_id: "call-1".into(),
        status: Some(status as i32),
        ..wire::ToolCallUpdate::default()
    }))
}

fn push_report() -> agent_message::Body {
    agent_message::Body::PushReport(PushReport {
        target: PushTarget::TaskBranch as i32,
        status: PushStatus::Ok as i32,
        ..PushReport::default()
    })
}

#[tokio::test]
async fn a_push_report_without_a_push_record_writes_no_push_activity() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run_id = env.running_run().await;
    let report = agent_message::Body::PushReport(PushReport {
        target: PushTarget::TaskBranch as i32,
        status: PushStatus::Ok as i32,
        commits_ahead_of_base: 1,
        ..PushReport::default()
    });

    run_session(&env, run_id, vec![hello(), msg(1, report)])
        .await
        .unwrap();

    let pushes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM transcript_items WHERE payload #> '{forgeActivity,branchPushed}' IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pushes, 0);
}

#[tokio::test]
async fn a_runtime_timing_takes_its_place_in_the_sequence_without_a_row() {
    let (env, probe) = metrics_env().await;
    let run_id = env.running_run().await;

    run_session(
        &env,
        run_id,
        vec![
            hello(),
            msg(1, timing(RuntimeOperation::Turn, 1500)),
            msg(2, text_event()),
        ],
    )
    .await
    .unwrap();

    let run = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.last_persisted_seq, 2);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM transcript_items")
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1, "only the text event is stored");
    assert_eq!(
        probe.total(
            "df.agent.runtime.duration",
            &[("operation", "turn"), ("project", "DF")]
        ),
        1.0
    );
}

#[tokio::test]
async fn every_persisted_message_is_recorded_once() {
    let (env, probe) = metrics_env().await;
    let run_id = env.running_run().await;
    let (mut session, _rx) = session_for(&env, run_id).await;
    let batch = vec![
        msg(1, tool_call(ToolCallStatus::InProgress)),
        msg(2, tool_call_update(ToolCallStatus::Completed)),
        msg(3, turn_ended_with(wire::StopReason::EndTurn)),
        msg(4, push_report()),
        msg(5, timing(RuntimeOperation::Push, 40)),
        msg(6, report(WireOutcome::Completed)),
    ];

    session.handle_batch(batch.clone()).await.unwrap();
    // A reconnect replays the batch.
    session.handle_batch(batch).await.unwrap();

    let project = ("project", "DF");
    let call = [
        ("kind", "execute"),
        ("origin", "harness"),
        ("status", "completed"),
        project,
    ];
    assert_eq!(probe.total("df.agent.tool_calls", &[]), 1.0);
    assert_eq!(probe.total("df.agent.tool_calls", &call), 1.0);
    assert_eq!(
        probe.total("df.agent.turns", &[("stop_reason", "end_turn"), project]),
        1.0
    );
    assert_eq!(
        probe.total("df.agent.tokens", &[]),
        0.0,
        "tokens come from the gateway's usage records"
    );
    assert_eq!(
        probe.total(
            "df.agent.pushes",
            &[("target", "task_branch"), ("status", "ok"), project]
        ),
        1.0
    );
    assert_eq!(
        probe.total("df.agent.runtime.duration", &[("operation", "push")]),
        1.0
    );
    assert_eq!(
        probe.total("df.runs.ended", &[("outcome", "completed"), project]),
        1.0
    );
    assert_eq!(
        probe.total("df.run.duration", &[("outcome", "completed")]),
        1.0
    );
}

#[tokio::test]
async fn a_rolled_back_batch_records_nothing_until_it_is_persisted() {
    let (env, probe) = metrics_env().await;
    let run_id = env.running_run().await;
    let (mut session, _rx) = session_for(&env, run_id).await;
    // The last statement of every batch fails, after the messages were applied.
    sqlx::raw_sql(
        "CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS
               $$ BEGIN RAISE EXCEPTION 'refused'; END $$;
             CREATE TRIGGER refuse BEFORE UPDATE OF last_persisted_seq ON runs
               FOR EACH ROW EXECUTE FUNCTION refuse();",
    )
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    let batch = vec![msg(1, report(WireOutcome::Completed))];

    assert!(session.handle_batch(batch.clone()).await.is_err());
    assert_eq!(probe.total("df.runs.ended", &[]), 0.0);

    sqlx::raw_sql("DROP TRIGGER refuse ON runs")
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    session.handle_batch(batch).await.unwrap();
    assert_eq!(
        probe.total("df.runs.ended", &[("outcome", "completed")]),
        1.0
    );
}

#[tokio::test]
async fn streams_are_counted_and_reconnects_noticed() {
    let (env, probe) = metrics_env().await;
    let run_id = env.running_run().await;

    run_session(&env, run_id, vec![hello()]).await.unwrap();
    assert_eq!(probe.total("df.agent.reconnects", &[]), 0.0);
    run_session(&env, run_id, vec![hello()]).await.unwrap();

    assert_eq!(
        probe.total("df.agent.reconnects", &[("project", "DF")]),
        1.0
    );
    assert_eq!(probe.total("df.agent.connections", &[]), 0.0);
}

#[tokio::test]
async fn a_reconnect_mid_run_summarizes_earlier_runs_only() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let run1 = env.insert_run(env.task.id, 1, "running").await;
    sqlx::query("UPDATE runs SET state = 'succeeded', harness_session_id = 'S' WHERE id = $1")
        .bind(run1.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO transcript_items (task_id, run_id, revision, first_seq, last_seq,
             schema_version, occurred_at, updated_at, kind, state, payload, text)
         VALUES ($1, $2, nextval('transcript_item_revisions'), 1, 1, 1, now(), now(),
                 'agent_message', 'complete', $3, 'earlier')",
    )
    .bind(env.task.id.as_uuid())
    .bind(run1.as_uuid())
    .bind(serde_json::json!({"agentMessage": {"messageId": "e", "content": [{"text": {"text": "earlier"}}]}}))
    .execute(&pool)
    .await
    .unwrap();
    let run2 = env.insert_run(env.task.id, 2, "connecting").await;
    env.bind_pod(run2);

    run_session(
        &env,
        run2,
        vec![
            hello(),
            msg(1, tool_call(ToolCallStatus::Pending)),
            msg(2, text_chunk("a")),
        ],
    )
    .await
    .unwrap();
    // The reconnect assigns run 2 again; the run is still active.
    let (result, sent) = run_session_with_output(
        &env,
        run2,
        vec![
            hello(),
            msg(3, tool_call_update(ToolCallStatus::Failed)),
            msg(4, text_chunk("b")),
            msg(5, report(WireOutcome::EndTurn)),
        ],
    )
    .await;
    result.unwrap();

    // The `Assign` of the reconnect has run 1's events and none of run 2's.
    let summary = sent
        .into_iter()
        .find_map(|c| match c.body {
            Some(control_message::Body::Assign(a)) => a.continuation,
            _ => None,
        })
        .expect("assign with continuation")
        .summary;
    assert!(summary.contains("Agent: earlier"), "{summary}");
    assert!(!summary.contains("Tool:"), "{summary}");
    assert!(!summary.contains("Agent: a"), "{summary}");
}
