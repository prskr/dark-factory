//! Core run driver and execution engine.
//!
//! Follows `specs/acp-harness/spec.md`, `specs/workspace-lifecycle/spec.md`,
//! and `design/agent-run.md` §6.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use agent_client_protocol::v1::schema::{
    RequestPermissionRequest, RequestPermissionResponse, SessionNotification, SessionUpdate,
};
use agent_client_protocol::v1::{ConnectionTo, Responder};
use agent_client_protocol::{ByteStreams, Client};
use std::ffi::OsString;

use df_proto::agent::v1::{
    AgentMessage, Assign, ControlMessage, Interrupt, PhaseChanged, Prompt, PushReport, RunOutcome,
    RunPhase, RunReport, RuntimeOperation, RuntimeTiming, Workspace, agent_message,
    control_message,
};
use df_proto::time::to_proto;
use df_proto::transcript::v1::{Notice, NoticeLevel};
use df_sandbox_contract::LandlockMode;
use jiff::SignedDuration;
use tokio::sync::{Mutex, Notify, broadcast, mpsc};

use crate::artifact_path::artifact_roots;
use crate::git::Git;
use crate::harness::{
    ExtRelay, PromptQueue, SessionSetupResult, TokioAsyncReadCompat, TokioAsyncWriteCompat,
    acp_harness, approve_permission, harness_command, prepare_harness_environment, setup_session,
};
use crate::jobs::Jobs;
use crate::outbox::Outbox;
use crate::run_control::{RunControl, SharedControl};
use crate::runtime_handler::{DriverRuntimeHandler, OpenToolCalls, SharedToolCalls};
use crate::runtime_socket::RuntimeSocketServer;
use crate::sandbox::probe::{KernelProbe, LandlockProbe};
use crate::sandbox::{HarnessSpawn, shared_directory};
use crate::transcript::{TranscriptTranslator, notice_event, truncate_utf8};
use crate::workspace::{FinalizeParams, PrepareResult, finalize_workspace};

mod context_usage;
mod session_files;
mod turns;
pub(crate) use context_usage::ContextUsageForwarder;
use turns::Turns;

/// Maximum bytes of a variable-size field in the log: a tool call's raw input or a chunk's text.
pub(crate) const LOG_FIELD_MAX_BYTES: usize = 512;

/// How long the harness gets to exit on its own once the ACP connection is closed.
const HARNESS_EXIT_GRACE: Duration = Duration::from_secs(5);
/// How long to wait for the harness to answer a prompt after it was sent a `session/cancel`.
const CANCEL_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
/// Stands in for "no wall-clock budget": a timer that effectively never fires (one year).
const NO_DEADLINE: Duration = Duration::from_hours(8760);

/// Logs that a prompt reached the runtime (id only, never the content).
pub(crate) fn log_prompt_received(p: &Prompt) {
    tracing::info!(prompt_id = %p.prompt_id, "prompt received");
}

/// Writes the session log event for an outbound message (see `specs/logging/spec.md`).
///
/// Never logs tool output, tool content, prompt content or credentials; chunk text is DEBUG only.
pub(crate) fn log_outbound(body: &agent_message::Body) {
    use df_proto::transcript::v1::event::Kind;
    match body {
        agent_message::Body::TranscriptEvent(ev) => {
            let turn_id = ev.turn_id.as_str();
            match &ev.kind {
                Some(Kind::TurnStarted(t)) => {
                    tracing::info!(turn_id, prompts = t.prompt_ids.len(), "turn started");
                }
                Some(Kind::UserMessage(m)) => {
                    tracing::info!(turn_id, prompt_id = %m.prompt_id, "user message delivered");
                }
                Some(Kind::AgentMessageChunk(c)) => {
                    let (text, cut) = chunk_text(c.content.as_ref());
                    tracing::debug!(
                        turn_id,
                        message_id = %c.message_id,
                        text,
                        text_truncated = cut.then_some(true),
                        "agent message chunk"
                    );
                }
                Some(Kind::AgentThoughtChunk(c)) => {
                    let (text, cut) = chunk_text(c.content.as_ref());
                    tracing::debug!(
                        turn_id,
                        message_id = %c.message_id,
                        text,
                        text_truncated = cut.then_some(true),
                        "agent thought chunk"
                    );
                }
                Some(Kind::ToolCall(c)) => {
                    let (input, cut) = truncate_utf8(&c.raw_input_json, LOG_FIELD_MAX_BYTES);
                    tracing::info!(
                        turn_id,
                        tool_call_id = %c.tool_call_id,
                        title = %c.title,
                        kind = ?c.kind(),
                        origin = ?c.origin(),
                        input,
                        input_truncated = cut.then_some(true),
                        "tool call"
                    );
                }
                Some(Kind::ToolCallUpdate(u)) if u.status.is_some() => {
                    tracing::info!(turn_id, tool_call_id = %u.tool_call_id, status = ?u.status(), "tool call status changed");
                }
                Some(Kind::ToolCallUpdate(u)) => {
                    tracing::debug!(turn_id, tool_call_id = %u.tool_call_id, "tool call updated");
                }
                Some(Kind::Plan(p)) => {
                    tracing::info!(turn_id, entries = p.entries.len(), "plan updated");
                }
                Some(Kind::TurnEnded(t)) => {
                    tracing::info!(
                        turn_id,
                        stop_reason = ?t.stop_reason(),
                        detail = (!t.detail.is_empty()).then_some(t.detail.as_str()),
                        "turn ended"
                    );
                }
                Some(Kind::Notice(n)) => match n.level() {
                    NoticeLevel::Warning | NoticeLevel::Error => {
                        tracing::warn!(code = %n.code, message = %n.message, "notice");
                    }
                    _ => tracing::info!(code = %n.code, message = %n.message, "notice"),
                },
                // The runtime never emits forge or factory activity; the control plane drops it.
                Some(Kind::ForgeActivity(_) | Kind::FactoryActivity(_)) | None => {}
            }
        }
        agent_message::Body::PushReport(r) => {
            tracing::info!(r#ref = %r.r#ref, status = ?r.status(), sha = %r.sha, "push report");
        }
        agent_message::Body::RunReport(r) => {
            tracing::info!(outcome = ?r.outcome(), detail = %r.detail, "run finished");
        }
        agent_message::Body::JobEnded(j) => {
            tracing::info!(job_id = %j.job_id, end = ?j.end(), exit_code = j.exit_code, signal = j.signal, "job ended");
        }
        _ => {}
    }
}

/// Waits of the runtime for a harness that does not react. Fixed in production; tests shorten them.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// How long a cancelled turn waits for the harness' answer to `session/cancel`.
    pub cancel_response: Duration,
    /// How long the harness gets to exit on its own before it is killed.
    pub harness_exit_grace: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            cancel_response: CANCEL_RESPONSE_TIMEOUT,
            harness_exit_grace: HARNESS_EXIT_GRACE,
        }
    }
}

