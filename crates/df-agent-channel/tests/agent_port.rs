//! The agent port end to end: a real tonic server with mTLS, a scripted runtime client, the
//! fakes of `df-core` and a PostgreSQL database per test.

#![expect(
    clippy::disallowed_methods,
    reason = "the tests read and seed the database directly (AGENTS.md, \"Database access\")"
)]
#![expect(
    clippy::too_many_lines,
    reason = "scenario tests set up and check a whole run"
)]
#![expect(
    clippy::unwrap_used,
    reason = "helper functions of an integration test"
)]

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use df_agent_channel::ChannelContext;
use df_agent_channel::testing::{Env, POD_SAN, RuntimeClient, TestServer};
use df_core::testing::{FakeSandboxProvider, SandboxCall};
use df_core::{PeerIdentity, RunId, RunOutcome, RunState};
use df_db::notify::Notifier;
use df_orchestrator::OrchestratorConfig;
use df_proto::agent::v1::RunOutcome as WireOutcome;
use df_proto::agent::v1::{
    AgentMessage, PhaseChanged, Prompt, Prompts, PushReport, PushStatus, PushTarget, RunPhase,
    RunReport, RuntimeOperation, RuntimeTiming, SignRequest, ToolCallRequest, agent_message,
    control_message, harness, sign_response,
};
use df_proto::transcript::v1::{
    AgentMessageChunk, ContentBlock, Event, TurnEnded, UserMessage, content_block, event,
};
use df_tls::testing::{ClientCert, TestPki};
use sqlx::PgPool;
use tokio::sync::broadcast::error::RecvError;
use tonic::Code;

struct Harness {
    env: Env,
    pki: TestPki,
    client: ClientCert,
    server: TestServer,
    run_id: RunId,
}

impl Harness {
    async fn start(pool: PgPool) -> anyhow::Result<Self> {
        Self::start_with(pool, Arc::default()).await
    }

    /// Like [`Harness::start`], recording metrics into `metrics`.
    async fn start_with(
        pool: PgPool,
        metrics: Arc<df_agent_channel::Metrics>,
    ) -> anyhow::Result<Self> {
        let mut env = Env::new(pool).await;
        env.ctx.metrics = metrics;
        let run_id = env.running_run().await;
        let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
        let client = pki.pod_client(POD_SAN).map_err(anyhow::Error::from_boxed)?;
        let server = TestServer::start(env.ctx.clone(), &pki).await?;
        Ok(Self {
            env,
            pki,
            client,
            server,
            run_id,
        })
    }

    async fn connect(&self) -> anyhow::Result<RuntimeClient> {
        let channel = self.server.channel(&self.pki, Some(&self.client)).await?;
        Ok(RuntimeClient::open(channel).await?)
    }

    /// Connects and completes the handshake; returns everything the server sent after Hello.
    async fn handshake(&self) -> anyhow::Result<(RuntimeClient, Vec<control_message::Body>)> {
        let mut runtime = self.connect().await?;
        let ack = runtime.hello().await?;
        let mut bodies = vec![ack.body.expect("HelloAck")];
        // HelloAck, Assign, then one prompt batch for the assignment.
        let rest = runtime
            .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
            .await?;
        bodies.extend(rest.into_iter().filter_map(|m| m.body));
        Ok((runtime, bodies))
    }
}

fn agent_text(t: &str) -> agent_message::Body {
    agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::AgentMessageChunk(AgentMessageChunk {
            message_id: "m1".into(),
            content: Some(ContentBlock::text(t)),
        })),
    })
}

fn user_message(prompt: &Prompt) -> agent_message::Body {
    agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::UserMessage(UserMessage {
            prompt_id: prompt.prompt_id.clone(),
            author: prompt.author.clone(),
            content: prompt.content.clone(),
        })),
    })
}

/// The end of the turn `turn_id` as the runtime reports it.
fn turn_ended(turn_id: &str) -> agent_message::Body {
    agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: turn_id.into(),
        kind: Some(event::Kind::TurnEnded(TurnEnded::default())),
    })
}

/// The only prompt of `batch`; `what` names it in the failure.
fn one_prompt<'a>(batch: &'a Prompts, what: &str) -> anyhow::Result<&'a Prompt> {
    let [prompt] = batch.prompts.as_slice() else {
        anyhow::bail!("expected one {what}");
    };
    Ok(prompt)
}

fn run_report(outcome: WireOutcome) -> agent_message::Body {
    agent_message::Body::RunReport(RunReport {
        outcome: outcome as i32,
        harness_session_id: "session-1".into(),
        ..RunReport::default()
    })
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

/// How long a test waits for an asynchronous effect before it fails.
const WAIT: Duration = Duration::from_secs(30);

/// Waits until `check` holds; the database is the observable of an asynchronous effect and every
/// change of it is announced by a notification, so the wait ends with the first one that makes
/// `check` true.
async fn eventually<F, Fut>(notifier: &Notifier, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    // Subscribed before the first check, so no change falls between the two.
    let mut notifications = notifier.subscribe();
    let reached = tokio::time::timeout(WAIT, async {
        loop {
            if check().await {
                return true;
            }
            // A lagging receiver only missed notifications; the next check sees their effect.
            if let Err(RecvError::Closed) = notifications.recv().await {
                return false;
            }
        }
    })
    .await;
    assert_eq!(reached, Ok(true), "condition not reached in time");
}

/// Waits until the calls the fake sandbox provider recorded satisfy `done`.
async fn provider_calls(provider: &FakeSandboxProvider, done: impl Fn(&[SandboxCall]) -> bool) {
    let reached = tokio::time::timeout(WAIT, provider.wait_for_calls(done)).await;
    assert!(reached.is_ok(), "sandbox call not made in time");
}

/// The count of `Provision` calls in `calls`.
fn provisions(calls: &[SandboxCall]) -> usize {
    calls
        .iter()
        .filter(|c| matches!(c, SandboxCall::Provision(_)))
        .count()
}

// --- 1. Agent port and identity -------------------------------------------------------------

#[tokio::test]
async fn client_with_a_certificate_of_the_instance_ca_completes_the_handshake() -> anyhow::Result<()>
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool).await?;
    let mut runtime = h.connect().await?;
    let ack = runtime.hello().await?;
    assert!(
        matches!(ack.body, Some(control_message::Body::HelloAck(a)) if a.run_id == h.run_id.to_string())
    );
    Ok(())
}

