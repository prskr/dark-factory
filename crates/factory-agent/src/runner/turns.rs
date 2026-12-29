//! The turn loop of one harness session: prompts, turns, pushes after a turn, the idle wait.

use std::sync::Arc;
use std::time::Instant;

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, PromptRequest, PromptResponse, SessionId, TextContent,
};
use df_proto::agent::v1::{
    Interrupt, PushStatus, RunOutcome, RunPhase, RuntimeOperation, agent_message,
};
use df_proto::transcript::v1::StopReason;
use tokio::sync::{Mutex, broadcast};

use super::{
    AcpAgent, IdleSignals, IdleWake, LoopEnd, NO_DEADLINE, RunContext, RunShared, recv_broadcast,
    send_body, send_phase, send_timing, wait_for_input,
};
use crate::harness::{
    BudgetTracker, RateLimitInfo, RunOutcomeDecision, SessionSetupResult, TurnOutcomeInput,
    build_acp_prompt_blocks, determine_run_outcome, parse_rate_limit,
};
use crate::jobs::Jobs;
use crate::run_control::{ControlOutcome, RunControl};
use crate::transcript::{TranscriptTranslator, acp_to_proto_stop_reason};
use crate::workspace::push_after_turn;

/// How a turn ended, as input for the run outcome.
struct TurnResult {
    rate_limited: Option<RateLimitInfo>,
    harness_crashed: bool,
    stop_reason: Option<StopReason>,
    wall_clock_exceeded: bool,
}

/// The turn loop of one harness session.
pub(super) struct Turns {
    ctx: Arc<RunContext>,
    shared: RunShared,
    translator: Arc<Mutex<TranscriptTranslator>>,
    cancel_rx: Option<broadcast::Receiver<String>>,
    pub(super) last_pushed_sha: Option<String>,
    /// Prepare found the workspace diverged: nothing is pushed to the task branch.
    diverged: bool,
    pub(super) session_id: String,
    is_resumed: bool,
    budget: BudgetTracker,
    turn_index: u32,
    /// Who interrupted the turn that ended last; the next turn's input says so.
    interrupted_by: Option<String>,
}

impl Turns {
    pub(super) fn new(
        ctx: Arc<RunContext>,
        shared: RunShared,
        translator: Arc<Mutex<TranscriptTranslator>>,
        cancel_rx: broadcast::Receiver<String>,
        last_pushed_sha: Option<String>,
        diverged: bool,
        setup: SessionSetupResult,
    ) -> Self {
        let budget = BudgetTracker::new(ctx.assign.budgets.as_ref());
        Self {
            ctx,
            shared,
            translator,
            cancel_rx: Some(cancel_rx),
            last_pushed_sha,
            diverged,
            session_id: setup.session_id,
            is_resumed: setup.is_resumed,
            budget,
            turn_index: 0,
            interrupted_by: None,
        }
    }

    /// Whether a turn started in this run (its `turn_started` event was sent).
    pub(super) fn started_a_turn(&self) -> bool {
        self.turn_index > 0
    }

    /// Runs turns until the run ends: a budget, a cancel, an empty queue, a release or the
    /// outcome of a turn.
    pub(super) async fn run(&mut self, cx: &ConnectionTo<AcpAgent>) -> LoopEnd {
        // The control plane keeps the run `preparing` until told otherwise; a turn needs `running`
        // (Interrupt, the live state of the page). Later turns follow an idle wake, which says so.
        send_phase(&self.ctx.outbound_tx, RunPhase::Running).await;
        loop {
            if let Some(end) = self.pre_turn_end().await {
                return end;
            }
            let turn = self.run_turn(cx).await;
            let commanded = self.shared.control.get().turn_outcome();
            let input = TurnOutcomeInput {
                cancelled: commanded == Some(ControlOutcome::Cancelled),
                interrupted: self.interrupted_by.is_some(),
                end_run_after_turn: commanded == Some(ControlOutcome::Completed),
                rate_limited: turn.rate_limited,
                wall_clock_exceeded: turn.wall_clock_exceeded,
                stop_reason: turn.stop_reason,
                harness_crashed: turn.harness_crashed,
                has_queued_prompts: self.shared.prompt_queue.lock().await.has_queued(),
                turn_limit_reached: self.budget.is_turn_limit_reached(),
            };
            match determine_run_outcome(&input) {
                RunOutcomeDecision::ContinueNextTurn => {}
                RunOutcomeDecision::AwaitInput => {
                    if let Some(end) = self.idle_until_next_prompt().await {
                        return end;
                    }
                }
                RunOutcomeDecision::Finalize {
                    outcome,
                    detail,
                    retry_after,
                } => {
                    return LoopEnd {
                        outcome,
                        detail,
                        retry_after,
                    };
                }
            }
        }
    }

