//! PostgreSQL `LISTEN` / `NOTIFY` fan-out (design D5).
//!
//! Channels:
//! - `task_changed` `{task_id}`
//! - `run_changed` `{run_id, task_id}`
//! - `transcript_event` `{task_id, id}`
//! - `task_message_queued` `{task_id}`
//! - `task_message_changed` `{task_id}` (a queued message was edited or removed)
//! - `request_changed` `{task_id, request_id}`
//! - `run_interrupt` `{run_id, by}` (a board member interrupts the turn of the run)
//! - `release_idle` `{run_id}` (the scheduler needs the slot of an idle chat run)
//! - `egress_policy` `{}`
//! - `outbox` `{}` (a job was enqueued)
//! - `image_build_changed` `{build_id}` (an image build started, changed state or was cancelled)
//! - `image_build_log` `{build_id, id}` (a log chunk of an image build was stored)

use std::time::Duration;

use df_core::{ImageBuildId, RequestId, RunId, TaskId};
use serde::{Deserialize, Serialize};
use sqlx::PgExecutor;
use sqlx::postgres::{PgListener, PgPool};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tracing::warn;

use crate::pool::DbError;

/// First wait before reconnecting the listener; doubles up to [`MAX_BACKOFF`].
const INITIAL_BACKOFF: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(5);

pub const CHANNEL_TASK_CHANGED: &str = "task_changed";
pub const CHANNEL_RUN_CHANGED: &str = "run_changed";
pub const CHANNEL_TRANSCRIPT_EVENT: &str = "transcript_event";
pub const CHANNEL_TASK_MESSAGE_QUEUED: &str = "task_message_queued";
pub const CHANNEL_TASK_MESSAGE_CHANGED: &str = "task_message_changed";
pub const CHANNEL_REQUEST_CHANGED: &str = "request_changed";
pub const CHANNEL_RUN_INTERRUPT: &str = "run_interrupt";
pub const CHANNEL_RELEASE_IDLE: &str = "release_idle";
pub const CHANNEL_EGRESS_POLICY: &str = "egress_policy";
pub const CHANNEL_OUTBOX: &str = "outbox";
pub const CHANNEL_IMAGE_BUILD_CHANGED: &str = "image_build_changed";
pub const CHANNEL_IMAGE_BUILD_LOG: &str = "image_build_log";

pub const ALL_CHANNELS: &[&str] = &[
    CHANNEL_IMAGE_BUILD_CHANGED,
    CHANNEL_IMAGE_BUILD_LOG,
    CHANNEL_TASK_CHANGED,
    CHANNEL_RUN_CHANGED,
    CHANNEL_TRANSCRIPT_EVENT,
    CHANNEL_TASK_MESSAGE_QUEUED,
    CHANNEL_TASK_MESSAGE_CHANGED,
    CHANNEL_REQUEST_CHANGED,
    CHANNEL_RUN_INTERRUPT,
    CHANNEL_RELEASE_IDLE,
    CHANNEL_EGRESS_POLICY,
    CHANNEL_OUTBOX,
];

/// Typed notification payload carried over PostgreSQL `LISTEN`/`NOTIFY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notification {
    TaskChanged {
        task_id: TaskId,
    },
    RunChanged {
        run_id: RunId,
        task_id: TaskId,
    },
    TranscriptEvent {
        task_id: TaskId,
        id: i64,
    },
    TaskMessageQueued {
        task_id: TaskId,
    },
    TaskMessageChanged {
        task_id: TaskId,
    },
    /// A request of the task was raised, decided or closed.
    RequestChanged {
        task_id: TaskId,
        request_id: RequestId,
    },
    /// A board member interrupts the running turn of the run. Best effort: nothing stores it.
    RunInterrupt {
        run_id: RunId,
        /// Display name of the board member.
        by: String,
        /// The open turn the interrupt is for (`turn_id` of its `TurnStarted`).
        turn_id: String,
    },
    /// A chat is queued and no chat slot is free: the session of this idle chat run releases it
    /// like an expired keep-alive. Best effort: the scheduler asks again while the chat waits.
    ReleaseIdle {
        run_id: RunId,
    },
    EgressPolicy,
    /// An outbox job was enqueued.
    Outbox,
    /// An image build was started, changed its state or was cancelled; a succeeded build lets
    /// the scheduler start the runs that wait for the image.
    ImageBuildChanged {
        build_id: ImageBuildId,
    },
    /// A log chunk of the image build was stored (`id` of `image_build_logs`).
    ImageBuildLog {
        build_id: ImageBuildId,
        id: i64,
    },
    /// Emitted after the listener recovers from a connection loss so subscribers
    /// can resynchronize against the database.
    Reconnected,
}