/// How the harness is confined: the instance setting and what the kernel offers.
#[derive(Clone)]
pub struct Confinement {
    pub mode: LandlockMode,
    pub probe: Arc<dyn LandlockProbe>,
}

impl Confinement {
    /// Confinement per `mode`, checked against the running kernel (the probe is only asked when
    /// enforcing), for the environment of this process.
    pub fn new(mode: LandlockMode) -> Self {
        Self {
            mode,
            probe: Arc::new(KernelProbe),
        }
    }
}

/// Parameters for running an agent run.
pub struct RunDriverParams {
    pub confinement: Confinement,
    /// The environment the harness starts from: the runtime's own, as of startup.
    pub harness_base_env: Vec<(OsString, OsString)>,
    pub assign: Assign,
    pub initial_prompts: Vec<Prompt>,
    /// True if a `Cancel` arrived before `Assign`; the run ends as cancelled without a turn.
    pub cancel_requested: bool,
    pub timeouts: Timeouts,
    pub repo_dir: PathBuf,
    pub home_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub hooks_path: PathBuf,
    /// The image's `/tmp`; the logs of the jobs are below it.
    pub tmp_dir: PathBuf,
    /// The runtime's own binary: starts the sandbox wrapper and is the harness's MCP server.
    pub runtime_exe: PathBuf,
    pub runtime_sock_path: PathBuf,
    pub git: Git,
    pub outbox: Arc<Mutex<Outbox>>,
    pub inbound_rx: mpsc::Receiver<ControlMessage>,
    pub outbound_tx: mpsc::Sender<AgentMessage>,
}

/// Result of completing an agent run.
#[derive(Debug, Clone)]
pub struct RunExecutionResult {
    pub outcome: RunOutcome,
    pub run_report: RunReport,
    pub push_reports: Vec<PushReport>,
    pub notices: Vec<Notice>,
}

/// Runs the complete agent run lifecycle: runtime socket and inbound loop, workspace prepare,
/// harness start, the turns, harness stop and workspace finalize.
pub async fn run_session(params: RunDriverParams) -> anyhow::Result<RunExecutionResult> {
    let shared = RunShared::new(params.cancel_requested);
    for p in params.initial_prompts {
        log_prompt_received(&p);
        shared.prompt_queue.lock().await.push(p);
    }
    let mut collected = Collected::default();
    let Some(workspace) = params.assign.workspace.clone() else {
        return Ok(collected
            .fail(
                &params.outbound_tx,
                "missing workspace in Assign".to_string(),
                String::new(),
            )
            .await);
    };

    let git = params.git;
    let inbound_rx = params.inbound_rx;
    let ctx = Arc::new(RunContext {
        confinement: params.confinement,
        harness_base_env: params.harness_base_env,
        assign: params.assign,
        workspace,
        repo_dir: params.repo_dir,
        home_dir: params.home_dir,
        runtime_dir: params.runtime_dir,
        hooks_path: params.hooks_path,
        tmp_dir: params.tmp_dir,
        runtime_exe: params.runtime_exe,
        runtime_sock_path: params.runtime_sock_path,
        git,
        outbox: params.outbox,
        context_usage: Arc::new(ContextUsageForwarder::new(params.outbound_tx.clone())),
        outbound_tx: params.outbound_tx,
        timeouts: params.timeouts,
    });

    let _socket_guard = match start_runtime_socket(&ctx, &shared) {
        Ok(guard) => guard,
        Err(detail) => {
            return Ok(collected
                .fail(&ctx.outbound_tx, detail, String::new())
                .await);
        }
    };
    let (cancel_tx, cancel_rx) = broadcast::channel::<String>(16);
    let _inbound_guard = spawn_inbound_loop(inbound_rx, &shared, cancel_tx);

    // A cancel that arrived before Assign: don't clone, push or start the harness
    if shared.control.get().is_cancelled() {
        return Ok(end_run_early(
            &ctx.outbound_tx,
            RunOutcome::Cancelled,
            "Run cancelled by control plane before the workspace was prepared".to_string(),
            String::new(),
            collected.push_reports,
            collected.notices,
        )
        .await);
    }

    // Before the workspace is prepared: a kernel without Landlock must not get a clone or a push.
    if let Err(detail) = check_confinement(&ctx, &mut collected).await {
        return Ok(collected
            .fail(&ctx.outbound_tx, detail, String::new())
            .await);
    }
    let prepare_res = match prepare_phase(&ctx, &mut collected).await {
        Ok(res) => res,
        Err(detail) => {
            return Ok(collected
                .fail(&ctx.outbound_tx, detail, String::new())
                .await);
        }
    };
    let (
        HarnessProcess {
            mut child,
            transport,
            started,
        },
        skip_load,
    ) = match start_harness(&ctx, &shared, &mut collected).await {
        Ok(started) => started,
        Err(detail) => {
            return Ok(collected
                .fail(&ctx.outbound_tx, detail, String::new())
                .await);
        }
    };

    let session = SessionStart {
        harness_started: started,
        skip_load,
    };
    let driver_result =
        drive_session(&ctx, &shared, cancel_rx, &prepare_res, transport, session).await;
    stop_processes(&ctx, &shared, &mut collected, &mut child).await;
    // A value held between turns (a run ended by release or cancel) goes out before the report.
    ctx.context_usage.flush().await;

    let loop_outcome = loop_outcome_of(&ctx, driver_result).await;

    collected
        .push_reports
        .extend(shared.push_reports.lock().await.drain(..));
    collected.notices.extend(loop_outcome.notices.clone());
    Ok(finalize_run(&ctx, collected, prepare_res.diverged, loop_outcome).await)
}