    /// The pre-turn checks: budgets, cancel and an empty prompt queue end the run.
    async fn pre_turn_end(&self) -> Option<LoopEnd> {
        let (outcome, detail) = if self.budget.is_wall_clock_exceeded() {
            (RunOutcome::LimitReached, "Wall clock budget exceeded")
        } else if self.budget.is_turn_limit_reached() {
            (RunOutcome::LimitReached, "Turn budget reached")
        } else if self.shared.control.get().is_cancelled() {
            (RunOutcome::Cancelled, "Run cancelled by control plane")
        } else if self.shared.prompt_queue.lock().await.is_empty() {
            (
                RunOutcome::EndTurn,
                "Turn ended normally with no queued prompts",
            )
        } else {
            return None;
        };
        Some(LoopEnd::new(outcome, detail))
    }

    /// Runs one turn: sends the queued prompts, waits for the answer, records how the turn ended
    /// and pushes new commits.
    async fn run_turn(&mut self, cx: &ConnectionTo<AcpAgent>) -> TurnResult {
        // Subscribe before the turn-start events go out: the control plane may send `Interrupt`
        // as soon as it has persisted them, and an interrupt outside a turn reaches nobody.
        let interrupt_rx = self.shared.interrupt_tx.subscribe();
        let blocks = self.begin_turn().await;
        let turn_started = Instant::now();
        let (prompt_res, wall_clock_exceeded) = self.await_prompt(cx, blocks, interrupt_rx).await;
        self.shared.pending_tool_calls.lock().await.end_interrupt();
        // The held context usage of the turn goes out before the turn's timing.
        self.ctx
            .context_usage
            .end_turn(turn_started, prompt_res.is_ok())
            .await;
        let mut turn = self.record_turn_end(prompt_res).await;
        turn.wall_clock_exceeded = wall_clock_exceeded;
        self.push_new_commits().await;
        turn
    }

    /// Takes the queued prompts into a new turn and returns the ACP prompt blocks.
    async fn begin_turn(&mut self) -> Vec<ContentBlock> {
        self.shared.control.update(RunControl::on_turn_start);
        self.turn_index += 1;
        let turn_id = format!("turn_{}", self.turn_index);
        self.translator.lock().await.set_turn_id(&turn_id);

        let (prompts, start_events) = self.shared.prompt_queue.lock().await.start_turn(&turn_id);
        if let Some(jobs) = self.shared.jobs.get() {
            jobs.delivered(&prompts);
        }
        for ev in start_events {
            send_body(
                &self.ctx.outbound_tx,
                agent_message::Body::TranscriptEvent(ev),
            )
            .await;
        }
        let prepend_summary = if self.turn_index == 1 && !self.is_resumed {
            self.ctx
                .assign
                .continuation
                .as_ref()
                .map(|c| c.summary.as_str())
        } else {
            None
        };
        // The memory block goes before the first turn of every run, also of a resumed session
        // (the memories may have changed since); later turns do not repeat it. It is not emitted
        // into the transcript: the control plane keeps it with the run.
        let memory_block =
            (self.turn_index == 1).then_some(self.ctx.assign.memory_context.as_str());
        let mut blocks = build_acp_prompt_blocks(&prompts, prepend_summary, memory_block);
        if let Some(by) = self.interrupted_by.take() {
            blocks.insert(
                0,
                ContentBlock::Text(TextContent::new(format!(
                    "Your previous turn was interrupted by {by}."
                ))),
            );
        }
        blocks
    }