#[derive(Serialize, Deserialize)]
struct TaskIdPayload {
    task_id: TaskId,
}

#[derive(Serialize, Deserialize)]
struct RunChangedPayload {
    run_id: RunId,
    task_id: TaskId,
}

#[derive(Serialize, Deserialize)]
struct TranscriptEventPayload {
    task_id: TaskId,
    id: i64,
}

#[derive(Serialize, Deserialize)]
struct RequestChangedPayload {
    task_id: TaskId,
    request_id: RequestId,
}

#[derive(Serialize, Deserialize)]
struct RunInterruptPayload {
    run_id: RunId,
    by: String,
    turn_id: String,
}

#[derive(Serialize, Deserialize)]
struct RunIdPayload {
    run_id: RunId,
}

#[derive(Serialize, Deserialize)]
struct EmptyPayload {}

#[derive(Serialize, Deserialize)]
struct ImageBuildPayload {
    build_id: ImageBuildId,
}

#[derive(Serialize, Deserialize)]
struct ImageBuildLogPayload {
    build_id: ImageBuildId,
    id: i64,
}

impl Notification {
    /// Returns the PostgreSQL channel name for this notification, or `None` for local-only
    /// variants (`Reconnected`).
    pub const fn channel(&self) -> Option<&'static str> {
        match self {
            Self::TaskChanged { .. } => Some(CHANNEL_TASK_CHANGED),
            Self::RunChanged { .. } => Some(CHANNEL_RUN_CHANGED),
            Self::TranscriptEvent { .. } => Some(CHANNEL_TRANSCRIPT_EVENT),
            Self::TaskMessageQueued { .. } => Some(CHANNEL_TASK_MESSAGE_QUEUED),
            Self::TaskMessageChanged { .. } => Some(CHANNEL_TASK_MESSAGE_CHANGED),
            Self::RequestChanged { .. } => Some(CHANNEL_REQUEST_CHANGED),
            Self::RunInterrupt { .. } => Some(CHANNEL_RUN_INTERRUPT),
            Self::ReleaseIdle { .. } => Some(CHANNEL_RELEASE_IDLE),
            Self::EgressPolicy => Some(CHANNEL_EGRESS_POLICY),
            Self::Outbox => Some(CHANNEL_OUTBOX),
            Self::ImageBuildChanged { .. } => Some(CHANNEL_IMAGE_BUILD_CHANGED),
            Self::ImageBuildLog { .. } => Some(CHANNEL_IMAGE_BUILD_LOG),
            Self::Reconnected => None,
        }
    }

    /// Serializes the notification payload to JSON.
    pub fn to_payload_json(&self) -> Result<String, serde_json::Error> {
        match *self {
            Self::TaskChanged { task_id }
            | Self::TaskMessageQueued { task_id }
            | Self::TaskMessageChanged { task_id } => {
                serde_json::to_string(&TaskIdPayload { task_id })
            }
            Self::RunChanged { run_id, task_id } => {
                serde_json::to_string(&RunChangedPayload { run_id, task_id })
            }
            Self::TranscriptEvent { task_id, id } => {
                serde_json::to_string(&TranscriptEventPayload { task_id, id })
            }
            Self::RequestChanged {
                task_id,
                request_id,
            } => serde_json::to_string(&RequestChangedPayload {
                task_id,
                request_id,
            }),
            Self::RunInterrupt {
                run_id,
                ref by,
                ref turn_id,
            } => serde_json::to_string(&RunInterruptPayload {
                run_id,
                by: by.clone(),
                turn_id: turn_id.clone(),
            }),
            Self::ReleaseIdle { run_id } => serde_json::to_string(&RunIdPayload { run_id }),
            Self::EgressPolicy | Self::Outbox => serde_json::to_string(&EmptyPayload {}),
            Self::ImageBuildChanged { build_id } => {
                serde_json::to_string(&ImageBuildPayload { build_id })
            }
            Self::ImageBuildLog { build_id, id } => {
                serde_json::to_string(&ImageBuildLogPayload { build_id, id })
            }
            Self::Reconnected => Err(serde::ser::Error::custom(
                "Notification::Reconnected is local-only and has no wire payload",
            )),
        }
    }

    /// Parses a `(channel, payload)` pair emitted by PostgreSQL `NOTIFY`.
    pub fn from_channel_and_payload(
        channel: &str,
        payload: &str,
    ) -> Result<Self, serde_json::Error> {
        match channel {
            CHANNEL_TASK_CHANGED => {
                let p: TaskIdPayload = serde_json::from_str(payload)?;
                Ok(Self::TaskChanged { task_id: p.task_id })
            }
            CHANNEL_RUN_CHANGED => {
                let p: RunChangedPayload = serde_json::from_str(payload)?;
                Ok(Self::RunChanged {
                    run_id: p.run_id,
                    task_id: p.task_id,
                })
            }
            CHANNEL_TRANSCRIPT_EVENT => {
                let p: TranscriptEventPayload = serde_json::from_str(payload)?;
                Ok(Self::TranscriptEvent {
                    task_id: p.task_id,
                    id: p.id,
                })
            }
            CHANNEL_TASK_MESSAGE_QUEUED => {
                let p: TaskIdPayload = serde_json::from_str(payload)?;
                Ok(Self::TaskMessageQueued { task_id: p.task_id })
            }
            CHANNEL_TASK_MESSAGE_CHANGED => {
                let p: TaskIdPayload = serde_json::from_str(payload)?;
                Ok(Self::TaskMessageChanged { task_id: p.task_id })
            }
            CHANNEL_REQUEST_CHANGED => {
                let p: RequestChangedPayload = serde_json::from_str(payload)?;
                Ok(Self::RequestChanged {
                    task_id: p.task_id,
                    request_id: p.request_id,
                })
            }
            CHANNEL_RUN_INTERRUPT => {
                let p: RunInterruptPayload = serde_json::from_str(payload)?;
                Ok(Self::RunInterrupt {
                    run_id: p.run_id,
                    by: p.by,
                    turn_id: p.turn_id,
                })
            }
            CHANNEL_RELEASE_IDLE => {
                let p: RunIdPayload = serde_json::from_str(payload)?;
                Ok(Self::ReleaseIdle { run_id: p.run_id })
            }
            CHANNEL_EGRESS_POLICY => {
                let _: EmptyPayload = serde_json::from_str(payload)?;
                Ok(Self::EgressPolicy)
            }
            CHANNEL_OUTBOX => {
                let _: EmptyPayload = serde_json::from_str(payload)?;
                Ok(Self::Outbox)
            }
            CHANNEL_IMAGE_BUILD_CHANGED => {
                let p: ImageBuildPayload = serde_json::from_str(payload)?;
                Ok(Self::ImageBuildChanged {
                    build_id: p.build_id,
                })
            }
            CHANNEL_IMAGE_BUILD_LOG => {
                let p: ImageBuildLogPayload = serde_json::from_str(payload)?;
                Ok(Self::ImageBuildLog {
                    build_id: p.build_id,
                    id: p.id,
                })
            }
            other => Err(serde::de::Error::custom(format!(
                "unknown notification channel `{other}`"
            ))),
        }
    }
}