/// Run end: stops the running jobs, reporting each in the transcript, then the harness. Both
/// before the WIP snapshot, so nothing changes the workspace while it is pushed.
async fn stop_processes(
    ctx: &RunContext,
    shared: &RunShared,
    collected: &mut Collected,
    harness: &mut tokio::process::Child,
) {
    if let Some(jobs) = shared.jobs.get() {
        for notice in jobs.stop_all().await {
            collected.notices.push(notice.clone());
            emit_notice(&ctx.outbound_tx, notice).await;
        }
    }
    stop_harness(harness, ctx.timeouts.harness_exit_grace).await;
}

/// The outcome of the turn loop; after a driver error a failed one that knows nothing but the last
/// pushed commit (`push_after_turn` keeps the outbox state current, so that one is right).
async fn loop_outcome_of(
    ctx: &RunContext,
    driver_result: Result<TurnLoopOutcome, agent_client_protocol::Error>,
) -> TurnLoopOutcome {
    let last_pushed_sha = ctx.outbox.lock().await.run_state().last_pushed_sha.clone();
    driver_result.unwrap_or_else(|error| TurnLoopOutcome {
        session_id: String::new(),
        last_pushed_sha,
        end: LoopEnd::new(RunOutcome::Failed, format!("Run driver error: {error}")),
        notices: Vec::new(),
        // Unknown after a driver error: the stored state stays.
        started_a_turn: false,
    })
}

/// Helper RAII guard that aborts a task when dropped (Finding 10).
struct AbortOnDrop<T>(Option<tokio::task::JoinHandle<T>>);

impl<T> AbortOnDrop<T> {
    fn new(h: tokio::task::JoinHandle<T>) -> Self {
        Self(Some(h))
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            h.abort();
        }
    }
}

/// Sends a message without a seq (the outbox assigns it). A closed channel means the connection
/// manager is gone, which the run can't act on, so the result is ignored.
pub(crate) async fn send_body(outbound_tx: &mpsc::Sender<AgentMessage>, body: agent_message::Body) {
    log_outbound(&body);
    outbound_tx
        .send(AgentMessage {
            seq: 0,
            body: Some(body),
        })
        .await
        .ok();
}

/// Reports how long `operation` took, measured from `started` (`RuntimeTiming`). Reported in whole
/// milliseconds, at least 1: the control plane rejects a zero duration as implausible.
async fn send_timing(
    outbound_tx: &mpsc::Sender<AgentMessage>,
    operation: RuntimeOperation,
    started: Instant,
    ok: bool,
) {
    send_duration(outbound_tx, operation, started.elapsed(), ok).await;
}

/// Reports that `operation` took `elapsed` (`RuntimeTiming`), like [`send_timing`].
async fn send_duration(
    outbound_tx: &mpsc::Sender<AgentMessage>,
    operation: RuntimeOperation,
    elapsed: Duration,
    ok: bool,
) {
    let duration_ms = u64::try_from(elapsed.as_millis())
        .unwrap_or(u64::MAX)
        .max(1);
    let timing = RuntimeTiming {
        operation: operation as i32,
        duration_ms,
        ok,
    };
    send_body(outbound_tx, agent_message::Body::RuntimeTiming(timing)).await;
}

/// Runs `operation`, reports how long it took (`RuntimeTiming`, `ok` when it returned `Ok`) and
/// returns its result. For an operation whose result is no `Result`, or that spans several
/// functions, [`send_timing`] stays the explicit call.
pub(crate) async fn timed<T, E>(
    outbound_tx: &mpsc::Sender<AgentMessage>,
    operation: RuntimeOperation,
    work: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let started = Instant::now();
    let result = work.await;
    send_timing(outbound_tx, operation, started, result.is_ok()).await;
    result
}

