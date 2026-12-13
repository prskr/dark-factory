//! One connected agent stream: handshake, reliable persistence with cumulative acks, prompt
//! delivery and off-stream handling of tool calls and credential requests (design D3).
//!
//! A session keeps no state that the database does not have, so a reconnect to any replica
//! produces the same commands.

use std::collections::HashSet;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use df_core::run_transition::{FinalizeReason, RunCommand, RunEnd, cancel_deadline};
use df_core::stop::stop_requested;
use df_core::{RunOutcome, RunState};
use df_db::runs::{
    EndedRun, RunRow, get_run, mark_connected, persist_state, set_idle_tx, set_last_persisted_seq,
    start_finalizing,
};
use df_db::task_updates::mark_diverged;
use df_db::transcript::{
    KIND_TURN_ENDED, KIND_TURN_STARTED, RunTaskLock, TranscriptWriter, last_turn_end,
    lock_run_and_task, turn_open,
};
use df_db::{Notification, PgBlobStore, transcript};
use df_proto::agent::v1::RunOutcome as WireOutcome;
use df_proto::agent::v1::{
    AgentMessage, Assign, Cancel, ControlMessage, HelloAck, Interrupt, Prompts, PushReport,
    PushStatus, PushTarget, Release, RunPhase, RunReport, ToolCallRequest, agent_message,
    control_message,
};
use df_proto::time::from_proto;
use df_proto::transcript::v1::{Event, ToolCallStatus, ToolKind, ToolOrigin, event};
use futures::{FutureExt, Stream, StreamExt};
use jiff::{SignedDuration, Timestamp};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tonic::Status;

use df_orchestrator::pr;
use df_orchestrator::run_context::{RunContext, load_run_context};
use df_orchestrator::runs::end_run_tx;
use df_orchestrator::{OrchestratorConfig, OrchestratorError};

use crate::ChannelContext;
use crate::assign::{build_assign, pending_prompts};
use crate::error::ChannelError;
use crate::metrics::Observation;
use crate::server::SESSION_DRAIN;
use crate::tools;

/// Time the runtime has to send `Hello` after the stream was accepted.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// Messages persisted in one transaction.
const MAX_BATCH: usize = 50;
/// Optional protocol features this control plane supports.
const CAPABILITIES: &[&str] = &["transcript.images"];
/// Time granted to a handler that was interrupted at the end of the drain to store its error
/// result.
const STORE_GRACE: Duration = Duration::from_secs(3);
/// Time granted to in-flight tool calls, credential requests and a teardown when the stream has
/// ended. One budget with the server's: the drain and the grace to store results end before
/// `stop_sessions` aborts the session.
const DRAIN_TIMEOUT: Duration = SESSION_DRAIN.saturating_sub(STORE_GRACE);
/// Longest timer armed for a deadline; `tokio::time::sleep` panics on durations it cannot add.
const MAX_TIMER: Duration = Duration::from_hours(8760);

type Outbound = mpsc::Sender<Result<ControlMessage, Status>>;

/// Serves one authenticated stream until the runtime or the control plane closes it.
#[tracing::instrument(name = "agent.session", skip_all, fields(run_id = %run.id))]
pub async fn run<S>(
    ctx: ChannelContext,
    run: RunRow,
    mut inbound: S,
    out: Outbound,
    stop: watch::Receiver<bool>,
) -> Result<(), Status>
where
    S: Stream<Item = Result<AgentMessage, Status>> + Unpin,
{
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, inbound.next()).await {
        Err(_) => return Err(Status::deadline_exceeded("no Hello received")),
        Ok(None) => return Ok(()),
        Ok(Some(Err(status))) => {
            tracing::warn!(error = %status, run_id = %run.id, "stream failed before Hello");
            return Err(wire_status(status));
        }
        Ok(Some(Ok(AgentMessage {
            body: Some(agent_message::Body::Hello(_)),
            ..
        }))) => {}
        Ok(Some(Ok(_))) => {
            return Err(Status::failed_precondition(
                "the first message must be Hello",
            ));
        }
    }

    let run = get_run(&ctx.pool, run.id)
        .await
        .map_err(ChannelError::from)?
        .filter(|r| !r.state.is_terminal())
        .ok_or_else(|| Status::unauthenticated("run is not active"))?;
    let mut rc = load_run_context(&ctx.pool, run)
        .await
        .map_err(ChannelError::from)?;
    // A run that connected before has had a stream.
    let _connection = ctx
        .metrics
        .connection(&rc.project.key, rc.run.connected_at.is_some());

    // The runtime is up: stop the connect timeout clock and start the wall-clock budget.
    rc.run = mark_connected(&ctx.pool, rc.run.id)
        .await
        .map_err(ChannelError::from)?
        .ok_or_else(|| Status::unauthenticated("run is not active"))?;

    let assign = build_assign(&ctx, &rc).await?;
    let hello_ack = HelloAck {
        run_id: rc.run.id.to_string(),
        last_persisted_seq: rc.run.last_persisted_seq,
        capabilities: CAPABILITIES.iter().map(ToString::to_string).collect(),
    };
    let busy = busy_on_connect(&ctx.pool, rc.run.id, rc.task.id).await?;
    let mut session = Session {
        ctx,
        rc: Arc::new(rc),
        out,
        sent_prompts: HashSet::new(),
        busy,
        tasks: JoinSet::new(),
        interrupt: watch::channel(false).0,
        ended: false,
        idle_at: None,
        command_sent: None,
    };
    let result = session.serve(inbound, hello_ack, assign, stop).await;
    session.drain().await;
    result
}