#[tokio::test]
async fn tls_handshake_fails_without_a_client_certificate() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool).await?;
    // TLS 1.3 reports a rejected client certificate on first use of the connection.
    let outcome = match h.server.channel(&h.pki, None).await {
        Err(_) => Err(()),
        Ok(channel) => RuntimeClient::open(channel)
            .await
            .map(|_| ())
            .map_err(|_error| ()),
    };
    assert!(outcome.is_err());
    Ok(())
}

#[tokio::test]
async fn tls_handshake_fails_with_a_certificate_from_another_ca() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool).await?;
    let rogue = TestPki::rogue_client(POD_SAN).map_err(anyhow::Error::from_boxed)?;
    let outcome = match h.server.channel(&h.pki, Some(&rogue)).await {
        Err(_) => Err(()),
        Ok(channel) => RuntimeClient::open(channel)
            .await
            .map(|_| ())
            .map_err(|_error| ()),
    };
    assert!(outcome.is_err());
    Ok(())
}

#[tokio::test]
async fn message_over_16_mib_fails_with_resource_exhausted() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool).await?;
    let (mut runtime, _) = h.handshake().await?;
    let huge = "x".repeat(20 * 1024 * 1024);
    runtime.send(agent_text(&huge)).await;
    let status = runtime.recv().await.expect_err("stream must fail");
    assert_eq!(status.code(), Code::ResourceExhausted);
    Ok(())
}

#[tokio::test]
async fn valid_certificate_from_another_ip_is_unauthenticated() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let run_id = env.insert_run(env.task.id, 1, "connecting").await;
    // The provider only knows the pod at another address: a stolen key used elsewhere.
    env.provider.bind_identity(
        PeerIdentity {
            uri_san: POD_SAN.into(),
            peer_ip: IpAddr::V4(Ipv4Addr::new(10, 9, 9, 9)),
        },
        run_id,
    );
    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let client = pki.pod_client(POD_SAN).map_err(anyhow::Error::from_boxed)?;
    let server = TestServer::start(env.ctx.clone(), &pki).await?;
    let channel = server.channel(&pki, Some(&client)).await?;
    let err = RuntimeClient::open(channel)
        .await
        .err()
        .expect("must be rejected");
    assert_eq!(err.code(), Code::Unauthenticated);
    Ok(())
}

#[tokio::test]
async fn pod_of_a_finished_run_is_unauthenticated() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(h.run_id.as_uuid())
        .execute(&pool)
        .await?;
    let err = h.connect().await.err().expect("must be rejected");
    assert_eq!(
        err.downcast_ref::<tonic::Status>().map(tonic::Status::code),
        Some(Code::Unauthenticated)
    );
    Ok(())
}

// --- 2. Protocol session --------------------------------------------------------------------

#[tokio::test]
async fn first_connect_receives_ack_assign_and_the_assignment_prompt() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool).await?;
    let (_runtime, bodies) = h.handshake().await?;

    let [
        control_message::Body::HelloAck(ack),
        control_message::Body::Assign(assign),
        control_message::Body::Prompts(batch),
    ] = bodies.as_slice()
    else {
        anyhow::bail!("unexpected handshake: {bodies:?}");
    };
    let prompt = one_prompt(batch, "assignment prompt")?;
    assert_eq!(
        (ack.run_id.as_str(), ack.last_persisted_seq),
        (h.run_id.to_string().as_str(), 0)
    );
    let Some(harness::Kind::Acp(acp)) = assign.harness.as_ref().and_then(|h| h.kind.as_ref())
    else {
        anyhow::bail!("no ACP harness");
    };
    assert_eq!(acp.env["CLAUDE_CODE_OAUTH_TOKEN"], "df-placeholder");
    assert!(acp.env["ANTHROPIC_BASE_URL"].ends_with("/inference"));
    assert_eq!(acp.env["NODE_EXTRA_CA_CERTS"], "/run/factory/ca/ca.crt");
    assert!(
        !format!("{bodies:?}").contains("claude-secret-value"),
        "no model credential reaches the sandbox"
    );
    assert_eq!(
        assign.workspace.as_ref().expect("workspace").task_branch,
        "factory/task/DF-1"
    );
    assert_eq!(assign.tools.len(), 24);
    let Some(content_block::Kind::Text(t)) = &prompt.content[0].kind else {
        anyhow::bail!("no text")
    };
    assert!(t.text.starts_with("# Fix login"));
    Ok(())
}

#[tokio::test]
async fn a_first_message_other_than_hello_is_a_failed_precondition() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool).await?;
    let mut runtime = h.connect().await?;
    runtime.send(agent_text("too early")).await;
    assert_eq!(
        runtime.recv().await.expect_err("closed").code(),
        Code::FailedPrecondition
    );
    Ok(())
}