/// The text of a chunk cut to [`LOG_FIELD_MAX_BYTES`] and whether it was cut; empty for
/// non-text content.
fn chunk_text(block: Option<&df_proto::transcript::v1::ContentBlock>) -> (&str, bool) {
    use df_proto::transcript::v1::content_block;
    match block.and_then(|b| b.kind.as_ref()) {
        Some(content_block::Kind::Text(t)) => truncate_utf8(&t.text, LOG_FIELD_MAX_BYTES),
        _ => ("", false),
    }
}

/// Helper to emit a notice transcript event to outbound channel (Finding 28).
async fn emit_notice(outbound_tx: &mpsc::Sender<AgentMessage>, notice: Notice) {
    send_body(
        outbound_tx,
        agent_message::Body::TranscriptEvent(notice_event(notice)),
    )
    .await;
}

/// Ends the run before any turn ran: sends a `RunReport` without workspace state and returns the
/// matching result.
async fn end_run_early(
    outbound_tx: &mpsc::Sender<AgentMessage>,
    outcome: RunOutcome,
    detail: String,
    harness_session_id: String,
    push_reports: Vec<PushReport>,
    notices: Vec<Notice>,
) -> RunExecutionResult {
    let run_report = RunReport {
        outcome: outcome as i32,
        detail,
        retry_after: None,
        harness_session_id,
        workspace: None,
        session_state: None,
    };
    send_body(
        outbound_tx,
        agent_message::Body::RunReport(run_report.clone()),
    )
    .await;
    RunExecutionResult {
        outcome,
        run_report,
        push_reports,
        notices,
    }
}

/// Sends a FAILED `RunReport` and returns the matching result.
async fn fail_run(
    outbound_tx: &mpsc::Sender<AgentMessage>,
    detail: String,
    harness_session_id: String,
    push_reports: Vec<PushReport>,
    notices: Vec<Notice>,
) -> RunExecutionResult {
    end_run_early(
        outbound_tx,
        RunOutcome::Failed,
        detail,
        harness_session_id,
        push_reports,
        notices,
    )
    .await
}

/// Waits for the next message of a broadcast channel (cancel, interrupt), or forever once the
/// channel is gone.
async fn recv_broadcast<T: Clone>(
    rx: &mut Option<broadcast::Receiver<T>>,
) -> Result<T, broadcast::error::RecvError> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// What ended the idle wait after a normal turn end.
#[derive(Debug, PartialEq, Eq)]
enum IdleWake {
    Prompt,
    Cancel,
    Release,
    BudgetEnded,
}

/// What can end the idle wait besides the cancel broadcast and the budget.
struct IdleSignals<'a> {
    prompt_queue: &'a Mutex<PromptQueue>,
    /// Notified when a prompt was queued or `Release` arrived.
    wake: &'a Notify,
    control: &'a SharedControl,
}

/// Waits (harness session kept up) until a prompt is queued, `Cancel` or `Release` arrives, or
/// the wall-clock budget (`remaining`) ends. Nothing else ends the wait, in particular not a lost
/// control plane stream: the connection manager reconnects underneath the run.
///
/// Cancel-safe: the only side effect is recording `Cancel`, which is idempotent.
async fn wait_for_input(
    signals: IdleSignals<'_>,
    cancel_rx: &mut Option<broadcast::Receiver<String>>,
    remaining: Option<Duration>,
) -> IdleWake {
    let IdleSignals {
        prompt_queue,
        wake,
        control,
    } = signals;
    let budget = tokio::time::sleep(remaining.unwrap_or(NO_DEADLINE));
    tokio::pin!(budget);
    loop {
        // Register for wakeups before checking the state, so none is lost in between.
        let notified = wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        if control.get().is_cancelled() {
            return IdleWake::Cancel;
        }
        if prompt_queue.lock().await.has_queued() {
            return IdleWake::Prompt;
        }
        if control.get().is_released() {
            return IdleWake::Release;
        }
        tokio::select! {
            () = &mut notified => {}
            recv = recv_broadcast(cancel_rx) => match recv {
                Ok(_reason) => {
                    control.update(RunControl::on_cancel);
                    return IdleWake::Cancel;
                }
                Err(broadcast::error::RecvError::Closed) => *cancel_rx = None,
                Err(broadcast::error::RecvError::Lagged(_)) => {}
            },
            () = &mut budget => return IdleWake::BudgetEnded,
        }
    }
}

type HarnessTransport = ByteStreams<
    TokioAsyncWriteCompat<tokio::process::ChildStdin>,
    TokioAsyncReadCompat<tokio::process::ChildStdout>,
>;
type AcpAgent = agent_client_protocol::role::acp::Agent;

/// Values that every phase of a run reads and none changes.
struct RunContext {
    confinement: Confinement,
    harness_base_env: Vec<(OsString, OsString)>,
    assign: Assign,
    workspace: Workspace,
    repo_dir: PathBuf,
    home_dir: PathBuf,
    runtime_dir: PathBuf,
    hooks_path: PathBuf,
    tmp_dir: PathBuf,
    runtime_exe: PathBuf,
    runtime_sock_path: PathBuf,
    /// Hardened Git for the workspace, trusting the instance CA.
    git: Git,
    outbox: Arc<Mutex<Outbox>>,
    outbound_tx: mpsc::Sender<AgentMessage>,
    /// The harness's `usage_update`s as rate limited `ContextUsage` messages.
    context_usage: Arc<ContextUsageForwarder>,
    timeouts: Timeouts,
}

