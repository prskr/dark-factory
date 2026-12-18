//! Tests of the draft items of a stream (`specs/transcript-storage/spec.md`, "Draft items",
//! "Items frozen at run end", "Live text deltas"; `specs/agent-channel/spec.md`): acknowledgement
//! only after the draft that holds a chunk is stored, fenced writers, live text.

use df_db::notify::{CHANNEL_TRANSCRIPT_DELTA, TranscriptDelta};
use df_telemetry::testing::Probe;
use sqlx::postgres::PgListener;

use super::tests::{hello, msg, phase, session_for};
use super::*;
use crate::testing::Env;

fn chunk(seq: u64, text: &str) -> AgentMessage {
    msg(seq, chunk_body(text))
}

fn chunk_body(text: &str) -> agent_message::Body {
    agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t".into(),
        kind: Some(event::Kind::AgentMessageChunk(
            df_proto::transcript::v1::AgentMessageChunk {
                message_id: "m".into(),
                content: Some(df_proto::transcript::v1::ContentBlock::text(text)),
            },
        )),
    })
}

fn turn_ended(seq: u64, reason: df_proto::transcript::v1::StopReason) -> AgentMessage {
    msg(
        seq,
        agent_message::Body::TranscriptEvent(Event {
            schema_version: 1,
            occurred_at: None,
            turn_id: "t".into(),
            kind: Some(event::Kind::TurnEnded(
                df_proto::transcript::v1::TurnEnded {
                    stop_reason: reason as i32,
                    ..Default::default()
                },
            )),
        }),
    )
}

/// The acknowledgements the session sent so far.
fn acks(rx: &mut mpsc::Receiver<Result<ControlMessage, Status>>) -> Vec<u64> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(Result::ok)
        .filter(|message| message.body.is_none())
        .map(|message| message.ack)
        .collect()
}

/// `(state, text)` of the stored agent message items of the run.
async fn messages(pool: &sqlx::PgPool, run: df_core::RunId) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT state, COALESCE(text, '') FROM transcript_items
         WHERE run_id = $1 AND kind = 'agent_message' ORDER BY id",
    )
    .bind(run.as_uuid())
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn last_persisted(pool: &sqlx::PgPool, run: df_core::RunId) -> u64 {
    get_run(pool, run)
        .await
        .unwrap()
        .unwrap()
        .last_persisted_seq
}

async fn env_with_run() -> (Env, df_core::RunId) {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run = env.running_run().await;
    (env, run)
}

#[tokio::test]
async fn chunks_not_yet_in_the_draft_are_not_acknowledged_until_it_is_written() {
    let (env, run) = env_with_run().await;
    let (mut session, mut rx) = session_for(&env, run).await;

    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b"), chunk(3, "c")])
        .await
        .unwrap();

    // The first chunk created the row; the other two wait for the next write.
    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("streaming".into(), "a".into())]
    );
    assert_eq!(last_persisted(&env.ctx.pool, run).await, 1);
    assert_eq!(acks(&mut rx), [1]);

    assert!(session.write_due_draft().await.unwrap());

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("streaming".into(), "abc".into())]
    );
    assert_eq!(last_persisted(&env.ctx.pool, run).await, 3);
    assert_eq!(acks(&mut rx), [3]);
}

#[tokio::test]
async fn the_next_batch_after_held_chunks_is_no_gap() {
    let (env, run) = env_with_run().await;
    let (mut session, mut rx) = session_for(&env, run).await;
    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b")])
        .await
        .unwrap();

    session.handle_batch(vec![chunk(3, "c")]).await.unwrap();
    session.write_due_draft().await.unwrap();

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("streaming".into(), "abc".into())]
    );
    assert_eq!(acks(&mut rx), [1, 3]);
}

