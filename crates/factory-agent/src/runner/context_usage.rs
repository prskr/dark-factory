//! Context usage of the harness (`usage_update`) as `ContextUsage` messages.
//!
//! A harness can report on every streamed token delta, so the runtime sends at most one message
//! per [`INTERVAL`]. The latest value inside the interval is held; a timer sends it when the
//! interval is over, the turn end sends it before the turn's timing and the run end before the
//! `RunReport`. A value equal to the last one sent is not sent again.
//!
//! One task owns the state and sends every message, so no lock is held across a send and the
//! messages keep the order of the calls.

use std::time::{Duration, Instant};

use df_proto::agent::v1::{AgentMessage, ContextUsage, RuntimeOperation, agent_message};
use tokio::sync::{mpsc, oneshot};

use super::{AbortOnDrop, send_body, send_duration};

/// Minimum time between two `ContextUsage` messages (not configurable).
const INTERVAL: Duration = Duration::from_secs(5);

enum Command {
    Report(ContextUsage, oneshot::Sender<()>),
    EndTurn {
        /// Measured when the turn ended, so a wait for the channel does not count.
        elapsed: Duration,
        ok: bool,
        done: oneshot::Sender<()>,
    },
    Flush(oneshot::Sender<()>),
}

/// Turns the `usage_update`s of one harness session into rate limited `ContextUsage` messages.
pub(crate) struct ContextUsageForwarder {
    commands: mpsc::UnboundedSender<Command>,
    /// The task that owns the state; aborted with the forwarder.
    _task: AbortOnDrop<()>,
}

impl ContextUsageForwarder {
    pub(crate) fn new(tx: mpsc::Sender<AgentMessage>) -> Self {
        let (commands, rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(UsageSender::default().run(tx, rx));
        Self {
            commands,
            _task: AbortOnDrop::new(task),
        }
    }

    /// Takes a value the harness reported: sent when the interval is over, else held. Returns
    /// when the value is handled.
    pub(crate) async fn report(&self, used: u64, size: u64) {
        let (ack, done) = oneshot::channel();
        if self
            .commands
            .send(Command::Report(ContextUsage { used, size }, ack))
            .is_ok()
        {
            done.await.ok();
        }
    }

    /// The turn ended: sends the held value, then the turn's `RuntimeTiming`.
    pub(crate) async fn end_turn(&self, started: Instant, ok: bool) {
        let elapsed = started.elapsed();
        self.command(|done| Command::EndTurn { elapsed, ok, done })
            .await;
    }

    /// The run ends: sends the held value now. Returns when it is in the channel.
    pub(crate) async fn flush(&self) {
        self.command(Command::Flush).await;
    }

    async fn command(&self, command: impl FnOnce(oneshot::Sender<()>) -> Command) {
        let (done, wait) = oneshot::channel();
        if self.commands.send(command(done)).is_ok() {
            wait.await.ok();
        }
    }
}

#[derive(Default)]
struct UsageSender {
    last_sent: Option<ContextUsage>,
    last_sent_at: Option<tokio::time::Instant>,
    /// The latest reported value that was not sent yet.
    held: Option<ContextUsage>,
}

impl UsageSender {
    async fn run(
        mut self,
        tx: mpsc::Sender<AgentMessage>,
        mut commands: mpsc::UnboundedReceiver<Command>,
    ) {
        loop {
            // A held value always has a send before it, so the due time exists.
            let due = self.last_sent_at.map(|at| at + INTERVAL);
            let timer = async {
                match (&self.held, due) {
                    (Some(_), Some(due)) => tokio::time::sleep_until(due).await,
                    _ => std::future::pending().await,
                }
            };
            tokio::select! {
                () = timer => self.send_held(&tx).await,
                command = commands.recv() => match command {
                    Some(Command::Report(value, ack)) => {
                        self.report(value, &tx).await;
                        ack.send(()).ok();
                    }
                    Some(Command::EndTurn { elapsed, ok, done }) => {
                        self.send_held(&tx).await;
                        send_duration(&tx, RuntimeOperation::Turn, elapsed, ok).await;
                        done.send(()).ok();
                    }
                    Some(Command::Flush(done)) => {
                        self.send_held(&tx).await;
                        done.send(()).ok();
                    }
                    None => return,
                },
            }
        }
    }

    async fn report(&mut self, value: ContextUsage, tx: &mpsc::Sender<AgentMessage>) {
        self.held = (self.last_sent.as_ref() != Some(&value)).then_some(value);
        let interval_over = self
            .last_sent_at
            .is_none_or(|at| tokio::time::Instant::now() >= at + INTERVAL);
        if interval_over {
            self.send_held(tx).await;
        }
    }

    async fn send_held(&mut self, tx: &mpsc::Sender<AgentMessage>) {
        let Some(value) = self.held.take() else {
            return;
        };
        self.last_sent = Some(value);
        send_body(tx, agent_message::Body::ContextUsage(value)).await;
        // After the send: a wait for a full channel does not shorten the next interval.
        self.last_sent_at = Some(tokio::time::Instant::now());
    }
}