#[tokio::test]
async fn replayed_messages_are_dropped_and_the_ack_covers_the_batch() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut first, _) = h.handshake().await?;
    for i in 1..=7 {
        first.send(agent_text(&format!("m{i}"))).await;
    }
    first.recv_until(|m| m.ack == 7).await?;
    drop(first);

    let mut second = h.connect().await?;
    let ack = second.hello().await?;
    assert!(
        matches!(ack.body, Some(control_message::Body::HelloAck(a)) if a.last_persisted_seq == 7)
    );
    second
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    // The runtime replays from its outbox: 5-9 while 5-7 are already stored.
    for seq in 5..=9 {
        second
            .send_raw(AgentMessage {
                seq,
                body: Some(agent_text(&format!("m{seq}"))),
            })
            .await;
    }
    second.recv_until(|m| m.ack == 9).await?;
    // The chunks join into one message; each text is in it once.
    let text: String = sqlx::query_scalar("SELECT text FROM transcript_items")
        .fetch_one(&pool)
        .await?;
    assert_eq!(text, "m1m2m3m4m5m6m7m8m9");
    Ok(())
}

#[tokio::test]
async fn a_timing_sent_while_the_stream_was_down_is_replayed_and_recorded_once()
-> anyhow::Result<()> {
    let probe = df_telemetry::testing::Probe::new();
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let metrics = Arc::new(df_agent_channel::Metrics::new(&probe.meter()));
    let h = Harness::start_with(pool, metrics).await?;
    // The first stream is gone before the runtime's timing (seq 1) reached the control plane.
    drop(h.handshake().await?);

    let mut second = h.connect().await?;
    let ack = second.hello().await?;
    assert!(
        matches!(ack.body, Some(control_message::Body::HelloAck(a)) if a.last_persisted_seq == 0)
    );
    second
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    let timing = || {
        agent_message::Body::RuntimeTiming(RuntimeTiming {
            operation: RuntimeOperation::Turn as i32,
            duration_ms: 1500,
            ok: true,
        })
    };
    for _ in 0..2 {
        second
            .send_raw(AgentMessage {
                seq: 1,
                body: Some(timing()),
            })
            .await;
    }
    second
        .send_raw(AgentMessage {
            seq: 2,
            body: Some(agent_text("after")),
        })
        .await;
    // A batch is recorded before it is acknowledged.
    second.recv_until(|m| m.ack == 2).await?;
    assert_eq!(
        probe.total("df.agent.runtime.duration", &[("operation", "turn")]),
        1.0
    );
    Ok(())
}

#[tokio::test]
async fn a_sequence_gap_closes_the_stream_with_data_loss() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, _) = h.handshake().await?;
    for i in 1..=10 {
        runtime.send(agent_text(&format!("m{i}"))).await;
    }
    runtime.recv_until(|m| m.ack == 10).await?;
    runtime
        .send_raw(AgentMessage {
            seq: 12,
            body: Some(agent_text("skipped 11")),
        })
        .await;
    let status = runtime.recv().await.expect_err("closed");
    assert_eq!(status.code(), Code::DataLoss);
    let text: String = sqlx::query_scalar("SELECT text FROM transcript_items")
        .fetch_one(&pool)
        .await?;
    assert_eq!(text, "m1m2m3m4m5m6m7m8m9m10");
    Ok(())
}

#[tokio::test]
async fn reconnect_to_another_replica_resends_assign_and_unconfirmed_prompts() -> anyhow::Result<()>
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut first, bodies_a) = h.handshake().await?;
    let [
        control_message::Body::HelloAck(_),
        control_message::Body::Assign(assign_a),
        control_message::Body::Prompts(batch_a),
    ] = bodies_a.as_slice()
    else {
        anyhow::bail!("unexpected handshake: {bodies_a:?}");
    };
    let assignment = one_prompt(batch_a, "assignment prompt")?;

    df_db::queue_message(
        &pool,
        h.env.task.id,
        h.env.human(),
        vec![ContentBlock::text("also add a test")],
    )
    .await?;
    let turn_end_seq = first.send(turn_ended("t1")).await;
    first.recv_until(|m| m.ack == turn_end_seq).await?;
    let forwarded = first
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    let Some(control_message::Body::Prompts(batch)) =
        forwarded.last().and_then(|m| m.body.as_ref())
    else {
        anyhow::bail!("no follow-up prompt");
    };
    let follow_up = one_prompt(batch, "follow-up prompt")?;
    assert_ne!(assignment.prompt_id, follow_up.prompt_id);
    assert_eq!(follow_up.content, [ContentBlock::text("also add a test")]);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM transcript_items WHERE kind = 'user_message'"
        )
        .await,
        0
    );
    drop(first);

    let replica_b = TestServer::start(h.env.other_replica().await, &h.pki).await?;
    let channel = replica_b.channel(&h.pki, Some(&h.client)).await?;
    let mut runtime = RuntimeClient::open(channel).await?;
    runtime.hello().await?;
    let rest = runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    let bodies_b: Vec<_> = rest.into_iter().filter_map(|m| m.body).collect();

    let [
        control_message::Body::Assign(assign_b),
        control_message::Body::Prompts(batch_b),
    ] = bodies_b.as_slice()
    else {
        anyhow::bail!("unexpected reconnect: {bodies_b:?}");
    };
    assert_eq!(assign_a, assign_b);
    assert_eq!(batch_b.prompts, [assignment.clone(), follow_up.clone()]);
    Ok(())
}