#[tokio::test]
async fn a_message_that_is_no_chunk_writes_the_held_chunks_first() {
    let (env, run) = env_with_run().await;
    let (mut session, mut rx) = session_for(&env, run).await;

    session
        .handle_batch(vec![
            chunk(1, "a"),
            chunk(2, "b"),
            msg(3, phase(RunPhase::Running)),
        ])
        .await
        .unwrap();

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("streaming".into(), "ab".into())]
    );
    assert_eq!(last_persisted(&env.ctx.pool, run).await, 3);
    assert_eq!(acks(&mut rx), [3]);
}

#[tokio::test]
async fn a_replayed_chunk_is_dropped_as_a_duplicate() {
    let (env, run) = env_with_run().await;
    let (mut session, _rx) = session_for(&env, run).await;
    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b")])
        .await
        .unwrap();

    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b")])
        .await
        .unwrap();
    session.write_due_draft().await.unwrap();

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("streaming".into(), "ab".into())]
    );
}

#[tokio::test]
async fn a_gap_after_held_chunks_closes_the_stream_with_data_loss() {
    let (env, run) = env_with_run().await;
    let (mut session, _rx) = session_for(&env, run).await;
    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b")])
        .await
        .unwrap();

    let result = session.handle_batch(vec![chunk(4, "d")]).await;

    assert_eq!(result.unwrap_err().code(), tonic::Code::DataLoss);
}

/// A session that takes over after another one: it starts from the stored sequence number and
/// the stored draft, as `run` does.
async fn takeover_session(
    env: &Env,
    run: df_core::RunId,
) -> (Session, mpsc::Receiver<Result<ControlMessage, Status>>) {
    let (mut session, rx) = session_for(env, run).await;
    let stored = last_persisted(&env.ctx.pool, run).await;
    let draft = open_draft(&env.ctx.pool, run).await.unwrap();
    session.stream = StreamState::new(stored, draft);
    (session, rx)
}

#[tokio::test]
async fn a_replica_that_takes_over_continues_the_draft_and_the_old_one_is_fenced_out() {
    let (env, run) = env_with_run().await;
    let (mut old, _old_rx) = session_for(&env, run).await;
    // The old replica holds chunks 2 and 3 and then loses its stream.
    old.handle_batch(vec![chunk(1, "a"), chunk(2, "b"), chunk(3, "c")])
        .await
        .unwrap();
    let (mut new, mut new_rx) = takeover_session(&env, run).await;

    // The runtime replays what it never got an acknowledgement for, and the turn ends.
    new.handle_batch(vec![
        chunk(2, "b"),
        chunk(3, "c"),
        chunk(4, "d"),
        turn_ended(5, df_proto::transcript::v1::StopReason::EndTurn),
    ])
    .await
    .unwrap();
    let stale = old.write_due_draft().await;

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("complete".into(), "abcd".into())]
    );
    assert_eq!(stale.unwrap_err().code(), tonic::Code::Aborted);
    assert_eq!(acks(&mut new_rx), [5]);
}

#[tokio::test]
async fn a_tool_call_request_after_held_chunks_runs_once_and_the_replay_repeats_no_chunk() {
    let (env, run) = env_with_run().await;
    let (mut first, mut first_rx) = session_for(&env, run).await;
    let call = agent_message::Body::ToolCallRequest(ToolCallRequest {
        call_id: uuid::Uuid::now_v7().to_string(),
        tool_name: "report_progress".into(),
        arguments_json: r#"{"summary":"almost done"}"#.into(),
        attachment: Vec::new().into(),
    });
    let batch = vec![
        chunk(1, "a"),
        chunk(2, "b"),
        chunk(3, "c"),
        msg(4, call.clone()),
    ];
    first.handle_batch(batch.clone()).await.unwrap();
    join_all(&mut first.tasks).await;
    // The stream breaks before the acknowledgement reaches the runtime: another replica gets
    // the replay.
    let (mut second, mut second_rx) = takeover_session(&env, run).await;

    second.handle_batch(batch).await.unwrap();
    join_all(&mut second.tasks).await;

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("streaming".into(), "abc".into())]
    );
    let results = |rx: &mut mpsc::Receiver<Result<ControlMessage, Status>>| {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(Result::ok)
            .filter(|m| matches!(m.body, Some(control_message::Body::ToolCallResult(_))))
            .count()
    };
    assert_eq!(results(&mut first_rx) + results(&mut second_rx), 1);
}