struct Session {
    ctx: ChannelContext,
    rc: Arc<RunContext>,
    out: Outbound,
    sent_prompts: HashSet<String>,
    /// The runtime is in a turn: persisted `TurnStarted` without a later `TurnEnded`. Queued
    /// messages are held back meanwhile (design D1 of `ui-polish`).
    busy: bool,
    /// Tool call and credential handlers and the teardown of the ended run; awaited when the
    /// stream ends (see [`Session::drain`]).
    tasks: JoinSet<()>,
    /// Set when the drain ran out of time: tool calls still running store an error result.
    interrupt: watch::Sender<bool>,
    /// Set once this session persisted the run's `RunReport`.
    ended: bool,
    /// When the idle run is to be released: last persisted `TurnEnded` plus
    /// `runs.keepAliveSeconds` (`runs.chatKeepAliveSeconds` for a chat). `None` unless the run is `awaiting_input` and no prompt is in
    /// flight.
    idle_at: Option<Instant>,
    /// The command this stream got for the run's `finalize_reason`, so it is sent once per
    /// stream: again only after a reconnect (the first one was lost with the old stream) or when
    /// the reason changes (a stop of a released run).
    command_sent: Option<RunCommand>,
}

/// What a persisted batch asks the session to do afterwards.
#[derive(Default)]
struct Effects {
    tool_calls: Vec<ToolCallRequest>,
    run_end: Option<EndedRun>,
}

struct Persisted {
    ack: Option<u64>,
    effects: Effects,
    /// Turn state after the batch if it persisted a turn event.
    busy: Option<bool>,
    /// The batch persisted a `TurnEnded`.
    turn_ended: bool,
    /// The batch changed whether the run is idle (idle or running phase, turn event).
    idle_changed: bool,
    /// `(expected, got)` if the batch contained a sequence gap.
    gap: Option<(u64, u64)>,
    /// What the committed messages say happened; recorded as metrics by the session.
    observations: Vec<Observation>,
}