/// Publishes a [`Notification`] using `SELECT pg_notify($1, $2)`.
///
/// PostgreSQL `NOTIFY` is transactional: when executed on `&mut *tx` before `tx.commit()`,
/// notifications are delivered atomically upon transaction commit and discarded on rollback.
/// Returns [`DbError::InvalidData`] if called with [`Notification::Reconnected`], which is a
/// local-only signal emitted by [`Notifier`].
pub async fn publish<'e, E>(executor: E, notification: &Notification) -> Result<(), DbError>
where
    E: PgExecutor<'e>,
{
    let Some(channel) = notification.channel() else {
        return Err(DbError::InvalidData(
            "Notification::Reconnected is local-only and cannot be published via pg_notify".into(),
        ));
    };
    let payload = notification.to_payload_json()?;
    sqlx::query!("SELECT pg_notify($1, $2)", channel, payload)
        .execute(executor)
        .await?;
    Ok(())
}

/// Process-wide PostgreSQL `LISTEN` fan-out to `tokio::sync::broadcast` subscribers.
pub struct Notifier {
    tx: broadcast::Sender<Notification>,
    task: JoinHandle<()>,
}

impl Notifier {
    /// Connects a dedicated [`PgListener`] on `pool`, subscribes to all Dark Factory channels,
    /// and spawns a resilient background fan-out task that reconnects on transient errors.
    pub async fn start(pool: &PgPool) -> Result<Self, DbError> {
        let mut listener = PgListener::connect_with(pool).await?;
        listener.listen_all(ALL_CHANNELS.iter().copied()).await?;

        let (tx, _) = broadcast::channel(1024);
        let task = tokio::spawn(fan_out(listener, tx.clone(), pool.clone()));

        Ok(Self { tx, task })
    }