#[tokio::test]
async fn a_stale_session_that_gets_a_batch_closes_its_stream() {
    let (env, run) = env_with_run().await;
    let (mut old, _old_rx) = session_for(&env, run).await;
    old.handle_batch(vec![chunk(1, "a"), chunk(2, "b")])
        .await
        .unwrap();
    let (mut new, _new_rx) = takeover_session(&env, run).await;
    new.handle_batch(vec![chunk(2, "b"), chunk(3, "c")])
        .await
        .unwrap();
    new.write_due_draft().await.unwrap();

    let result = old.handle_batch(vec![chunk(3, "c")]).await;

    assert_eq!(result.unwrap_err().code(), tonic::Code::Aborted);
}

async fn end_outside_the_session(env: &Env, run: df_core::RunId) {
    let end = RunEnd::failure(run, RunOutcome::SandboxLost, "pod df-run-3 was evicted");
    df_orchestrator::runs::end_run(&env.ctx.pool, &end, &OrchestratorConfig::default())
        .await
        .unwrap();
}

/// An environment whose dropped-events metric a test can read.
async fn env_with_probe() -> (Env, Probe, df_core::RunId) {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    let probe = Probe::new();
    env.ctx.metrics = Arc::new(crate::Metrics::new(&probe.meter()));
    let run = env.running_run().await;
    (env, probe, run)
}

fn dropped(probe: &Probe) -> f64 {
    probe.total("df.transcript.dropped_events", &[("reason", "run_ended")])
}

#[tokio::test]
async fn a_draft_write_after_an_outside_run_end_drops_and_acknowledges_the_held_chunks() {
    let (env, probe, run) = env_with_probe().await;
    let (mut session, mut rx) = session_for(&env, run).await;
    // The first chunk creates the row; the other two are held.
    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b"), chunk(3, "c")])
        .await
        .unwrap();
    end_outside_the_session(&env, run).await;

    assert!(session.write_due_draft().await.unwrap());

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("interrupted".into(), "a".into())]
    );
    assert_eq!(last_persisted(&env.ctx.pool, run).await, 3);
    assert_eq!(acks(&mut rx), [1, 3]);
    assert_eq!(dropped(&probe), 2.0);
}

#[tokio::test]
async fn a_batch_after_an_outside_run_end_drops_the_held_chunks_and_its_own_events() {
    let (env, probe, run) = env_with_probe().await;
    let (mut session, mut rx) = session_for(&env, run).await;
    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b"), chunk(3, "c")])
        .await
        .unwrap();
    end_outside_the_session(&env, run).await;
    // The session has not seen the end.
    session.stream.stored = last_persisted(&env.ctx.pool, run).await;

    session.handle_batch(vec![chunk(4, "d")]).await.unwrap();

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("interrupted".into(), "a".into())]
    );
    assert_eq!(last_persisted(&env.ctx.pool, run).await, 4);
    assert_eq!(acks(&mut rx), [1, 4]);
    // Two chunks held, one event of the batch.
    assert_eq!(dropped(&probe), 3.0);
}

#[tokio::test]
async fn a_sandbox_lost_marks_the_streaming_message_interrupted_and_adds_the_notice() {
    let (env, run) = env_with_run().await;
    let (mut session, _rx) = session_for(&env, run).await;
    session.handle_batch(vec![chunk(1, "a")]).await.unwrap();

    end_outside_the_session(&env, run).await;

    let notice: String = sqlx::query_scalar(
        "SELECT payload #>> '{notice,message}' FROM transcript_items WHERE kind = 'notice'",
    )
    .fetch_one(&env.ctx.pool)
    .await
    .unwrap();
    assert_eq!(notice, "Sandbox lost: pod df-run-3 was evicted");
}