#[tokio::test]
async fn prompt_queued_during_a_run_is_delivered_and_not_resent_once_confirmed()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, bodies) = h.handshake().await?;
    let control_message::Body::Prompts(batch) = &bodies[2] else {
        anyhow::bail!("no prompt")
    };
    let assignment = one_prompt(batch, "assignment prompt")?;

    // The assignment prompt is confirmed by the transcript and its turn ends, then a follow-up
    // is queued.
    runtime
        .send(agent_message::Body::TranscriptEvent(Event {
            schema_version: 1,
            occurred_at: None,
            turn_id: "t1".into(),
            kind: Some(event::Kind::UserMessage(UserMessage {
                prompt_id: assignment.prompt_id.clone(),
                author: assignment.author.clone(),
                content: assignment.content.clone(),
            })),
        }))
        .await;
    runtime.send(turn_ended("t1")).await;
    runtime.recv_until(|m| m.ack == 2).await?;
    df_db::queue_message(
        &pool,
        h.env.task.id,
        df_core::Principal::system("test"),
        vec![ContentBlock::text("also add a test")],
    )
    .await?;
    let msgs = runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    let Some(control_message::Body::Prompts(batch)) = msgs.last().and_then(|m| m.body.clone())
    else {
        anyhow::bail!("no follow-up prompt");
    };
    let follow_up = one_prompt(&batch, "follow-up prompt")?;
    assert_ne!(follow_up.prompt_id, assignment.prompt_id);

    // After a reconnect only the unconfirmed follow-up is sent again.
    drop(runtime);
    let (_again, bodies) = h.handshake().await?;
    let prompts: Vec<_> = bodies
        .iter()
        .filter_map(|b| match b {
            control_message::Body::Prompts(batch) => Some(batch.prompts.as_slice()),
            _ => None,
        })
        .flatten()
        .map(|prompt| prompt.prompt_id.clone())
        .collect();
    assert_eq!(
        prompts.as_slice(),
        std::slice::from_ref(&follow_up.prompt_id)
    );
    Ok(())
}

#[tokio::test]
async fn cancel_is_sent_when_the_wall_clock_budget_and_grace_are_over() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut env = Env::new(pool).await;
    let mut config = OrchestratorConfig::default();
    config.runs.max_wall_clock_seconds = 0;
    config.runs.cancel_grace_seconds = 0;
    env.ctx.orch.config = Arc::new(config);
    let run_id = env.running_run().await;
    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let client = pki.pod_client(POD_SAN).map_err(anyhow::Error::from_boxed)?;
    let server = TestServer::start(env.ctx.clone(), &pki).await?;
    let mut runtime = RuntimeClient::open(server.channel(&pki, Some(&client)).await?).await?;
    runtime.hello().await?;
    runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Cancel(_))))
        .await?;
    let _ = run_id;
    Ok(())
}

#[tokio::test]
async fn a_message_with_an_unknown_body_keeps_its_place_in_the_sequence() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, _) = h.handshake().await?;
    // seq 1 carries a body variant this version does not know (decoded as no body).
    runtime.send_raw(AgentMessage { seq: 1, body: None }).await;
    runtime
        .send_raw(AgentMessage {
            seq: 2,
            body: Some(agent_text("after")),
        })
        .await;
    runtime.recv_until(|m| m.ack == 2).await?;
    assert_eq!(
        count(&pool, "SELECT count(*) FROM transcript_items").await,
        1
    );
    Ok(())
}

#[tokio::test]
async fn a_context_usage_sent_while_the_stream_was_down_is_replayed_and_stored_once()
-> anyhow::Result<()> {
    let usage = |used| {
        agent_message::Body::ContextUsage(df_proto::agent::v1::ContextUsage {
            used,
            size: 200_000,
        })
    };
    let stored = |pool: PgPool| async move { count(&pool, "SELECT context_used FROM runs").await };
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut first, _) = h.handshake().await?;
    first.send(usage(1_000)).await;
    first.send(usage(2_000)).await;
    first.recv_until(|m| m.ack == 2).await?;
    drop(first);

    let mut second = h.connect().await?;
    second.hello().await?;
    second
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    // The runtime replays seq 1, which is stored already: it must not replace the newer value.
    for (seq, body) in [(1, usage(1_000)), (3, agent_text("after"))] {
        second
            .send_raw(AgentMessage {
                seq,
                body: Some(body),
            })
            .await;
    }
    second.recv_until(|m| m.ack == 3).await?;
    assert_eq!(stored(pool).await, 2_000);
    Ok(())
}

#[tokio::test]
async fn replayed_events_do_not_move_their_blobs_again() -> anyhow::Result<()> {
    use df_proto::transcript::v1::{BlobData, ImageContent, blob_data};

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let image = agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t".into(),
        kind: Some(event::Kind::AgentMessageChunk(AgentMessageChunk {
            message_id: "m".into(),
            content: Some(ContentBlock {
                kind: Some(content_block::Kind::Image(ImageContent {
                    mime_type: "image/png".into(),
                    data: Some(BlobData {
                        source: Some(blob_data::Source::Inline(bytes::Bytes::from_static(b"png"))),
                    }),
                })),
                ..Default::default()
            }),
        })),
    });
    let (mut first, _) = h.handshake().await?;
    first.send(image.clone()).await;
    first.recv_until(|m| m.ack == 1).await?;
    assert_eq!(count(&pool, "SELECT count(*) FROM blobs").await, 1);
    drop(first);

    // After a reconnect the runtime replays seq 1; its blob must not be written again. The
    // references go first: a blob a reference names cannot be deleted (design D6).
    sqlx::query("DELETE FROM blob_refs").execute(&pool).await?;
    sqlx::query("DELETE FROM blobs").execute(&pool).await?;
    let mut second = h.connect().await?;
    second.hello().await?;
    second
        .send_raw(AgentMessage {
            seq: 1,
            body: Some(image),
        })
        .await;
    second
        .send_raw(AgentMessage {
            seq: 2,
            body: Some(agent_text("next")),
        })
        .await;
    second.recv_until(|m| m.ack == 2).await?;
    assert_eq!(count(&pool, "SELECT count(*) FROM blobs").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM blob_refs").await, 0);
    Ok(())
}