    /// Creates a new broadcast receiver for incoming [`Notification`]s.
    pub fn subscribe(&self) -> broadcast::Receiver<Notification> {
        self.tx.subscribe()
    }

    /// How many receivers of [`Self::subscribe`] exist; tests wait on it until a session listens.
    pub fn subscribers(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn next_backoff(backoff: Duration) -> Duration {
    (backoff * 2).min(MAX_BACKOFF)
}

/// Forwards the notifications of `listener` to `tx` until `pool` is closed, reconnecting after
/// connection errors.
async fn fan_out(mut listener: PgListener, tx: broadcast::Sender<Notification>, pool: PgPool) {
    let mut backoff = INITIAL_BACKOFF;
    loop {
        match listener.try_recv().await {
            Ok(Some(msg)) => {
                backoff = INITIAL_BACKOFF;
                forward(&tx, msg.channel(), msg.payload());
            }
            Ok(None) => {
                backoff = INITIAL_BACKOFF;
                warn!(
                    "pg_notify listener reconnected after connection loss; notifying subscribers to resync"
                );
                tx.send(Notification::Reconnected).ok(); // receiver may be gone
            }
            Err(err) => {
                if pool.is_closed() {
                    return;
                }
                warn!(
                    error = %err,
                    ?backoff,
                    "pg_notify listener error; reconnecting and notifying subscribers to resync"
                );
                tokio::time::sleep(backoff).await;
                backoff = next_backoff(backoff);
                let Some(new_listener) = reconnect(&pool, &mut backoff).await else {
                    return;
                };
                listener = new_listener;
                tx.send(Notification::Reconnected).ok(); // receiver may be gone
            }
        }
    }
}

/// Broadcasts the notification of `payload`; a malformed payload is logged and dropped.
fn forward(tx: &broadcast::Sender<Notification>, channel: &str, payload: &str) {
    match Notification::from_channel_and_payload(channel, payload) {
        Ok(notification) => {
            tx.send(notification).ok(); // receiver may be gone
        }
        Err(err) => {
            warn!(channel, payload, error = %err, "ignoring malformed pg_notify payload");
        }
    }
}

/// Connects a new listener, retrying with `backoff`. `None` once the pool is closed.
async fn reconnect(pool: &PgPool, backoff: &mut Duration) -> Option<PgListener> {
    loop {
        if pool.is_closed() {
            return None;
        }
        match PgListener::connect_with(pool).await {
            Ok(mut listener) => match listener.listen_all(ALL_CHANNELS.iter().copied()).await {
                Ok(()) => return Some(listener),
                Err(error) => warn!(error = %error, "failed to re-subscribe pg_notify channels"),
            },
            Err(error) => warn!(error = %error, "failed to reconnect pg_notify listener"),
        }
        tokio::time::sleep(*backoff).await;
        *backoff = next_backoff(*backoff);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn notification_published_on_one_connection_reaches_subscriber() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let notifier = Notifier::start(&pool).await.expect("start notifier");
        let mut rx1 = notifier.subscribe();
        let mut rx2 = notifier.subscribe();

        // Publishing `Notification::Reconnected` must be rejected rather than sent on a channel.
        let err = publish(&pool, &Notification::Reconnected)
            .await
            .expect_err("publishing Reconnected must fail");
        assert!(matches!(err, DbError::InvalidData(_)));

        let task_id = TaskId::new();
        let run_id = RunId::new();

        let notifications = [
            Notification::TaskChanged { task_id },
            Notification::RunChanged { run_id, task_id },
            Notification::TranscriptEvent { task_id, id: 42 },
            Notification::TaskMessageQueued { task_id },
            Notification::TaskMessageChanged { task_id },
            Notification::RequestChanged {
                task_id,
                request_id: RequestId::new(),
            },
            Notification::RunInterrupt {
                run_id,
                by: "Peter Kurfer".into(),
                turn_id: "turn_1".into(),
            },
            Notification::EgressPolicy,
            Notification::Outbox,
            Notification::ImageBuildChanged {
                build_id: ImageBuildId::new(),
            },
            Notification::ImageBuildLog {
                build_id: ImageBuildId::new(),
                id: 7,
            },
        ];

        for expected in &notifications {
            publish(&pool, expected)
                .await
                .expect("publish notification");

            let got1 = tokio::time::timeout(Duration::from_secs(5), rx1.recv())
                .await
                .expect("timeout waiting on rx1")
                .expect("rx1 recv");
            let got2 = tokio::time::timeout(Duration::from_secs(5), rx2.recv())
                .await
                .expect("timeout waiting on rx2")
                .expect("rx2 recv");

            assert_eq!(&got1, expected);
            assert_eq!(&got2, expected);
        }
    }

    #[tokio::test]
    async fn notifier_recovers_after_backend_termination_and_emits_reconnected() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let notifier = Notifier::start(&pool).await.expect("start notifier");
        let mut rx = notifier.subscribe();

        // Terminate the listener backend session on PostgreSQL.
        sqlx::query(
            r"
            SELECT pg_terminate_backend(pid)
            FROM pg_stat_activity
            WHERE datname = current_database()
              AND pid <> pg_backend_pid()
              AND query LIKE 'LISTEN %'
            ",
        )
        .execute(&pool)
        .await
        .expect("terminate listener backend");

        let reconnected = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("timeout waiting for Reconnected notification")
            .expect("rx recv reconnected");
        assert_eq!(reconnected, Notification::Reconnected);

        // Subsequent notifications must still be delivered after recovery.
        let expected = Notification::TaskChanged {
            task_id: TaskId::new(),
        };
        publish(&pool, &expected)
            .await
            .expect("publish after reconnect");

        let got = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("timeout waiting for notification after reconnect")
            .expect("rx recv after reconnect");
        assert_eq!(got, expected);
    }
}