#[tokio::test]
async fn an_event_after_the_run_ended_is_acknowledged_and_dropped() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    let probe = Probe::new();
    env.ctx.metrics = Arc::new(crate::Metrics::new(&probe.meter()));
    let run = env.running_run().await;
    let (mut session, mut rx) = session_for(&env, run).await;
    session.handle_batch(vec![chunk(1, "a")]).await.unwrap();
    end_outside_the_session(&env, run).await;
    let before = messages(&env.ctx.pool, run).await;

    // The session has not seen the end: it stored seq 1, the database says the run ended.
    session.stream.stored = last_persisted(&env.ctx.pool, run).await;
    session.handle_batch(vec![chunk(2, "late")]).await.unwrap();

    assert_eq!(messages(&env.ctx.pool, run).await, before);
    assert_eq!(acks(&mut rx), [1, 2]);
    assert_eq!(
        probe.total("df.transcript.dropped_events", &[("reason", "run_ended")]),
        1.0
    );
}

#[tokio::test]
async fn a_push_report_after_an_outside_run_end_is_applied_and_acknowledged_once() {
    let (env, run) = env_with_run().await;
    let (mut session, mut rx) = session_for(&env, run).await;
    session.handle_batch(vec![chunk(1, "a")]).await.unwrap();
    end_outside_the_session(&env, run).await;
    session.stream.stored = last_persisted(&env.ctx.pool, run).await;
    let push = agent_message::Body::PushReport(PushReport {
        target: PushTarget::TaskBranch as i32,
        status: PushStatus::Ok as i32,
        commits_ahead_of_base: 1,
        ..PushReport::default()
    });

    // Replayed once: the second delivery is a duplicate.
    session
        .handle_batch(vec![msg(2, push.clone()), chunk(3, "late")])
        .await
        .unwrap();
    session
        .handle_batch(vec![msg(2, push), chunk(3, "late")])
        .await
        .unwrap();

    assert_eq!(last_persisted(&env.ctx.pool, run).await, 3);
    assert_eq!(acks(&mut rx), [1, 3]);
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind = 'pr.sync'")
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(jobs, 1, "the push report took effect once");
}

#[tokio::test]
async fn a_factory_tool_call_after_an_outside_run_end_is_refused_and_acknowledged_once() {
    let (env, run) = env_with_run().await;
    let (mut session, mut rx) = session_for(&env, run).await;
    session.handle_batch(vec![chunk(1, "a")]).await.unwrap();
    end_outside_the_session(&env, run).await;
    session.stream.stored = last_persisted(&env.ctx.pool, run).await;
    let call = agent_message::Body::ToolCallRequest(ToolCallRequest {
        call_id: uuid::Uuid::now_v7().to_string(),
        tool_name: "write_artifact".into(),
        arguments_json: r#"{"name":"late.md","content":"too late"}"#.into(),
        attachment: Vec::new().into(),
    });

    session
        .handle_batch(vec![msg(2, call.clone())])
        .await
        .unwrap();
    session.handle_batch(vec![msg(2, call)]).await.unwrap();
    join_all(&mut session.tasks).await;

    // The ended run takes no artifact: no control-plane item of the run, one answer, one ack.
    let items: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM transcript_items WHERE run_id = $1 AND kind = 'factory_activity'",
    )
    .bind(run.as_uuid())
    .fetch_one(&env.ctx.pool)
    .await
    .unwrap();
    assert_eq!(items, 0);
    assert_eq!(last_persisted(&env.ctx.pool, run).await, 2);
    let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(Result::ok)
        .collect();
    let results: Vec<_> = sent
        .iter()
        .filter_map(|m| match &m.body {
            Some(control_message::Body::ToolCallResult(result)) => Some(result.is_error),
            _ => None,
        })
        .collect();
    assert_eq!(results, [true]);
    assert_eq!(
        sent.iter()
            .filter(|m| m.body.is_none())
            .map(|m| m.ack)
            .collect::<Vec<_>>(),
        [1, 2]
    );
}