impl Session {
    async fn serve<S>(
        &mut self,
        mut inbound: S,
        hello_ack: HelloAck,
        assign: Assign,
        mut stop: watch::Receiver<bool>,
    ) -> Result<(), Status>
    where
        S: Stream<Item = Result<AgentMessage, Status>> + Unpin,
    {
        let handshake = [
            control(control_message::Body::HelloAck(hello_ack)),
            control(control_message::Body::Assign(assign)),
        ];
        for msg in handshake {
            if !self.send(msg).await {
                return Ok(());
            }
        }
        if !self.send_new_prompts().await? {
            return Ok(());
        }
        // A run that was idle (or already released) before this stream existed: a replica that
        // takes over computes the same deadline from the persisted turn end.
        self.refresh_idle().await?;
        // A stream that starts after the budget deadline sends the budget `Cancel`, not the idle
        // `Release` of a run that was released before.
        if self.budget_spent() {
            self.start_finalizing(FinalizeReason::Budget).await?;
        }
        if !self.reconcile_finalizing().await? {
            return Ok(());
        }

        let mut notifications = self.ctx.notifier.subscribe();
        // The budget timer fires once; `None` once it did, or without a deadline.
        let mut budget = self.budget_timer();

        loop {
            let idle = async {
                match self.idle_at {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            let budget_due = async {
                match budget.as_mut() {
                    Some(timer) => timer.await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                // The control plane is shutting down: stop reading; `run` lets in-flight
                // handlers finish before the stream ends.
                () = stop_requested(&mut stop) => return Ok(()),
                msg = inbound.next() => {
                    let first = match msg {
                        Some(Ok(first)) => first,
                        Some(Err(status)) => return Err(wire_status(status)),
                        None => return Ok(()),
                    };
                    let mut batch = vec![first];
                    let mut stream_error = None;
                    // Take what is already buffered; never wait for more.
                    while batch.len() < MAX_BATCH {
                        match inbound.next().now_or_never() {
                            Some(Some(Ok(next))) => batch.push(next),
                            Some(Some(Err(status))) => {
                                stream_error = Some(status);
                                break;
                            }
                            Some(None) | None => break,
                        }
                    }
                    if !self.handle_batch(batch).await? {
                        return Ok(());
                    }
                    if let Some(status) = stream_error {
                        return Err(wire_status(status));
                    }
                }
                note = notifications.recv() => {
                    if !self.handle_notification(note).await? {
                        return Ok(());
                    }
                }
                () = budget_due => {
                    budget = None;
                    if !self.active().await? {
                        return Ok(());
                    }
                    // `finalizing` first: no prompt may reach a run that is being cancelled.
                    self.start_finalizing(FinalizeReason::Budget).await?;
                    if !self.reconcile_finalizing().await? {
                        return Ok(());
                    }
                }
                () = idle => {
                    if !self.release_if_idle().await? {
                        return Ok(());
                    }
                }
                Some(_) = self.tasks.join_next() => {}
            }
        }
    }

    /// Reacts to a notification: a change of the run, an interrupt, a chat that needs the slot of
    /// this idle run (given up like an expired keep-alive) or a message queued for the task.
    /// Returns `false` once the peer is gone or the run ended.
    async fn handle_notification(
        &mut self,
        note: Result<Notification, RecvError>,
    ) -> Result<bool, ChannelError> {
        let ours = self.rc.run.id;
        if matches!(&note, Ok(Notification::RunChanged { run_id, .. }) if *run_id == ours)
            && !self.reconcile_finalizing().await?
        {
            return Ok(false);
        }
        if !self.forward_interrupt_notification(&note).await {
            return Ok(false);
        }
        if matches!(&note, Ok(Notification::ReleaseIdle { run_id }) if *run_id == ours)
            && !self.release_if_idle().await?
        {
            return Ok(false);
        }
        let relevant = match note {
            Ok(Notification::TaskMessageQueued { task_id }) => task_id == self.rc.task.id,
            Ok(Notification::Reconnected) | Err(RecvError::Lagged(_)) => true,
            Ok(_) => false,
            Err(RecvError::Closed) => return Ok(false),
        };
        Ok(!relevant || self.send_new_prompts().await?)
    }

    /// When the budget `Cancel` is due; `None` if the configured budget has no deadline.
    fn budget_deadline(&self) -> Option<Timestamp> {
        cancel_deadline(self.rc.run.budget_start(), &self.ctx.orch.config.runs)
    }

    /// Whether the budget deadline of the run has passed.
    fn budget_spent(&self) -> bool {
        self.budget_deadline()
            .is_some_and(|at| at <= Timestamp::now())
    }

    /// The timer of the budget `Cancel`; `None` if the configured budget has no deadline.
    fn budget_timer(&self) -> Option<Pin<Box<tokio::time::Sleep>>> {
        let at = self.budget_deadline()?;
        let wait = Duration::try_from(at - Timestamp::now())
            .unwrap_or_default()
            .min(MAX_TIMER);
        Some(Box::pin(tokio::time::sleep(wait)))
    }

    /// Releases the idle run at its deadline: `finalizing` first (in the transaction that checks
    /// for undelivered messages), then `Release`. Returns `false` once the peer is gone or the
    /// run ended.
    async fn release_if_idle(&mut self) -> Result<bool, ChannelError> {
        self.idle_at = None;
        if !self.active().await? {
            return Ok(false);
        }
        if !self.start_finalizing(FinalizeReason::Idle).await? {
            return Ok(true);
        }
        self.reconcile_finalizing().await
    }

    /// Moves the run to `finalizing` for `reason` in a transaction that holds the task row lock
    /// (the one `queue_message` takes), so a message queued meanwhile is either seen here or sees
    /// the run `finalizing` and queues the task for the next run. Idle only moves an
    /// `awaiting_input` run without an undelivered message (the `Release`); the budget any run
    /// that is not ending yet (the `Cancel`). Returns whether the run was moved.
    async fn start_finalizing(&self, reason: FinalizeReason) -> Result<bool, ChannelError> {
        let mut tx = self.ctx.pool.begin().await?;
        let lock = lock_run_and_task(&mut tx, self.rc.run.id, self.rc.task.id).await?;
        let moved = start_finalizing(&mut tx, &lock, reason).await?;
        tx.commit().await?;
        Ok(moved)
    }

    /// Re-arms the idle timer from the database: the run is idle when it is `awaiting_input` and
    /// no prompt is in flight.
    async fn refresh_idle(&mut self) -> Result<(), ChannelError> {
        self.idle_at = None;
        if self.busy {
            return Ok(());
        }
        let awaiting = get_run(&self.ctx.pool, self.rc.run.id)
            .await?
            .is_some_and(|run| run.state == RunState::AwaitingInput);
        if !awaiting {
            return Ok(());
        }
        let Some(turn_end) = last_turn_end(&self.ctx.pool, self.rc.run.id).await? else {
            return Ok(());
        };
        let runs = &self.ctx.orch.config.runs;
        // A chat waits for a human, a task does not.
        let keep_alive_seconds = if self.rc.is_chat() {
            runs.chat_keep_alive_seconds
        } else {
            runs.keep_alive_seconds
        };
        self.idle_at = idle_instant(turn_end, keep_alive_seconds);
        Ok(())
    }

    /// Sends the command of the run's `finalize_reason` to a run the control plane has moved to
    /// `finalizing`, once per stream: `Release` after the idle deadline, `Cancel` for the budget,
    /// a stop or a done task. A stream that starts later (reconnect, another replica) sends it
    /// again, because the first one may have been lost with the old stream. Returns `false` once
    /// the peer is gone or the run ended.
    async fn reconcile_finalizing(&mut self) -> Result<bool, ChannelError> {
        let Some(run) = get_run(&self.ctx.pool, self.rc.run.id).await? else {
            return Ok(false);
        };
        if run.state.is_terminal() || self.ended {
            return Ok(false);
        }
        if run.state != RunState::Finalizing {
            return Ok(true);
        }
        let Some(command) = run.finalize_reason.map(FinalizeReason::command) else {
            tracing::warn!(run_id = %run.id, "a finalizing run without a finalize reason");
            return Ok(true);
        };
        if self.command_sent == Some(command) {
            return Ok(true);
        }
        self.command_sent = Some(command);
        Ok(match command {
            RunCommand::Release => self.send_release().await,
            RunCommand::Cancel(reason) => self.send_cancel(reason).await,
        })
    }

    /// Handles a `RunInterrupt` notification; other notifications are not for it. Returns `false`
    /// once the peer is gone.
    async fn forward_interrupt_notification(&self, note: &Result<Notification, RecvError>) -> bool {
        match note {
            Ok(Notification::RunInterrupt {
                run_id,
                by,
                turn_id,
            }) => self.interrupt_turn(*run_id, by, turn_id).await,
            _ => true,
        }
    }

    /// Sends `Interrupt` for a board member's interrupt of this run, only while a turn is open
    /// here. Best effort: nothing is stored or re-sent, and a replica that does not hold the run's
    /// stream never sees the notification as its own. Returns `false` once the peer is gone.
    async fn interrupt_turn(&self, run_id: df_core::RunId, by: &str, turn_id: &str) -> bool {
        if run_id != self.rc.run.id || !self.busy {
            return true;
        }
        let interrupt = Interrupt {
            by: by.to_string(),
            turn_id: turn_id.to_string(),
        };
        self.send(control(control_message::Body::Interrupt(interrupt)))
            .await
    }

    async fn send_release(&self) -> bool {
        self.send(control(control_message::Body::Release(Release {})))
            .await
    }

    async fn send_cancel(&self, reason: &str) -> bool {
        let cancel = Cancel {
            reason: reason.to_string(),
        };
        self.send(control(control_message::Body::Cancel(cancel)))
            .await
    }

    /// Lets in-flight tool calls and credential requests finish after the stream ended: their
    /// effects are recorded by `call_id` and must not be lost to a closing stream. Bounded, so a
    /// stuck forge cannot keep the session alive: a tool call still running at the end stores an
    /// "interrupted by shutdown" error, and whatever is left after [`STORE_GRACE`] is aborted.
    async fn drain(&mut self) {
        self.drain_within(DRAIN_TIMEOUT).await;
    }

    async fn drain_within(&mut self, budget: Duration) {
        if tokio::time::timeout(budget, join_all(&mut self.tasks))
            .await
            .is_ok()
        {
            return;
        }
        tracing::warn!(run_id = %self.rc.run.id, "interrupting handlers still running after the stream ended");
        self.interrupt.send_replace(true);
        if tokio::time::timeout(STORE_GRACE, join_all(&mut self.tasks))
            .await
            .is_err()
        {
            tracing::warn!(run_id = %self.rc.run.id, "aborting handlers still running after the stream ended");
            self.tasks.abort_all();
        }
    }

    /// Whether commands may still be sent: this session has not seen the run end and the
    /// database (another replica may have ended it) agrees.
    async fn active(&self) -> Result<bool, ChannelError> {
        Ok(self.run_state().await?.is_some())
    }

    /// State of the run if this session may still command it, `None` once it ended.
    async fn run_state(&self) -> Result<Option<RunState>, ChannelError> {
        if self.ended {
            return Ok(None);
        }
        Ok(get_run(&self.ctx.pool, self.rc.run.id)
            .await?
            .map(|run| run.state)
            .filter(|state| !state.is_terminal()))
    }

    /// Returns `false` once the peer is gone.
    async fn send(&self, msg: ControlMessage) -> bool {
        self.out.send(Ok(msg)).await.is_ok()
    }

    /// Sends prompts not sent on this stream yet: forwarded ones that are still undelivered and,
    /// between turns, the held-back ones (which this marks as forwarded). `false` ends the
    /// session: the peer is gone or the run ended, so a prompt must stay queued for the next run.
    async fn send_new_prompts(&mut self) -> Result<bool, ChannelError> {
        match self.run_state().await? {
            None => return Ok(false),
            // Ending (`Release`, `Cancel`): a prompt sent now could be lost with the turn it
            // interrupts. It stays queued; the run end makes the task `queued` for the next run.
            Some(RunState::Finalizing) => return Ok(true),
            Some(_) => {}
        }
        let prompts: Vec<_> = pending_prompts(&self.ctx.pool, self.rc.task.id, self.busy)
            .await?
            .into_iter()
            .filter(|prompt| !self.sent_prompts.contains(&prompt.prompt_id))
            .collect();
        if prompts.is_empty() {
            return Ok(true);
        }
        let prompt_ids: Vec<_> = prompts
            .iter()
            .map(|prompt| prompt.prompt_id.clone())
            .collect();
        if !self
            .send(control(control_message::Body::Prompts(Prompts { prompts })))
            .await
        {
            return Ok(false);
        }
        self.sent_prompts.extend(prompt_ids);
        // The runtime starts a turn for the batch: hold back new messages until the persisted
        // `TurnEnded` clears this, not only once `TurnStarted` is persisted.
        self.busy = true;
        self.idle_at = None;
        Ok(true)
    }

    /// Persists the batch, acks it, then runs its effects. `false` ends the session.
    async fn handle_batch(&mut self, batch: Vec<AgentMessage>) -> Result<bool, Status> {
        // Sign requests are not part of the persisted sequence (`seq` 0, never acknowledged).
        let (sign_requests, batch): (Vec<_>, Vec<_>) = batch
            .into_iter()
            .partition(|msg| matches!(msg.body, Some(agent_message::Body::SignRequest(_))));
        for msg in sign_requests {
            if let Some(agent_message::Body::SignRequest(request)) = msg.body {
                self.spawn_sign(request);
            }
        }
        if batch.is_empty() {
            return Ok(true);
        }
        // Read once, before the batch is persisted: a `RunReport` in this very batch must not
        // refuse the tool calls that precede it.
        let run = persist_state(&self.ctx.pool, self.rc.run.id)
            .await
            .map_err(ChannelError::from)?;
        let active = !self.ended && run.is_some_and(|run| !run.state.is_terminal());
        let already_persisted = run.map_or(0, |run| run.last_persisted_seq);
        let persisted = persist_batch(&self.ctx, &self.rc, batch, already_persisted).await?;
        // The batch is committed; replayed messages produced no observation.
        self.ctx
            .metrics
            .record(&self.rc.project.key, &persisted.observations);
        if let Some(ack) = persisted.ack
            && !self.send(ControlMessage { ack, body: None }).await
        {
            return Ok(false);
        }
        // The messages before a gap are committed and acked: their effects must still happen.
        self.run_effects(persisted.effects, active);
        if let Some(busy) = persisted.busy {
            self.busy = busy;
        }
        if persisted.turn_ended && !self.ended && !self.send_new_prompts().await? {
            return Ok(false);
        }
        if persisted.idle_changed && !self.ended {
            self.refresh_idle().await?;
        }
        if let Some((expected, got)) = persisted.gap {
            return Err(Status::data_loss(format!(
                "sequence gap: expected {expected}, got {got}"
            )));
        }
        Ok(true)
    }

    /// Answers a sign request off the stream loop. Nothing is stored or sent again: the runtime
    /// fails the request after 10 s without an answer (design D2 of `persona-commit-signing`).
    fn spawn_sign(&mut self, request: df_proto::agent::v1::SignRequest) {
        let (ctx, rc, out) = (self.ctx.clone(), self.rc.clone(), self.out.clone());
        self.tasks.spawn(async move {
            let response = crate::signing::respond(&ctx, &rc, request).await;
            out.send(Ok(control(control_message::Body::SignResponse(response))))
                .await
                .ok(); // the runtime fails the request when the stream is gone
        });
    }

    /// Runs a tool call off the stream loop; a drain that runs out of budget interrupts it.
    fn spawn_tool_call(&mut self, call: ToolCallRequest, active: bool) {
        let (ctx, rc, out) = (self.ctx.clone(), self.rc.clone(), self.out.clone());
        let mut interrupt = self.interrupt.subscribe();
        self.tasks.spawn(async move {
            let result = if active {
                let interrupted = async move { stop_requested(&mut interrupt).await };
                tools::execute_until(&ctx, &rc, call, interrupted).await
            } else {
                tools::run_ended(&call.call_id)
            };
            // The runtime re-sends unanswered calls after a reconnect.
            out.send(Ok(control(control_message::Body::ToolCallResult(result))))
                .await
                .ok();
        });
    }

    /// `active`: the run had not ended when the batch arrived. Tool calls of an ended run are
    /// refused.
    fn run_effects(&mut self, effects: Effects, active: bool) {
        for call in effects.tool_calls {
            self.spawn_tool_call(call, active);
        }
        if let Some(ended) = effects.run_end {
            self.ended = true;
            // In the task set: the session keeps reading and acking, and the drain covers it.
            let (orch, run_id) = (self.ctx.orch.clone(), self.rc.run.id);
            self.tasks.spawn(async move {
                df_orchestrator::runs::teardown(&orch, run_id).await;
            });
            tracing::info!(
                run_id = %self.rc.run.id,
                task_id = %ended.task_id,
                task_status = %ended.task_status,
                "run ended"
            );
        }
    }
}

async fn join_all(tasks: &mut JoinSet<()>) {
    while tasks.join_next().await.is_some() {}
}

/// tonic reports an oversized inbound message as `OUT_OF_RANGE`; the protocol promises
/// `RESOURCE_EXHAUSTED`.
fn wire_status(status: Status) -> Status {
    if status.code() == tonic::Code::OutOfRange {
        Status::resource_exhausted(status.message().to_string())
    } else {
        status
    }
}

fn control(body: control_message::Body) -> ControlMessage {
    ControlMessage {
        ack: 0,
        body: Some(body),
    }
}

/// Stores a batch in one transaction: drops already persisted messages, stops at a gap, applies
/// the rest in order and advances `last_persisted_seq`. `already_persisted` is the value the
/// caller read before the batch; the authoritative read happens under the row lock.
#[tracing::instrument(name = "agent.persist_batch", skip_all, fields(messages = batch.len()))]
async fn persist_batch(
    ctx: &ChannelContext,
    rc: &RunContext,
    batch: Vec<AgentMessage>,
    already_persisted: u64,
) -> Result<Persisted, ChannelError> {
    let prepared = prepare_transcript_events(ctx, rc, &batch, already_persisted).await?;

    let mut tx = ctx.pool.begin().await?;
    // Run row, then task row: event ids must become visible in order (`lock_run_and_task`).
    let lock = lock_run_and_task(&mut tx, rc.run.id, rc.task.id).await?;
    let start = persist_state(&mut *tx, rc.run.id)
        .await?
        .ok_or_else(|| OrchestratorError::InvalidData("run is missing".into()))?
        .last_persisted_seq;
    let mut applied = BatchApply::new(&lock, start, Arc::clone(&ctx.orch.config));

    for msg in batch {
        if matches!(msg.body, Some(agent_message::Body::Hello(_))) || msg.seq <= applied.last {
            continue;
        }
        if msg.seq != applied.last + 1 {
            applied.gap = Some((applied.last + 1, msg.seq));
            break;
        }
        // A body this version does not know (an additive change within v1) still takes its
        // place in the sequence; skipping it would make the next message look like a gap.
        match msg.body {
            Some(body) => applied.apply(&mut tx, rc, &prepared, msg.seq, body).await?,
            None => {
                tracing::warn!(run_id = %rc.run.id, seq = msg.seq, "ignoring message without a known body");
            }
        }
        applied.last = msg.seq;
    }

    if applied.last > start {
        set_last_persisted_seq(&mut *tx, rc.run.id, applied.last).await?;
    }
    applied.writer.finish(&mut tx).await?;
    tx.commit().await?;
    Ok(Persisted {
        ack: (applied.last > start).then_some(applied.last),
        effects: applied.effects,
        busy: applied.busy,
        turn_ended: applied.turn_ended,
        idle_changed: applied.idle_changed,
        gap: applied.gap,
        observations: applied.observations,
    })
}

/// Prepares the transcript events of the batch that a replay has not persisted yet (blobs moved
/// to the blob store), by sequence number.
async fn prepare_transcript_events(
    ctx: &ChannelContext,
    rc: &RunContext,
    batch: &[AgentMessage],
    already_persisted: u64,
) -> Result<std::collections::HashMap<u64, transcript::PreparedEvent>, ChannelError> {
    // Events a replay repeats are dropped when applying; don't move their blobs again. The
    // authoritative check happens under the row lock in the transaction.
    let blobs = PgBlobStore::new(ctx.pool.clone());
    let mut prepared = std::collections::HashMap::new();
    for msg in batch {
        if let Some(agent_message::Body::TranscriptEvent(event)) = &msg.body
            && msg.seq > already_persisted
        {
            if !transcript::allowed_from_runtime(event) {
                // The sequence number is still acknowledged; the event is not stored.
                tracing::warn!(run_id = %rc.run.id, seq = msg.seq, "dropping control-plane activity sent by the runtime");
                continue;
            }
            prepared.insert(
                msg.seq,
                transcript::prepare(&blobs, msg.seq, event.clone()).await?,
            );
        }
    }
    Ok(prepared)
}

/// What applying the messages of a batch has produced so far.
struct BatchApply<'l> {
    /// The orchestration configuration, for the run end.
    config: Arc<OrchestratorConfig>,
    /// Writes the transcript events of the batch and publishes the notification once.
    writer: TranscriptWriter<'l>,
    /// Sequence number of the last message applied (or already persisted).
    last: u64,
    effects: Effects,
    observations: Vec<Observation>,
    gap: Option<(u64, u64)>,
    busy: Option<bool>,
    turn_ended: bool,
    idle_changed: bool,
}

impl<'l> BatchApply<'l> {
    fn new(lock: &'l RunTaskLock, last: u64, config: Arc<OrchestratorConfig>) -> Self {
        Self {
            config,
            writer: TranscriptWriter::new(lock),
            last,
            effects: Effects::default(),
            observations: Vec::new(),
            gap: None,
            busy: None,
            turn_ended: false,
            idle_changed: false,
        }
    }

    /// Applies one message body in the transaction and records its effects and observations.
    async fn apply(
        &mut self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        rc: &RunContext,
        prepared: &std::collections::HashMap<u64, transcript::PreparedEvent>,
        seq: u64,
        body: agent_message::Body,
    ) -> Result<(), ChannelError> {
        match body {
            // Answered before the batch is persisted (`handle_batch`).
            agent_message::Body::Hello(_) | agent_message::Body::SignRequest(_) => {}
            agent_message::Body::PhaseChanged(change) => {
                self.idle_changed |= apply_phase(tx, rc, change.phase()).await?;
            }
            agent_message::Body::TranscriptEvent(raw) => {
                if let Some(event) = prepared.get(&seq)
                    && self.writer.append_runtime(tx, event).await?.is_some()
                {
                    self.observations.extend(observe_event(tx, rc, &raw).await?);
                    match event.kind {
                        KIND_TURN_STARTED => {
                            self.busy = Some(true);
                            self.idle_changed = true;
                        }
                        KIND_TURN_ENDED => {
                            self.busy = Some(false);
                            self.turn_ended = true;
                            self.idle_changed = true;
                        }
                        _ => {}
                    }
                }
            }
            agent_message::Body::ToolCallRequest(call) => self.effects.tool_calls.push(call),
            agent_message::Body::PushReport(push) => {
                self.observations.push(Observation::Push {
                    target: push.target(),
                    status: push.status(),
                });
                apply_push(tx, rc, &push).await?;
            }
            agent_message::Body::RuntimeTiming(timing) => {
                // Not stored: it only takes its place in the sequence.
                self.observations.push(Observation::Runtime {
                    operation: timing.operation(),
                    duration: Duration::from_millis(timing.duration_ms),
                    ok: timing.ok,
                });
            }
            agent_message::Body::RunReport(report) => {
                if let Some(ended) = end_run_tx(tx, &run_end(rc, &report), &self.config).await? {
                    self.observations.push(Observation::RunEnded {
                        outcome: report.outcome(),
                        duration: Duration::try_from(Timestamp::now() - rc.run.started_at)
                            .unwrap_or_default(),
                    });
                    self.effects.run_end = Some(ended);
                }
            }
        }
        Ok(())
    }
}

/// Applies a task-branch push report: a rejected non-fast-forward push flags the task as
/// diverged, a push ahead of base enqueues the PR creation (`pr-forge-outbox` design D2).
async fn apply_push(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rc: &RunContext,
    push: &PushReport,
) -> Result<(), ChannelError> {
    if push.target() != PushTarget::TaskBranch {
        return Ok(());
    }
    match push.status() {
        PushStatus::RejectedNonFastForward => mark_diverged(tx, rc.task.id).await?,
        PushStatus::Ok if push.commits_ahead_of_base > 0 => {
            pr::enqueue_open_after_push(tx, rc.task.id, rc.run.id).await?;
        }
        _ => {}
    }
    Ok(())
}

/// Applies a phase change of the run. True if it changed whether the run is idle.
async fn apply_phase(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rc: &RunContext,
    phase: RunPhase,
) -> Result<bool, ChannelError> {
    match phase {
        // The control plane decides these two itself (`Connected` moves the run to `preparing`,
        // a finalize or stop to `finalizing`); the runtime never sends them.
        RunPhase::Preparing | RunPhase::Finalizing => {
            tracing::debug!(run_id = %rc.run.id, ?phase, "ignoring a phase the control plane owns");
        }
        // The task row is locked by the caller: a message queued concurrently is either
        // visible here or waits for this transaction.
        RunPhase::Running => {
            set_idle_tx(tx, rc.run.id, false).await?;
            return Ok(true);
        }
        RunPhase::AwaitingInput => {
            set_idle_tx(tx, rc.run.id, true).await?;
            return Ok(true);
        }
        RunPhase::Unspecified => {}
    }
    Ok(false)
}

/// The observations a newly stored transcript event stands for: ended turns and tool calls that
/// reached a terminal status.
async fn observe_event(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rc: &RunContext,
    event: &Event,
) -> Result<Option<Observation>, ChannelError> {
    let terminal = |status| matches!(status, ToolCallStatus::Completed | ToolCallStatus::Failed);
    Ok(match &event.kind {
        Some(event::Kind::TurnEnded(ended)) => Some(Observation::Turn {
            stop_reason: ended.stop_reason(),
        }),
        Some(event::Kind::ToolCall(call)) if terminal(call.status()) => {
            Some(Observation::ToolCall {
                kind: call.kind(),
                origin: call.origin(),
                status: call.status(),
            })
        }
        Some(event::Kind::ToolCallUpdate(update)) if update.status.is_some() => {
            let status = update.status();
            if !terminal(status) {
                return Ok(None);
            }
            // An update names neither origin nor (usually) kind: take them from the call.
            let (kind, origin) = stored_tool_call(tx, rc, &update.tool_call_id)
                .await?
                .unwrap_or_default();
            Some(Observation::ToolCall {
                kind: update.kind.map_or(kind, |_| update.kind()),
                origin,
                status,
            })
        }
        _ => None,
    })
}

/// Kind and origin of the stored `ToolCall` event of `tool_call_id` in this run.
async fn stored_tool_call(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    rc: &RunContext,
    tool_call_id: &str,
) -> Result<Option<(ToolKind, ToolOrigin)>, ChannelError> {
    let payload = transcript::stored_tool_call(&mut **tx, rc.run.id, tool_call_id).await?;
    let Some(event) = payload.and_then(|p| serde_json::from_value::<Event>(p).ok()) else {
        return Ok(None);
    };
    Ok(match event.kind {
        Some(event::Kind::ToolCall(call)) => Some((call.kind(), call.origin())),
        _ => None,
    })
}

/// Whether a new stream starts busy: a turn is open, or a prompt was forwarded but not confirmed
/// yet (the runtime starts a turn for it, its `TurnStarted` may not be persisted).
async fn busy_on_connect(
    pool: &sqlx::PgPool,
    run_id: df_core::RunId,
    task_id: df_core::TaskId,
) -> Result<bool, ChannelError> {
    Ok(turn_open(pool, run_id).await? || !pending_prompts(pool, task_id, true).await?.is_empty())
}

/// The instant `keep_alive_seconds` after `turn_end`; `None` if that is not representable.
fn idle_instant(turn_end: Timestamp, keep_alive_seconds: u64) -> Option<Instant> {
    let keep_alive = SignedDuration::from_secs(i64::try_from(keep_alive_seconds).ok()?);
    let wait = Duration::try_from(turn_end.checked_add(keep_alive).ok()? - Timestamp::now())
        .unwrap_or_default()
        .min(MAX_TIMER);
    Some(Instant::now() + wait)
}

fn run_end(rc: &RunContext, report: &RunReport) -> RunEnd {
    let (outcome, fallback) = match report.outcome() {
        WireOutcome::Completed => (RunOutcome::Completed, ""),
        WireOutcome::EndTurn => (RunOutcome::EndTurn, ""),
        WireOutcome::Blocked => (RunOutcome::Blocked, ""),
        WireOutcome::LimitReached => (RunOutcome::LimitReached, ""),
        WireOutcome::RateLimited => (RunOutcome::RateLimited, ""),
        WireOutcome::Cancelled => (RunOutcome::Cancelled, ""),
        WireOutcome::Failed => (RunOutcome::Failed, ""),
        WireOutcome::Unspecified => (RunOutcome::Failed, "the runtime reported no outcome"),
    };
    let workspace = report.workspace.clone().unwrap_or_default();
    RunEnd {
        run_id: rc.run.id,
        outcome,
        detail: if report.detail.is_empty() {
            fallback.to_string()
        } else {
            report.detail.clone()
        },
        retry_after: report.retry_after.as_ref().and_then(from_proto),
        harness_session_id: report.harness_session_id.clone(),
        task_branch_sha: workspace.task_branch_sha,
        wip_sha: workspace.wip_sha,
        diverged: workspace.diverged,
        task_branch_pushed: workspace.task_branch_pushed,
        session_state: report
            .session_state
            .as_ref()
            .map(|state| state.archive.to_vec()),
    }
}

#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod drain_tests;
#[cfg(test)]
mod interrupt_tests;
#[cfg(test)]
mod keep_alive_tests;
#[cfg(test)]
mod release_idle_tests;
#[cfg(test)]
mod run_report_tests;
#[cfg(test)]
mod tests;