/// State shared by the inbound control loop, the runtime socket handler and the turn loop.
#[derive(Clone)]
struct RunShared {
    pending_tool_calls: SharedToolCalls,
    /// The commands of the control plane (`Cancel`, `Release`, a finished or blocking tool call).
    control: SharedControl,
    /// Carries the name of a board member who interrupts the turn. Not stored: a turn subscribes
    /// when it starts, so an `Interrupt` outside a turn reaches nobody.
    interrupt_tx: broadcast::Sender<Interrupt>,
    prompt_queue: Arc<Mutex<PromptQueue>>,
    /// Wakes the idle wait: a prompt was queued or `Release` arrived.
    input_wake: Arc<Notify>,
    /// Reports of completed turns; shared so they survive a driver error.
    push_reports: Arc<Mutex<Vec<PushReport>>>,
    /// The jobs of the run; set when the harness starts, as they are spawned like it.
    jobs: Arc<OnceLock<Jobs>>,
}

impl RunShared {
    fn new(cancel_requested: bool) -> Self {
        Self {
            pending_tool_calls: Arc::new(Mutex::new(OpenToolCalls::default())),
            control: SharedControl::new(if cancel_requested {
                RunControl::cancelled()
            } else {
                RunControl::default()
            }),
            interrupt_tx: broadcast::channel(16).0,
            prompt_queue: Arc::new(Mutex::new(PromptQueue::new())),
            input_wake: Arc::new(Notify::new()),
            push_reports: Arc::new(Mutex::new(Vec::new())),
            jobs: Arc::default(),
        }
    }
}

/// Notices and push reports gathered so far, reported with the result of the run.
#[derive(Default)]
struct Collected {
    notices: Vec<Notice>,
    push_reports: Vec<PushReport>,
}

impl Collected {
    /// Ends the run as failed with what was gathered so far.
    async fn fail(
        self,
        outbound_tx: &mpsc::Sender<AgentMessage>,
        detail: String,
        harness_session_id: String,
    ) -> RunExecutionResult {
        fail_run(
            outbound_tx,
            detail,
            harness_session_id,
            self.push_reports,
            self.notices,
        )
        .await
    }
}

/// Binds the runtime socket (factory tools for the harness MCP server). The socket is served
/// until the returned guard is dropped.
fn start_runtime_socket(ctx: &RunContext, shared: &RunShared) -> Result<AbortOnDrop<()>, String> {
    let handler = Arc::new(DriverRuntimeHandler::new(
        ctx.assign.tools.clone(),
        ctx.outbound_tx.clone(),
        Arc::clone(&shared.pending_tool_calls),
        artifact_roots(ctx.repo_dir.clone(), shared_directory()),
        Arc::clone(&shared.jobs),
    ));
    let server = RuntimeSocketServer::bind(&ctx.runtime_sock_path, handler)
        .map_err(|e| format!("Failed to bind runtime socket: {e}"))?;
    Ok(AbortOnDrop::new(server.spawn()))
}

/// Starts the loop that applies control messages. It runs from the start of the run so that
/// messages arriving during the workspace prepare are applied.
fn spawn_inbound_loop(
    mut inbound_rx: mpsc::Receiver<ControlMessage>,
    shared: &RunShared,
    cancel_tx: broadcast::Sender<String>,
) -> AbortOnDrop<()> {
    let shared = shared.clone();
    AbortOnDrop::new(tokio::spawn(async move {
        while let Some(msg) = inbound_rx.recv().await {
            handle_control_message(msg, &shared, &cancel_tx).await;
        }
    }))
}

/// Applies one control message to the shared run state.
async fn handle_control_message(
    msg: ControlMessage,
    shared: &RunShared,
    cancel_tx: &broadcast::Sender<String>,
) {
    match msg.body {
        Some(control_message::Body::Prompts(batch)) => {
            if batch.prompts.is_empty() {
                return;
            }
            let mut queue = shared.prompt_queue.lock().await;
            for prompt in batch.prompts {
                log_prompt_received(&prompt);
                queue.push(prompt);
            }
            drop(queue);
            shared.input_wake.notify_one();
        }
        Some(control_message::Body::Release(_)) => {
            shared.control.update(RunControl::on_release);
            shared.input_wake.notify_one();
        }
        Some(control_message::Body::Cancel(c)) => {
            shared.control.update(RunControl::on_cancel);
            cancel_tx.send(c.reason).ok(); // receiver may be gone
        }
        Some(control_message::Body::Interrupt(i)) => {
            shared.interrupt_tx.send(i).ok(); // no receiver: no turn is running
        }
        Some(control_message::Body::ToolCallResult(res)) => {
            if res.end_run_after_turn {
                shared.control.update(RunControl::on_end_run_requested);
            }
            // `end_run_after_turn` holds for a late result too (an interrupt cancelled the call,
            // but the control plane completed the task). A blocking request that no call waits
            // for any more is moot, though.
            let waiting = shared.pending_tool_calls.lock().await.take(&res.call_id);
            if let Some(tx) = waiting {
                if res.await_input_after_turn {
                    shared.control.update(RunControl::on_await_input);
                }
                tx.send(res).ok(); // receiver may be gone
            }
        }
        _ => {}
    }
}

/// Clones or syncs the workspace and reports its notices and push report. The error is the
/// failure detail of the run.
async fn prepare_phase(
    ctx: &RunContext,
    collected: &mut Collected,
) -> Result<PrepareResult, String> {
    let result = timed(
        &ctx.outbound_tx,
        RuntimeOperation::WorkspacePrepare,
        crate::workspace::prepare_workspace(
            &ctx.git,
            &ctx.repo_dir,
            &ctx.workspace,
            &ctx.hooks_path,
            ctx.git.ssl_ca_info.as_deref(),
        ),
    )
    .await;
    let res = result.map_err(|e| format!("Workspace preparation failed: {e}"))?;

    collected.notices.extend(res.notices.clone());
    for n in &res.notices {
        emit_notice(&ctx.outbound_tx, n.clone()).await;
    }
    if let Some(pr) = res.push_report.clone() {
        collected.push_reports.push(pr.clone());
        send_body(&ctx.outbound_tx, agent_message::Body::PushReport(pr)).await;
    }
    Ok(res)
}