#[tokio::test]
async fn sign_requests_between_held_chunks_are_not_counted_as_dropped_events() {
    let (env, probe, run) = env_with_probe().await;
    let (mut session, _rx) = session_for(&env, run).await;
    let sign = agent_message::Body::SignRequest(df_proto::agent::v1::SignRequest {
        request_id: "r-1".into(),
        payload: Vec::new().into(),
    });
    session
        .handle_batch(vec![
            chunk(1, "a"),
            chunk(2, "b"),
            msg(0, sign.clone()),
            chunk(3, "c"),
            msg(0, sign),
        ])
        .await
        .unwrap();
    join_all(&mut session.tasks).await;
    end_outside_the_session(&env, run).await;

    session.write_due_draft().await.unwrap();

    // Chunks 2 and 3 were held.
    assert_eq!(dropped(&probe), 2.0);
}

#[tokio::test]
async fn a_cancelled_turn_marks_the_streaming_message_interrupted() {
    let (env, run) = env_with_run().await;
    let (mut session, _rx) = session_for(&env, run).await;

    session
        .handle_batch(vec![
            chunk(1, "partial"),
            turn_ended(2, df_proto::transcript::v1::StopReason::Cancelled),
        ])
        .await
        .unwrap();

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("interrupted".into(), "partial".into())]
    );
}

#[tokio::test]
async fn a_normal_turn_end_completes_the_message() {
    let (env, run) = env_with_run().await;
    let (mut session, _rx) = session_for(&env, run).await;

    session
        .handle_batch(vec![
            chunk(1, "done"),
            turn_ended(2, df_proto::transcript::v1::StopReason::EndTurn),
        ])
        .await
        .unwrap();

    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("complete".into(), "done".into())]
    );
}

#[tokio::test]
async fn a_nul_in_agent_text_is_stored_and_published_as_the_replacement_character() {
    let (env, run) = env_with_run().await;
    let mut listener = PgListener::connect_with(&env.ctx.pool).await.unwrap();
    listener.listen(CHANNEL_TRANSCRIPT_DELTA).await.unwrap();
    let (mut session, mut rx) = session_for(&env, run).await;

    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b\0c")])
        .await
        .unwrap();
    session.publish_deltas().await;
    session.write_due_draft().await.unwrap();

    assert_eq!(messages(&env.ctx.pool, run).await[0].1, "ab\u{FFFD}c");
    assert_eq!(acks(&mut rx), [1, 2]);
    let delta: TranscriptDelta =
        serde_json::from_str(listener.recv().await.unwrap().payload()).unwrap();
    assert_eq!((delta.offset, delta.delta.as_str()), (1, "b\u{FFFD}c"));
}

/// The deltas published within `wait`.
async fn deltas(listener: &mut PgListener, wait: Duration) -> Vec<(usize, String, usize)> {
    let mut out = Vec::new();
    while let Ok(Ok(note)) = tokio::time::timeout(wait, listener.recv()).await {
        let size = note.payload().len();
        let delta: TranscriptDelta = serde_json::from_str(note.payload()).unwrap();
        out.push((delta.offset, delta.delta, size));
    }
    out
}

/// A session served over a channel, as `run` serves a stream.
struct Served {
    inbound: mpsc::Sender<Result<AgentMessage, Status>>,
    out: mpsc::Receiver<Result<ControlMessage, Status>>,
    task: tokio::task::JoinHandle<Result<(), Status>>,
    _stop: watch::Sender<bool>,
}