#[tokio::test]
async fn forge_activity_sent_by_the_runtime_is_not_stored_but_its_followers_are()
-> anyhow::Result<()> {
    use df_proto::transcript::v1::{BranchPushed, ForgeActivity, PushVerdict, forge_activity};

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let forged = agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: String::new(),
        kind: Some(event::Kind::ForgeActivity(ForgeActivity {
            kind: Some(forge_activity::Kind::BranchPushed(BranchPushed {
                r#ref: "refs/heads/factory/task/DF-1".into(),
                new_sha: "a".repeat(40),
                verdict: PushVerdict::Accepted.into(),
                ..BranchPushed::default()
            })),
        })),
    });
    let (mut stream, _) = h.handshake().await?;
    stream.send(agent_text("before")).await;
    stream.send(forged).await;
    stream.send(agent_text("after")).await;

    stream.recv_until(|m| m.ack == 3).await?;
    assert_eq!(
        count(&pool, "SELECT count(*) FROM transcript_items").await,
        2
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM transcript_items WHERE kind = 'forge_activity'"
        )
        .await,
        0
    );
    Ok(())
}

#[tokio::test]
async fn factory_activity_sent_by_the_runtime_is_not_stored_but_its_followers_are()
-> anyhow::Result<()> {
    use df_proto::transcript::v1::{
        ArtifactKind, ArtifactWritten, FactoryActivity, factory_activity,
    };

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let forged = agent_message::Body::TranscriptEvent(Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: String::new(),
        kind: Some(event::Kind::FactoryActivity(FactoryActivity {
            kind: Some(factory_activity::Kind::ArtifactWritten(ArtifactWritten {
                name: "secret.md".into(),
                kind: ArtifactKind::Text.into(),
                mime_type: "text/markdown".into(),
                size: 1,
            })),
        })),
    });
    let (mut stream, _) = h.handshake().await?;
    stream.send(agent_text("before")).await;
    stream.send(forged).await;
    stream.send(agent_text("after")).await;

    stream.recv_until(|m| m.ack == 3).await?;
    assert_eq!(
        count(&pool, "SELECT count(*) FROM transcript_items").await,
        2
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM transcript_items WHERE kind = 'factory_activity'"
        )
        .await,
        0
    );
    Ok(())
}

#[tokio::test]
async fn rotated_tls_material_is_served_without_a_restart() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool).await?;
    let mut before = h.connect().await?;
    before.hello().await?;

    // cert-manager renews: new CA, new server certificate.
    let renewed = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    h.server.rotate(&renewed)?;

    let new_client = renewed
        .pod_client(POD_SAN)
        .map_err(anyhow::Error::from_boxed)?;
    let channel = h.server.channel(&renewed, Some(&new_client)).await?;
    let mut after = RuntimeClient::open(channel).await?;
    after.hello().await?;

    // The old CA is no longer accepted, and the stream opened earlier is unaffected.
    let outcome = match h.server.channel(&renewed, Some(&h.client)).await {
        Err(_) => Err(()),
        Ok(channel) => RuntimeClient::open(channel)
            .await
            .map(|_| ())
            .map_err(|_error| ()),
    };
    assert!(outcome.is_err());
    before.send(agent_text("still connected")).await;
    before.recv_until(|m| m.ack == 1).await?;
    Ok(())
}

#[tokio::test]
async fn shutdown_does_not_wait_for_open_streams() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut h = Harness::start(pool).await?;
    let mut runtime = h.connect().await?;
    runtime.hello().await?;

    assert!(h.server.stop(Duration::from_secs(10)).await);
    Ok(())
}

#[tokio::test]
async fn once_shutdown_started_no_new_session_starts_while_a_busy_one_drains() -> anyhow::Result<()>
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let mut h = Harness::start(pool.clone()).await?;
    let channel = h.server.channel(&h.pki, Some(&h.client)).await?;
    let (mut runtime, _) = h.handshake().await?;
    // Holds the task row, so the tool call below stays in flight and the session stays busy.
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(h.env.task.id.as_uuid())
        .execute(&mut *tx)
        .await?;
    runtime
        .send(agent_message::Body::ToolCallRequest(ToolCallRequest {
            call_id: uuid::Uuid::now_v7().to_string(),
            tool_name: "report_progress".into(),
            arguments_json: r#"{"summary":"still busy"}"#.into(),
            attachment: Vec::new().into(),
        }))
        .await;
    df_test_postgres::wait_for_lock_wait(&pool).await;

    assert!(!h.server.stop(Duration::from_millis(500)).await, "draining");

    // A connection that is open already is told so.
    let refused = RuntimeClient::open(channel).await.err().unwrap();
    assert_eq!(refused.code(), Code::Unavailable);
    assert_eq!(refused.message(), "shutting down");
    // And the listener is closed already, not only after the sessions ended.
    assert!(tokio::net::TcpStream::connect(h.server.addr).await.is_err());

    tx.rollback().await?;
    assert!(h.server.stop(Duration::from_secs(10)).await);
    Ok(())
}

// --- 3. Phases and run end ------------------------------------------------------------------

async fn run_state(pool: &PgPool, run_id: RunId) -> RunState {
    let state: String = sqlx::query_scalar("SELECT state FROM runs WHERE id = $1")
        .bind(run_id.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap();
    state.parse().unwrap()
}

async fn task_status(pool: &PgPool, h: &Harness) -> String {
    sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(h.env.task.id.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn reported_phases_drive_the_run_state() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, _) = h.handshake().await?;
    // Hello moved the run out of `connecting`.
    assert_eq!(run_state(&pool, h.run_id).await, RunState::Preparing);

    let seq = runtime
        .send(agent_message::Body::PhaseChanged(PhaseChanged {
            phase: RunPhase::Running as i32,
            detail: String::new(),
        }))
        .await;
    runtime.recv_until(|m| m.ack == seq).await?;
    assert_eq!(run_state(&pool, h.run_id).await, RunState::Running);
    Ok(())
}

#[tokio::test]
async fn a_stopped_run_gets_cancel_and_its_cancelled_report_makes_the_task_wait()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, _) = h.handshake().await?;
    // The assignment prompt is confirmed, so nothing is pending at run end.
    sqlx::query("UPDATE task_messages SET delivered_at = now()")
        .execute(&pool)
        .await?;
    // The scheduler set `running` when it created the run.
    sqlx::query("UPDATE tasks SET status = 'running'")
        .execute(&pool)
        .await?;
    let seq = runtime
        .send(agent_message::Body::PhaseChanged(PhaseChanged {
            phase: RunPhase::Running as i32,
            detail: String::new(),
        }))
        .await;
    runtime.recv_until(|m| m.ack == seq).await?;

    df_db::stop_run(&pool, h.env.task.id, h.env.human()).await?;

    runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Cancel(_))))
        .await?;
    assert_eq!(run_state(&pool, h.run_id).await, RunState::Finalizing);
    let seq = runtime.send(run_report(WireOutcome::Cancelled)).await;
    runtime.recv_until(|m| m.ack == seq).await?;
    assert_eq!(run_state(&pool, h.run_id).await, RunState::Cancelled);
    assert_eq!(task_status(&pool, &h).await, "waiting");
    Ok(())
}