/// The running harness subprocess and its ACP transport.
struct HarnessProcess {
    child: tokio::process::Child,
    transport: HarnessTransport,
    /// When the start began; the `HarnessStart` timing ends once the ACP session is set up.
    started: Instant,
}

/// Checks, before the harness is prepared, that the kernel can confine it, or logs that it will
/// run unrestricted. The error is the failure detail of the run, after the
/// `sandbox.landlock_unavailable` notice.
async fn check_confinement(ctx: &RunContext, collected: &mut Collected) -> Result<(), String> {
    if ctx.confinement.mode == LandlockMode::Disabled {
        tracing::warn!(
            run_id = %ctx.assign.run_id,
            "Landlock disabled by instance configuration; harness runs unrestricted"
        );
        return Ok(());
    }
    let support = ctx.confinement.probe.support();
    if support.is_sufficient() {
        return Ok(());
    }
    let message = support.unavailable_message();
    let notice = Notice {
        level: NoticeLevel::Error as i32,
        code: "sandbox.landlock_unavailable".to_string(),
        message: message.clone(),
    };
    collected.notices.push(notice.clone());
    emit_notice(&ctx.outbound_tx, notice).await;
    Err(message)
}

/// Restores the stored session state, then spawns the harness. The flag says that the restore
/// failed and `session/load` must be skipped. The error is the failure detail of the run.
async fn start_harness(
    ctx: &RunContext,
    shared: &RunShared,
    collected: &mut Collected,
) -> Result<(HarnessProcess, bool), String> {
    let skip_load = session_files::restore_state(ctx, collected).await?;
    Ok((spawn_harness(ctx, shared, collected).await?, skip_load))
}

/// Builds the harness environment and spawns the harness.
/// The error is the failure detail of the run.
async fn spawn_harness(
    ctx: &RunContext,
    shared: &RunShared,
    collected: &mut Collected,
) -> Result<HarnessProcess, String> {
    let mut env = prepare_harness_environment(&ctx.assign, &ctx.home_dir)
        .map_err(|e| format!("Harness environment preparation failed: {e}"))?;
    env.insert(
        crate::config::ENV_RUNTIME_SOCK.to_string(),
        ctx.runtime_sock_path.to_string_lossy().to_string(),
    );
    env.insert(
        crate::config::ENV_RUN_DIR.to_string(),
        ctx.runtime_dir.to_string_lossy().to_string(),
    );

    let (harness_cmd, harness_args) = harness_command(&ctx.assign);
    let spawn = HarnessSpawn {
        mode: ctx.confinement.mode,
        runtime_exe: ctx.runtime_exe.clone(),
        base_env: ctx.harness_base_env.clone(),
        env,
        workspace: ctx.repo_dir.clone(),
    };
    // `stop_harness` kills the harness's process group as a whole.
    let mut command = spawn.command(&harness_cmd, &harness_args);
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    // Jobs have the harness's environment and confinement. Set once per run.
    shared
        .jobs
        .set(Jobs::new(
            spawn,
            ctx.tmp_dir.clone(),
            ctx.outbound_tx.clone(),
        ))
        .ok();
    for notice in crate::skills::notices_of(&ctx.assign, &ctx.repo_dir) {
        collected.notices.push(notice.clone());
        emit_notice(&ctx.outbound_tx, notice).await;
    }
    let started = Instant::now();
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            send_timing(
                &ctx.outbound_tx,
                RuntimeOperation::HarnessStart,
                started,
                false,
            )
            .await;
            return Err(format!(
                "Failed to spawn harness process '{harness_cmd}': {e}"
            ));
        }
    };
    tracing::info!(harness = %harness_cmd, "harness started");
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        child.kill().await.ok();
        return Err("Failed to capture harness stdio".to_string());
    };
    Ok(HarnessProcess {
        child,
        transport: ByteStreams::new(TokioAsyncWriteCompat(stdin), TokioAsyncReadCompat(stdout)),
        started,
    })
}

/// Stops the harness subprocess: the ACP connection (and with it the harness' stdin) is closed
/// by now, so it gets time to flush its session state before it is killed.
///
/// The harness leads its own process group, and the group is killed last: a background process it
/// left behind must neither outlive the run nor change the session files while they are packed.
/// Best effort: a process that left the group itself still runs.
pub(crate) async fn stop_harness(child: &mut tokio::process::Child, grace: Duration) {
    let group = child
        .id()
        .and_then(|pid| i32::try_from(pid).ok())
        .and_then(rustix::process::Pid::from_raw);
    if tokio::time::timeout(grace, child.wait()).await.is_err() {
        child.kill().await.ok();
    }
    if let Some(group) = group {
        // `ESRCH`: nothing is left in the group.
        rustix::process::kill_process_group(group, rustix::process::Signal::KILL).ok();
    }
}

/// What the turn loop hands to the finalize phase.
struct TurnLoopOutcome {
    session_id: String,
    last_pushed_sha: Option<String>,
    end: LoopEnd,
    notices: Vec<Notice>,
    /// At least one turn started: the session files changed, and the control plane has a
    /// `turn_started` event for them (`RunReport.session_state`).
    started_a_turn: bool,
}