    /// Sends the prompt and waits for the response, a cancel or the wall-clock deadline. A cancel
    /// or the deadline sends `session/cancel` and waits a short time for the response. The flag is
    /// true if the deadline ended the wait.
    async fn await_prompt(
        &mut self,
        cx: &ConnectionTo<AcpAgent>,
        blocks: Vec<ContentBlock>,
        interrupt_rx: broadcast::Receiver<Interrupt>,
    ) -> (Result<PromptResponse, agent_client_protocol::Error>, bool) {
        let prompt_fut = cx
            .send_request(PromptRequest::new(
                SessionId::new(&*self.session_id),
                blocks,
            ))
            .block_task();
        tokio::pin!(prompt_fut);

        let mut interrupt_rx = Some(interrupt_rx);
        let remaining_wall_clock = self.budget.remaining_wall_clock().unwrap_or(NO_DEADLINE);
        let deadline = tokio::time::sleep(remaining_wall_clock);
        tokio::pin!(deadline);

        // A closed cancel channel only stops the cancel branch; the deadline stays active.
        let mut wall_clock_exceeded = false;
        let mut needs_cancel = false;
        let mut prompt_res = None;
        while prompt_res.is_none() && !needs_cancel {
            tokio::select! {
                // A response that is ready wins over a cancel or an interrupt that arrives with it.
                biased;
                res = &mut prompt_fut => {
                    prompt_res = Some(res);
                }
                recv_res = recv_broadcast(&mut self.cancel_rx) => match recv_res {
                    Ok(_reason) => {
                        self.shared.control.update(RunControl::on_cancel);
                        needs_cancel = true;
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        self.cancel_rx = None;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        needs_cancel = self.shared.control.get().is_cancelled();
                    }
                },
                recv_res = recv_broadcast(&mut interrupt_rx) => match recv_res {
                    // An interrupt names the turn the board member saw; one for another turn
                    // (its own has ended) is stale.
                    Ok(interrupt) if interrupt.turn_id == format!("turn_{}", self.turn_index) => {
                        self.shared.pending_tool_calls.lock().await.interrupt(&interrupt.by);
                        self.interrupted_by = Some(interrupt.by);
                        needs_cancel = true;
                    }
                    Err(broadcast::error::RecvError::Closed) => interrupt_rx = None,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                },
                () = &mut deadline => {
                    wall_clock_exceeded = true;
                    needs_cancel = true;
                }
            }
        }

        let res = if let Some(res) = prompt_res {
            res
        } else {
            cx.send_notification(CancelNotification::new(SessionId::new(&*self.session_id)))
                .ok();
            if let Ok(res) =
                tokio::time::timeout(self.ctx.timeouts.cancel_response, &mut prompt_fut).await
            {
                res
            } else {
                let mut err = agent_client_protocol::Error::internal_error();
                err.message = "timed out waiting for prompt response after cancel".into();
                Err(err)
            }
        };
        (res, wall_clock_exceeded)
    }