impl Served {
    /// Starts `run` and waits until its handshake is sent.
    async fn start(env: &Env, run_id: df_core::RunId) -> Self {
        let row = get_run(&env.ctx.pool, run_id).await.unwrap().unwrap();
        let (out_tx, mut out) = mpsc::channel(64);
        let (inbound, inbound_rx) = mpsc::channel(256);
        let (stop_tx, stop) = watch::channel(false);
        let task = tokio::spawn(run(
            env.ctx.clone(),
            row,
            tokio_stream::wrappers::ReceiverStream::new(inbound_rx),
            out_tx,
            stop,
        ));
        inbound.send(Ok(hello())).await.unwrap();
        out.recv().await.expect("the handshake").unwrap();
        Self {
            inbound,
            out,
            task,
            _stop: stop_tx,
        }
    }

    async fn send(&self, messages: Vec<AgentMessage>) {
        for message in messages {
            self.inbound.send(Ok(message)).await.unwrap();
        }
    }

    /// The next acknowledgement.
    async fn next_ack(&mut self) -> u64 {
        loop {
            let message = settle(|| self.out.try_recv().ok()).await.unwrap();
            if message.body.is_none() {
                return message.ack;
            }
        }
    }

    /// Ends the stream and waits for the session.
    async fn finish(self) {
        drop(self.inbound);
        settle(|| self.task.is_finished().then_some(())).await;
        self.task.await.unwrap().unwrap();
    }
}

/// Polls `probe` until it answers, without ever blocking the runtime: a paused clock
/// advances by itself while every task waits (also for the database), so the test would jump
/// over its own deadlines. Fails after 30 s of real time.
async fn settle<T>(mut probe: impl FnMut() -> Option<T>) -> T {
    let give_up = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(std::time::Instant::now() < give_up, "nothing happened");
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn held_chunks_are_stored_and_acknowledged_by_the_draft_timer_when_nothing_else_arrives() {
    let (env, run) = env_with_run().await;
    let mut served = Served::start(&env, run).await;
    tokio::time::pause();

    served
        .send(vec![chunk(1, "a"), chunk(2, "b"), chunk(3, "c")])
        .await;
    let first = served.next_ack().await;
    // Nothing else arrives: only the timer of the serve loop can store the rest.
    // A millisecond more: the timer wheel rounds a deadline up to the next one.
    tokio::time::advance(drafts::DRAFT_INTERVAL + Duration::from_millis(1)).await;
    let second = served.next_ack().await;
    // Real time again: the checks below wait for the database.
    tokio::time::resume();

    assert_eq!((first, second), (1, 3));
    assert_eq!(
        messages(&env.ctx.pool, run).await,
        [("streaming".into(), "abc".into())]
    );
    // Another replica that takes over finds the draft with the text.
    let draft = open_draft(&env.ctx.pool, run).await.unwrap().unwrap();
    assert_eq!(draft.built.text().as_deref(), Some("abc"));
    served.finish().await;
}

#[tokio::test]
async fn a_fast_stream_is_published_in_at_most_one_notification_per_interval() {
    let (env, run) = env_with_run().await;
    let mut listener = PgListener::connect_with(&env.ctx.pool).await.unwrap();
    listener.listen(CHANNEL_TRANSCRIPT_DELTA).await.unwrap();
    let served = Served::start(&env, run).await;
    tokio::time::pause();

    // 100 chunks within one second, one every 10 ms.
    for seq in 1..=100 {
        served.send(vec![chunk(seq, "x")]).await;
        tokio::time::advance(Duration::from_millis(10)).await;
    }
    tokio::time::advance(drafts::DRAFT_INTERVAL).await;
    served.finish().await;
    tokio::time::resume();

    let published = deltas(&mut listener, Duration::from_millis(300)).await;
    assert!(
        published.len() <= 7,
        "{} notifications: {published:?}",
        published.len()
    );
    let joined: usize = published.iter().map(|(_, delta, _)| delta.len()).sum();
    assert_eq!(joined, 99, "every byte but the first chunk, once");
}

#[tokio::test]
async fn live_text_held_in_a_batch_is_published_before_the_draft_write_that_contains_it() {
    let (env, run) = env_with_run().await;
    let mut listener = PgListener::connect_with(&env.ctx.pool).await.unwrap();
    listener.listen(CHANNEL_TRANSCRIPT_DELTA).await.unwrap();
    let (mut session, _rx) = session_for(&env, run).await;

    // The batch writes the held chunks (a message that is no chunk follows) before any delta
    // deadline passed.
    session
        .handle_batch(vec![
            chunk(1, "a"),
            chunk(2, "b"),
            chunk(3, "c"),
            msg(4, phase(RunPhase::Running)),
        ])
        .await
        .unwrap();

    let published = deltas(&mut listener, Duration::from_millis(300)).await;
    assert_eq!(
        published
            .iter()
            .map(|d| (d.0, d.1.as_str()))
            .collect::<Vec<_>>(),
        [(1, "bc")]
    );
    assert_eq!(messages(&env.ctx.pool, run).await[0].1, "abc");
}

#[tokio::test]
async fn live_text_held_for_the_draft_timer_is_published_before_the_draft_write_that_contains_it() {
    let (env, run) = env_with_run().await;
    let mut listener = PgListener::connect_with(&env.ctx.pool).await.unwrap();
    listener.listen(CHANNEL_TRANSCRIPT_DELTA).await.unwrap();
    let (mut session, _rx) = session_for(&env, run).await;
    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, "b"), chunk(3, "c")])
        .await
        .unwrap();

    // The draft write comes before the delta deadline of 150 ms.
    session.write_due_draft().await.unwrap();

    let published = deltas(&mut listener, Duration::from_millis(300)).await;
    assert_eq!(
        published
            .iter()
            .map(|d| (d.0, d.1.as_str()))
            .collect::<Vec<_>>(),
        [(1, "bc")]
    );
    assert_eq!(messages(&env.ctx.pool, run).await[0].1, "abc");
}