#[tokio::test]
async fn run_report_maps_every_outcome_to_run_state_and_task_status() -> anyhow::Result<()> {
    let table = [
        (
            WireOutcome::Completed,
            RunState::Succeeded,
            RunOutcome::Completed,
            "in_review",
        ),
        (
            WireOutcome::EndTurn,
            RunState::Succeeded,
            RunOutcome::EndTurn,
            "waiting",
        ),
        (
            WireOutcome::Blocked,
            RunState::Succeeded,
            RunOutcome::Blocked,
            "blocked",
        ),
        (
            WireOutcome::LimitReached,
            RunState::Succeeded,
            RunOutcome::LimitReached,
            "limit_reached",
        ),
        (
            WireOutcome::RateLimited,
            RunState::Succeeded,
            RunOutcome::RateLimited,
            "rate_limited",
        ),
        (
            WireOutcome::Cancelled,
            RunState::Cancelled,
            RunOutcome::Cancelled,
            "waiting",
        ),
        (
            WireOutcome::Failed,
            RunState::Failed,
            RunOutcome::Failed,
            "failed",
        ),
    ];
    for (wire, state, outcome, status) in table {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let h = Harness::start(pool.clone()).await?;
        let (mut runtime, _) = h.handshake().await?;
        // The assignment prompt is confirmed, so nothing is pending at run end.
        sqlx::query("UPDATE task_messages SET delivered_at = now()")
            .execute(&pool)
            .await?;
        let seq = runtime.send(run_report(wire)).await;
        runtime.recv_until(|m| m.ack == seq).await?;

        let (db_state, db_outcome, session): (String, String, String) =
            sqlx::query_as("SELECT state, outcome, harness_session_id FROM runs WHERE id = $1")
                .bind(h.run_id.as_uuid())
                .fetch_one(&pool)
                .await?;
        assert_eq!(
            (db_state.as_str(), db_outcome.as_str()),
            (state.as_str(), outcome.as_str()),
            "{wire:?}"
        );
        assert_eq!(session, "session-1");
        assert_eq!(task_status(&pool, &h).await, status, "{wire:?}");
        let task_session: String =
            sqlx::query_scalar("SELECT harness_session_id FROM tasks WHERE id = $1")
                .bind(h.env.task.id.as_uuid())
                .fetch_one(&pool)
                .await?;
        assert_eq!(task_session, "session-1");
        provider_calls(&h.env.provider, |calls| {
            calls.contains(&SandboxCall::Teardown(h.run_id))
        })
        .await;
    }
    Ok(())
}

#[tokio::test]
async fn message_queued_while_finalizing_requeues_the_task() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, bodies) = h.handshake().await?;
    let control_message::Body::Prompts(batch) = &bodies[2] else {
        anyhow::bail!("no prompt")
    };
    let assignment = one_prompt(batch, "assignment prompt")?;
    sqlx::query("UPDATE task_messages SET delivered_at = now() WHERE id = $1")
        .bind(assignment.prompt_id.parse::<uuid::Uuid>()?)
        .execute(&pool)
        .await?;
    df_db::queue_message(
        &pool,
        h.env.task.id,
        df_core::Principal::system("test"),
        vec![ContentBlock::text("one more thing")],
    )
    .await?;

    let seq = runtime.send(run_report(WireOutcome::EndTurn)).await;
    runtime.recv_until(|m| m.ack == seq).await?;
    assert_eq!(task_status(&pool, &h).await, "queued");
    Ok(())
}

// --- 5. Tools over the stream ---------------------------------------------------------------

#[tokio::test]
async fn tool_calls_are_answered_on_the_stream() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, _) = h.handshake().await?;
    let call_id = uuid::Uuid::now_v7().to_string();
    runtime
        .send(agent_message::Body::ToolCallRequest(ToolCallRequest {
            call_id: call_id.clone(),
            tool_name: "report_progress".into(),
            arguments_json: r#"{"summary":"tests pass"}"#.into(),
            attachment: Vec::new().into(),
        }))
        .await;
    let msgs = runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::ToolCallResult(_))))
        .await?;
    let Some(control_message::Body::ToolCallResult(result)) =
        msgs.last().and_then(|m| m.body.clone())
    else {
        anyhow::bail!("no result");
    };
    assert_eq!(
        (result.call_id.as_str(), result.is_error),
        (call_id.as_str(), false)
    );

    Ok(())
}