    /// Records the `TurnEnded` event of the turn.
    async fn record_turn_end(
        &mut self,
        prompt_res: Result<PromptResponse, agent_client_protocol::Error>,
    ) -> TurnResult {
        let mut turn = TurnResult {
            rate_limited: None,
            harness_crashed: false,
            stop_reason: None,
            wall_clock_exceeded: false,
        };
        let (stop_reason, detail) = match prompt_res {
            Ok(resp) => {
                let proto_stop_reason = acp_to_proto_stop_reason(resp.stop_reason);
                turn.stop_reason = Some(proto_stop_reason);
                // Ordering: the ACP dispatch loop runs each notification handler to completion
                // before it routes the next message, so every chunk of this turn was already
                // queued to `outbound_tx` before `prompt_res` resolved. TurnEnded cannot overtake
                // them.
                self.budget.record_turn();
                // Only a harness that took the cancel (stop reason `Cancelled`) was interrupted;
                // a turn that completed first keeps its real stop reason and ends as usual.
                match &self.interrupted_by {
                    Some(by) if proto_stop_reason == StopReason::Cancelled => {
                        (StopReason::Cancelled, format!("Interrupted by {by}"))
                    }
                    _ => {
                        self.interrupted_by = None;
                        (proto_stop_reason, String::new())
                    }
                }
            }
            Err(e) => {
                // The harness did not end the turn cleanly (an error, or no answer to
                // `session/cancel` in time): the transcript does not claim an interrupt.
                self.interrupted_by = None;
                let (stop_reason, detail) = if let Some(rl) = parse_rate_limit(&e) {
                    let detail = rl.detail.clone();
                    turn.rate_limited = Some(rl);
                    (StopReason::RateLimited, detail)
                } else {
                    turn.harness_crashed = true;
                    (StopReason::Error, e.message)
                };
                (stop_reason, detail)
            }
        };
        let event = self
            .translator
            .lock()
            .await
            .translate_turn_ended_with_stop_reason(
                stop_reason,
                &detail,
                self.interrupted_by.as_deref(),
            );
        send_body(
            &self.ctx.outbound_tx,
            agent_message::Body::TranscriptEvent(event),
        )
        .await;
        turn
    }

    /// Pushes the task branch after a turn if commits were created.
    async fn push_new_commits(&mut self) {
        let tx = &self.ctx.outbound_tx;
        let push_started = Instant::now();
        let push_result = push_after_turn(
            &self.ctx.git,
            &self.ctx.workspace,
            &mut self.last_pushed_sha,
            self.diverged,
        )
        .await;
        // Nothing to push is not an operation worth a sample.
        if let Some(ok) = match &push_result {
            Ok(Some(pr)) => Some(pr.status() == PushStatus::Ok),
            Ok(None) => None,
            Err(_) => Some(false),
        } {
            send_timing(tx, RuntimeOperation::Push, push_started, ok).await;
        }
        if let Ok(Some(pr)) = push_result {
            if let Err(error) = self
                .ctx
                .outbox
                .lock()
                .await
                .set_last_pushed_sha(self.last_pushed_sha.clone())
            {
                tracing::warn!(error = %error, "failed to persist the last pushed sha");
            }
            self.shared.push_reports.lock().await.push(pr.clone());
            send_body(tx, agent_message::Body::PushReport(pr)).await;
        }
    }

    /// Waits (harness session kept up) for the next prompt after a normal turn end, for a pending
    /// job if there is one. `None` means a prompt arrived; otherwise the run ends.
    async fn idle_until_next_prompt(&mut self) -> Option<LoopEnd> {
        // A job ending during the wait changes nothing: its message is still to come.
        let waits_for_job = self.shared.jobs.get().is_some_and(Jobs::is_pending);
        let (phase, budget_detail) = if waits_for_job {
            (
                RunPhase::AwaitingJob,
                "Wall clock budget ended while waiting for a job",
            )
        } else {
            (
                RunPhase::AwaitingInput,
                "Wall clock budget ended while waiting for input",
            )
        };
        send_phase(&self.ctx.outbound_tx, phase).await;
        let woke = wait_for_input(
            IdleSignals {
                prompt_queue: &self.shared.prompt_queue,
                wake: &self.shared.input_wake,
                control: &self.shared.control,
            },
            &mut self.cancel_rx,
            self.budget.remaining_wall_clock(),
        )
        .await;
        let (outcome, detail) = match woke {
            IdleWake::Prompt => {
                send_phase(&self.ctx.outbound_tx, RunPhase::Running).await;
                return None;
            }
            IdleWake::Cancel => (RunOutcome::Cancelled, "Run cancelled by control plane"),
            IdleWake::Release => match self.shared.control.get().release_outcome() {
                ControlOutcome::Blocked => (
                    RunOutcome::Blocked,
                    "Nobody answered the blocking question in time",
                ),
                _ => (RunOutcome::EndTurn, "Released while waiting for input"),
            },
            // No work was cut off, so this is not LimitReached.
            IdleWake::BudgetEnded => (RunOutcome::EndTurn, budget_detail),
        };
        Some(LoopEnd::new(outcome, detail))
    }
}