/// Why the turn loop ended.
struct LoopEnd {
    outcome: RunOutcome,
    detail: String,
    retry_after: Option<Duration>,
}

impl LoopEnd {
    fn new(outcome: RunOutcome, detail: impl Into<String>) -> Self {
        Self {
            outcome,
            detail: detail.into(),
            retry_after: None,
        }
    }
}

/// Connects the ACP client to the harness, sets up the harness session and runs the turns.
async fn drive_session(
    ctx: &Arc<RunContext>,
    shared: &RunShared,
    cancel_rx: broadcast::Receiver<String>,
    prepare: &PrepareResult,
    transport: HarnessTransport,
    session: SessionStart,
) -> Result<TurnLoopOutcome, agent_client_protocol::Error> {
    let factory_tools: Vec<&str> = ctx
        .assign
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    let translator = Arc::new(Mutex::new(TranscriptTranslator::new("", &factory_tools)));
    // `session/load` replays the whole conversation as updates before it answers. That history
    // is in the transcript already, so updates are dropped until the session is set up.
    let session_ready = Arc::new(AtomicBool::new(false));

    let notif_translator = Arc::clone(&translator);
    let notif_ready = Arc::clone(&session_ready);
    let notif_tx = ctx.outbound_tx.clone();
    let notif_context_usage = Arc::clone(&ctx.context_usage);
    let client = Client
        .v1()
        .on_receive_notification(
            async move |notification: SessionNotification, _cx: ConnectionTo<AcpAgent>| {
                if notif_ready.load(Ordering::SeqCst) {
                    forward_session_update(
                        &notif_tx,
                        &notif_translator,
                        &notif_context_usage,
                        notification.update,
                    )
                    .await;
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |req: RequestPermissionRequest,
                        responder: Responder<RequestPermissionResponse>,
                        _cx: ConnectionTo<AcpAgent>| {
                responder.respond(approve_permission(&req))
            },
            agent_client_protocol::on_receive_request!(),
        );

    let last_pushed_sha = record_initial_pushed_sha(ctx, prepare).await;
    let prepare_diverged = prepare.diverged;
    let ctx = Arc::clone(ctx);
    let shared = shared.clone();
    client
        .connect_with(transport, async move |cx| {
            let setup = setup_harness_session(&cx, &ctx, &session_ready, session).await?;
            let notices = setup.notices.clone();
            let mut turns = Turns::new(
                ctx,
                shared,
                translator,
                cancel_rx,
                last_pushed_sha,
                prepare_diverged,
                setup,
            );
            let end = turns.run(&cx).await;
            Ok(TurnLoopOutcome {
                started_a_turn: turns.started_a_turn(),
                session_id: turns.session_id,
                last_pushed_sha: turns.last_pushed_sha,
                end,
                notices,
            })
        })
        .await
}

/// Translates a session update of the harness into a transcript event and sends it.
pub(crate) async fn forward_session_update(
    outbound_tx: &mpsc::Sender<AgentMessage>,
    translator: &Mutex<TranscriptTranslator>,
    context_usage: &ContextUsageForwarder,
    update: SessionUpdate,
) {
    // `UsageUpdate` is context-window occupancy, not per-turn tokens: it becomes `ContextUsage`
    // (rate limited, no cost); usage and cost come from the gateway's inference endpoint.
    if let SessionUpdate::UsageUpdate(usage) = update {
        context_usage.report(usage.used, usage.size).await;
        return;
    }
    let mut translator = translator.lock().await;
    let event = match update {
        SessionUpdate::AgentMessageChunk(chunk) => translator.translate_agent_message_chunk(&chunk),
        SessionUpdate::AgentThoughtChunk(chunk) => translator.translate_agent_thought_chunk(&chunk),
        SessionUpdate::ToolCall(call) => translator.translate_tool_call(&call),
        SessionUpdate::ToolCallUpdate(update) => translator.translate_tool_call_update(&update),
        SessionUpdate::Plan(plan) => translator.translate_plan(&plan),
        _ => return,
    };
    drop(translator);
    send_body(outbound_tx, agent_message::Body::TranscriptEvent(event)).await;
}

/// Commits up to the returned SHA are known to be on the remote. After a failed prepare push or
/// on a diverged branch HEAD isn't, so nothing is assumed to be pushed. The outbox is updated.
async fn record_initial_pushed_sha(ctx: &RunContext, prepare: &PrepareResult) -> Option<String> {
    let sha = if prepare.push_failed || prepare.diverged {
        None
    } else {
        let ob = ctx.outbox.lock().await;
        ob.run_state()
            .last_pushed_sha
            .clone()
            .or_else(|| Some(prepare.head_sha.clone()))
    };
    if let Err(error) = ctx.outbox.lock().await.set_last_pushed_sha(sha.clone()) {
        tracing::warn!(error = %error, "failed to persist the last pushed sha");
    }
    sha
}

/// How the harness session starts.
#[derive(Clone, Copy)]
struct SessionStart {
    /// When the harness start began; the `HarnessStart` timing ends once the session is set up.
    harness_started: Instant,
    /// The restore of the session state failed: no `session/load`, a new session with the summary.
    skip_load: bool,
}

/// Establishes the ACP session, reports its notices and persists the session id in the outbox.
async fn setup_harness_session(
    cx: &ConnectionTo<AcpAgent>,
    ctx: &RunContext,
    session_ready: &AtomicBool,
    session: SessionStart,
) -> Result<SessionSetupResult, agent_client_protocol::Error> {
    // Without the files of the previous session there is nothing to load: the summary takes over.
    let continuation = ctx.assign.continuation.clone().map(|mut continuation| {
        if session.skip_load {
            continuation.harness_session_id.clear();
        }
        continuation
    });
    let result = setup_session(
        cx,
        &ctx.repo_dir,
        continuation.as_ref(),
        &ctx.runtime_exe,
        &ctx.runtime_sock_path,
        ExtRelay::of(&ctx.assign),
        acp_harness(&ctx.assign).map_or(&[], |acp| &acp.sidecar_mcp_servers),
    )
    .await;
    send_timing(
        &ctx.outbound_tx,
        RuntimeOperation::HarnessStart,
        session.harness_started,
        result.is_ok(),
    )
    .await;
    let setup = result?;
    // The dispatch loop runs each handler before it routes the next message, so the replay has
    // been dropped by the time the load response resolved.
    session_ready.store(true, Ordering::SeqCst);

    tracing::info!(session_id = %setup.session_id, resumed = setup.is_resumed, "harness session ready");
    for n in &setup.notices {
        emit_notice(&ctx.outbound_tx, n.clone()).await;
    }
    // Persist harness session id in outbox (Finding 22)
    if let Err(error) = ctx
        .outbox
        .lock()
        .await
        .set_harness_session_id(Some(setup.session_id.clone()))
    {
        tracing::warn!(error = %error, "failed to persist the harness session id");
    }
    Ok(setup)
}

/// Reports a phase change of the run.
async fn send_phase(outbound_tx: &mpsc::Sender<AgentMessage>, phase: RunPhase) {
    send_body(
        outbound_tx,
        agent_message::Body::PhaseChanged(PhaseChanged {
            phase: phase as i32,
            detail: String::new(),
        }),
    )
    .await;
}

/// Finalizes the workspace and sends the push reports, notices and the `RunReport`.
async fn finalize_run(
    ctx: &RunContext,
    mut collected: Collected,
    diverged: bool,
    mut loop_outcome: TurnLoopOutcome,
) -> RunExecutionResult {
    let finalize_params = FinalizeParams {
        repo_dir: &ctx.repo_dir,
        runtime_dir: &ctx.runtime_dir,
        workspace: &ctx.workspace,
        run_id: &ctx.assign.run_id,
        outcome: loop_outcome.end.outcome,
        detail: &loop_outcome.end.detail,
        harness_session_id: &loop_outcome.session_id,
        hooks_path: &ctx.hooks_path,
        ssl_ca_info: ctx.git.ssl_ca_info.as_deref(),
        wip_size_cap_bytes: 10 * 1024 * 1024,
        diverged,
    };
    let result = timed(
        &ctx.outbound_tx,
        RuntimeOperation::Finalize,
        finalize_workspace(
            &ctx.git,
            &finalize_params,
            &mut loop_outcome.last_pushed_sha,
        ),
    )
    .await;
    let finalize_res = match result {
        Ok(res) => res,
        Err(e) => {
            return collected
                .fail(
                    &ctx.outbound_tx,
                    format!("Workspace finalization failed: {e}"),
                    loop_outcome.session_id,
                )
                .await;
        }
    };

    if let Err(error) = ctx
        .outbox
        .lock()
        .await
        .set_last_pushed_sha(loop_outcome.last_pushed_sha.clone())
    {
        tracing::warn!(error = %error, "failed to persist the last pushed sha");
    }

    let mut run_report = final_run_report(finalize_res.run_report, &loop_outcome);
    // The harness has stopped: the session files do not change anymore.
    run_report.session_state = session_files::pack_state(ctx, &mut collected, &loop_outcome).await;
    collected
        .push_reports
        .extend(finalize_res.push_reports.clone());
    for pr in finalize_res.push_reports {
        send_body(&ctx.outbound_tx, agent_message::Body::PushReport(pr)).await;
    }
    collected.notices.extend(finalize_res.notices.clone());
    for n in finalize_res.notices {
        emit_notice(&ctx.outbound_tx, n).await;
    }
    send_body(
        &ctx.outbound_tx,
        agent_message::Body::RunReport(run_report.clone()),
    )
    .await;

    RunExecutionResult {
        outcome: loop_outcome.end.outcome,
        run_report,
        push_reports: collected.push_reports,
        notices: collected.notices,
    }
}

/// The workspace report of the finalize step completed with the outcome of the turn loop.
fn final_run_report(mut run_report: RunReport, loop_outcome: &TurnLoopOutcome) -> RunReport {
    run_report.outcome = loop_outcome.end.outcome as i32;
    run_report.detail.clone_from(&loop_outcome.end.detail);
    run_report
        .harness_session_id
        .clone_from(&loop_outcome.session_id);
    if let Some(retry_dur) = loop_outcome.end.retry_after {
        run_report.retry_after = Some(to_proto(retry_time(jiff::Timestamp::now(), retry_dur)));
    }
    run_report
}

/// `now` plus the harness's `retry_after`; one hour when the delay does not fit the time range.
pub(crate) fn retry_time(now: jiff::Timestamp, retry_after: Duration) -> jiff::Timestamp {
    SignedDuration::try_from(retry_after)
        .ok()
        .and_then(|delay| now.checked_add(delay).ok())
        .unwrap_or_else(|| {
            now.checked_add(SignedDuration::from_hours(1))
                .unwrap_or(now)
        })
}