#[tokio::test]
async fn a_sign_request_is_answered_on_the_stream_and_takes_no_place_in_the_sequence()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let key = df_db::persona_keys::sync_signing_key(
        &pool,
        &h.env.ctx.secrets,
        h.env.persona_id.as_uuid(),
    )
    .await?;
    let (mut runtime, _) = h.handshake().await?;
    let payload = "tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
                   author Linus <linus@example.org> 1700000000 +0000\n\
                   committer Linus <linus@example.org> 1700000000 +0000\n\nFix\n";

    runtime
        .send_raw(AgentMessage {
            seq: 0,
            body: Some(agent_message::Body::SignRequest(SignRequest {
                request_id: "sign-1".into(),
                payload: payload.as_bytes().to_vec().into(),
            })),
        })
        .await;
    let msgs = runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::SignResponse(_))))
        .await?;
    let Some(control_message::Body::SignResponse(response)) =
        msgs.last().and_then(|m| m.body.clone())
    else {
        anyhow::bail!("no response");
    };
    let Some(sign_response::Result::Signature(armored)) = response.result else {
        anyhow::bail!("refused: {response:?}");
    };

    assert_eq!(response.request_id, "sign-1");
    df_core::signing_key::verify(&key.public_key, payload.as_bytes(), armored.as_bytes())
        .map_err(anyhow::Error::from)?;
    // The next persisted message is still seq 1.
    let seq = runtime.send(agent_text("hello")).await;
    assert_eq!(seq, 1);
    let acks = runtime.recv_until(|m| m.ack == 1).await?;
    assert!(acks.iter().all(|m| m.ack <= 1));
    Ok(())
}

#[tokio::test]
async fn blocking_question_is_answered_in_the_live_run_or_ends_the_run_blocked()
-> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let h = Harness::start(pool.clone()).await?;
    let (mut runtime, bodies) = h.handshake().await?;
    let control_message::Body::Prompts(batch) = &bodies[2] else {
        anyhow::bail!("no prompt")
    };
    let assignment = one_prompt(batch, "assignment prompt")?;
    // The assignment prompt is confirmed by the transcript, as the runtime does.
    runtime.send(user_message(assignment)).await;
    let ask = |text: &str| {
        agent_message::Body::ToolCallRequest(ToolCallRequest {
            call_id: uuid::Uuid::now_v7().to_string(),
            tool_name: "ask_question".into(),
            arguments_json: serde_json::json!({"text": text, "kind": "text", "blocking": true})
                .to_string(),
            attachment: Vec::new().into(),
        })
    };
    let result_of = |msgs: Vec<df_proto::agent::v1::ControlMessage>| match msgs
        .last()
        .and_then(|m| m.body.clone())
    {
        Some(control_message::Body::ToolCallResult(r)) => Ok(r),
        other => Err(anyhow::anyhow!("no result: {other:?}")),
    };
    let is_result = |m: &df_proto::agent::v1::ControlMessage| {
        matches!(m.body, Some(control_message::Body::ToolCallResult(_)))
    };

    // First question: the run awaits input and the answer arrives as a prompt in the same run.
    runtime.send(ask("Which database?")).await;
    let result = result_of(runtime.recv_until(is_result).await?)?;
    assert!(result.await_input_after_turn && !result.is_error);
    runtime.send(turn_ended("t1")).await;
    runtime
        .send(agent_message::Body::PhaseChanged(PhaseChanged {
            phase: RunPhase::AwaitingInput as i32,
            detail: String::new(),
        }))
        .await;
    eventually(&h.env.ctx.notifier, || async {
        run_state(&pool, h.run_id).await == RunState::AwaitingInput
    })
    .await;
    let first = df_db::requests::list_pending(&pool).await?.remove(0).0;
    let peter = df_core::Principal::human(df_core::UserId::new(), "Peter");
    df_db::requests::decide(df_db::requests::DecisionInput {
        pool: &pool,
        types: &df_db::requests::ApprovalTypes::default(),
        request_id: first.id,
        decider: &peter,
        roles: &["board-member".to_string()],
        decision: df_db::requests::Decision::Answer(df_core::QuestionAnswer::Text(
            "Postgres".into(),
        )),
        addressee: None,
    })
    .await?;
    let msgs = runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    let Some(control_message::Body::Prompts(batch)) = msgs.last().and_then(|m| m.body.clone())
    else {
        anyhow::bail!("no prompt");
    };
    let prompt = one_prompt(&batch, "prompt")?;
    assert!(format!("{:?}", prompt.content).contains("Postgres"));
    assert_eq!(run_state(&pool, h.run_id).await, RunState::AwaitingInput);

    // Second question: nobody answers; the run ends blocked and the answer starts a new run.
    runtime
        .send(agent_message::Body::TranscriptEvent(Event {
            schema_version: 1,
            occurred_at: None,
            turn_id: "t2".into(),
            kind: Some(event::Kind::UserMessage(UserMessage {
                prompt_id: prompt.prompt_id.clone(),
                author: prompt.author.clone(),
                content: prompt.content.clone(),
            })),
        }))
        .await;
    runtime.send(ask("Which port?")).await;
    assert!(result_of(runtime.recv_until(is_result).await?)?.await_input_after_turn);
    runtime.send(turn_ended("t2")).await;
    let seq = runtime.send(run_report(WireOutcome::Blocked)).await;
    runtime.recv_until(|m| m.ack == seq).await?;
    assert_eq!(task_status(&pool, &h).await, "blocked");
    let second = df_db::requests::list_pending(&pool).await?.remove(0).0;
    df_db::requests::decide(df_db::requests::DecisionInput {
        pool: &pool,
        types: &df_db::requests::ApprovalTypes::default(),
        request_id: second.id,
        decider: &peter,
        roles: &[],
        decision: df_db::requests::Decision::Answer(df_core::QuestionAnswer::Text("5432".into())),
        addressee: None,
    })
    .await?;
    assert_eq!(task_status(&pool, &h).await, "queued");
    Ok(())
}