#[tokio::test]
async fn a_large_chunk_is_published_in_several_notifications_below_the_limit() {
    let (env, run) = env_with_run().await;
    let mut listener = PgListener::connect_with(&env.ctx.pool).await.unwrap();
    listener.listen(CHANNEL_TRANSCRIPT_DELTA).await.unwrap();
    let (mut session, _rx) = session_for(&env, run).await;
    let big = "é".repeat(10_000);

    session
        .handle_batch(vec![chunk(1, "a"), chunk(2, &big)])
        .await
        .unwrap();
    session.publish_deltas().await;

    let published = deltas(&mut listener, Duration::from_millis(300)).await;
    assert!(published.len() >= 3, "{}", published.len());
    assert!(published.iter().all(|(_, _, size)| *size < 8000));
    let joined: String = published
        .iter()
        .map(|(_, delta, _)| delta.as_str())
        .collect();
    assert_eq!(joined, big);
    assert_eq!(published[0].0, 1);
}

#[tokio::test]
async fn a_message_beyond_one_mebibyte_is_truncated_and_acknowledged() {
    let (env, run) = env_with_run().await;
    let (mut session, mut rx) = session_for(&env, run).await;
    let mib = "a".repeat(1024 * 1024);

    session
        .handle_batch(vec![chunk(1, &mib), chunk(2, &mib), chunk(3, &mib)])
        .await
        .unwrap();
    session.write_due_draft().await.unwrap();

    let (len, truncated): (i32, bool) = sqlx::query_as(
        "SELECT length(text), (payload ->> 'truncated')::boolean FROM transcript_items
         WHERE kind = 'agent_message'",
    )
    .fetch_one(&env.ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        (usize::try_from(len).unwrap(), truncated),
        (mib.len(), true)
    );
    assert_eq!(acks(&mut rx).last(), Some(&3));
}