/// Collects everything the `tracing` macros emit while it is the default subscriber.
#[derive(Clone, Default)]
struct LogCapture(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log buffer").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn secret_values_never_appear_in_logs() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let logs = LogCapture::default();
    let writer = logs.clone();
    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish(),
    );

    let h = Harness::start(pool.clone()).await?;
    h.handshake().await?;

    let captured = String::from_utf8(logs.0.lock().expect("log buffer").clone())?;
    assert!(!captured.is_empty(), "the test must capture something");
    for secret in ["claude-secret-value", "forge-secret-value"] {
        assert!(!captured.contains(secret), "log contains `{secret}`");
    }
    Ok(())
}

// --- 6. End to end --------------------------------------------------------------------------

#[tokio::test]
async fn task_to_follow_up_run_end_to_end() -> anyhow::Result<()> {
    use df_core::SandboxEvent;
    use df_core::testing::ForgeCall;
    use df_orchestrator::Scheduler;

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;

    let env = Env::new(pool.clone()).await;
    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let client = pki.pod_client(POD_SAN).map_err(anyhow::Error::from_boxed)?;
    let server = TestServer::start(env.ctx.clone(), &pki).await?;
    let scheduler = Scheduler::new(env.ctx.orch.clone());
    // The production loop starts and provisions the runs.
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let looping = scheduler.clone();
    let scheduler_task = tokio::spawn(async move {
        looping
            .run(async {
                stopped.await.ok();
            })
            .await;
    });
    // Run 1: scheduler -> provider Started -> runtime connects.
    provider_calls(&env.provider, |calls| provisions(calls) == 1).await;
    let run1 = provisioned_run(&env);
    env.bind_pod(run1);
    scheduler
        .handle_event(SandboxEvent::Started {
            run_id: run1,
            pod_ip: "127.0.0.1".parse()?,
        })
        .await?;

    let mut runtime = RuntimeClient::open(server.channel(&pki, Some(&client)).await?).await?;
    runtime.hello().await?;
    let msgs = runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    let Some(control_message::Body::Prompts(batch)) = msgs.last().and_then(|m| m.body.clone())
    else {
        anyhow::bail!("no assignment prompt");
    };
    let assignment = one_prompt(&batch, "assignment prompt")?;
    runtime.send(user_message(assignment)).await;
    runtime.send(agent_text("on it")).await;
    runtime
        .send(agent_message::Body::ToolCallRequest(ToolCallRequest {
            call_id: uuid::Uuid::now_v7().to_string(),
            tool_name: "comment_on_issue".into(),
            arguments_json: r#"{"body":"working on it"}"#.into(),
            attachment: Vec::new().into(),
        }))
        .await;
    runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::ToolCallResult(_))))
        .await?;
    let push = runtime
        .send(agent_message::Body::PushReport(PushReport {
            target: PushTarget::TaskBranch as i32,
            status: PushStatus::Ok as i32,
            commits_ahead_of_base: 2,
            ..PushReport::default()
        }))
        .await;
    runtime.recv_until(|m| m.ack == push).await?;
    let end = runtime.send(run_report(WireOutcome::EndTurn)).await;
    runtime.recv_until(|m| m.ack == end).await?;

    eventually(&env.ctx.notifier, || async {
        env_task_status(&pool, &env).await == "waiting"
    })
    .await;
    // The push enqueued the pull request creation; the outbox dispatcher opens it.
    let dispatcher = df_db::outbox::Dispatcher::new(
        pool.clone(),
        env.ctx.notifier.clone(),
        vec![Arc::new(df_orchestrator::pr::sync::PrSyncHandler::new(
            pool.clone(),
            Arc::new(env.forge.clone()),
            Duration::from_secs(30),
        ))],
        &opentelemetry::global::meter("test"),
    );
    dispatcher.run_due().await?;
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM tasks WHERE pr_number IS NOT NULL",
        )
        .await,
        1
    );

    // Follow-up message: the scheduler starts run 2 with a continuation.
    df_db::queue_message(
        &pool,
        env.task.id,
        df_core::Principal::system("test"),
        vec![ContentBlock::text("next step")],
    )
    .await?;
    provider_calls(&env.provider, |calls| provisions(calls) == 2).await;
    assert_eq!(env_task_status(&pool, &env).await, "running");
    let run2: uuid::Uuid = sqlx::query_scalar("SELECT id FROM runs WHERE number = 2")
        .fetch_one(&pool)
        .await?;
    let run2 = RunId::from_uuid(run2);
    env.bind_pod(run2);
    scheduler
        .handle_event(SandboxEvent::Started {
            run_id: run2,
            pod_ip: "127.0.0.1".parse()?,
        })
        .await?;

    let mut runtime = RuntimeClient::open(server.channel(&pki, Some(&client)).await?).await?;
    runtime.hello().await?;
    let msgs = runtime
        .recv_until(|m| matches!(m.body, Some(control_message::Body::Prompts(_))))
        .await?;
    let assign = msgs
        .iter()
        .find_map(|m| match &m.body {
            Some(control_message::Body::Assign(a)) => Some(a.clone()),
            _ => None,
        })
        .expect("Assign");
    let continuation = assign.continuation.expect("continuation");
    assert_eq!(continuation.harness_session_id, "session-1");
    assert_ne!(continuation.summary, "");

    // Only one pull request was ever created, and the provider saw two sandboxes.
    let creates = env
        .forge
        .calls()
        .iter()
        .filter(|c| matches!(c, ForgeCall::CreatePullRequest { .. }))
        .count();
    assert_eq!(creates, 1);
    assert_eq!(provisions(&env.provider.calls()), 2);
    stop.send(()).ok();
    scheduler_task.await?;
    Ok(())
}

fn provisioned_run(env: &Env) -> RunId {
    env.provider
        .calls()
        .into_iter()
        .find_map(|c| match c {
            SandboxCall::Provision(spec) => Some(spec.run_id),
            _ => None,
        })
        .expect("a sandbox was provisioned")
}

async fn env_task_status(pool: &PgPool, env: &Env) -> String {
    sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

fn _context_type_is_public(_: &ChannelContext) {}
