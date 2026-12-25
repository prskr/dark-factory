//! The delivery of one stream: events in ULID order within the window, resent with backoff until
//! acked, and a status every 15 seconds.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use df_proto::webhook::v1::{
    Ack, AckOutcome, ControlMessage, ReceiverMessage, Status as SpoolStatus, control_message,
    receiver_message,
};
use futures::{Stream, StreamExt as _};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tonic::Status;
use ulid::Ulid;

use super::Link;
use crate::intake::Intake;
use crate::metrics::Reason;

const STATUS_INTERVAL: Duration = Duration::from_secs(15);
const FIRST_DELAY: Duration = Duration::from_secs(1);
const MAX_DELAY: Duration = Duration::from_secs(300);

type Outbound = mpsc::Sender<Result<ReceiverMessage, Status>>;

/// When an unacked event goes out again.
struct Sent {
    next: Instant,
    delay: Duration,
}

/// Runs until the stream ends.
pub(super) async fn run<S>(link: &Link, mut inbound: S, outbound: Outbound)
where
    S: Stream<Item = Result<ControlMessage, Status>> + Unpin,
{
    let mut sent = BTreeMap::new();
    // Nothing is delivered before the control plane said which routes it has.
    let mut routed = false;
    let mut changes = link.intake.changes();
    let mut status = tokio::time::interval(STATUS_INTERVAL);
    loop {
        if routed && deliver(link, &mut sent, &outbound).await.is_none() {
            return;
        }
        let resend = sent.values().map(|s: &Sent| s.next).min();
        tokio::select! {
            biased;
            message = inbound.next() => {
                let Some(Ok(message)) = message else {
                    return;
                };
                match message.message {
                    Some(control_message::Message::Routes(routes)) => {
                        let applied = blocking(&link.intake, move |intake| {
                            intake.apply_routes(routes.routes)
                        })
                        .await;
                        match applied {
                            Some(Ok(())) => routed = true,
                            error => {
                                tracing::warn!(?error, "routes not applied");
                                return;
                            }
                        }
                    }
                    Some(control_message::Message::Ack(ack)) => {
                        acknowledge(&link.intake, &mut sent, &ack).await;
                    }
                    None => {}
                }
            }
            _ = status.tick() => {
                let message = receiver_message::Message::Status(spool_status(link));
                if send(&outbound, message).await.is_none() {
                    return;
                }
            }
            _ = changes.changed() => {}
            () = sleep_until(resend) => {}
        }
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Spool work off the async threads; `None` if it panicked.
async fn blocking<T: Send + 'static>(
    intake: &Arc<Intake>,
    work: impl FnOnce(&Intake) -> T + Send + 'static,
) -> Option<T> {
    let intake = intake.clone();
    tokio::task::spawn_blocking(move || work(&intake))
        .await
        .ok()
}

/// `None`: the peer is gone.
async fn send(outbound: &Outbound, message: receiver_message::Message) -> Option<()> {
    let message = ReceiverMessage {
        message: Some(message),
    };
    outbound.send(Ok(message)).await.ok()
}

/// Fills the window and sends what is due.
async fn deliver(link: &Link, sent: &mut BTreeMap<Ulid, Sent>, outbound: &Outbound) -> Option<()> {
    let waiting: Vec<Ulid> = sent.keys().copied().collect();
    let window = link.delivery.in_flight;
    // The events still in the window, then the next ones up to its size.
    let ids = blocking(&link.intake, move |intake| {
        let mut ids: Vec<Ulid> = waiting
            .iter()
            .copied()
            .filter(|id| intake.deliverable(*id))
            .collect();
        let free = window.saturating_sub(ids.len());
        let next = intake
            .spool()
            .ids()
            .into_iter()
            .filter(|id| !waiting.contains(id) && intake.deliverable(*id))
            .take(free);
        ids.extend(next);
        ids
    })
    .await?;
    sent.retain(|id, _| ids.contains(id));
    let now = Instant::now();
    for id in ids {
        let entry = sent.entry(id).or_insert(Sent {
            next: now,
            delay: Duration::ZERO,
        });
        if entry.next > now {
            continue;
        }
        entry.delay = (entry.delay * 2).clamp(FIRST_DELAY, MAX_DELAY);
        entry.next = now + entry.delay;
        let record = blocking(&link.intake, move |intake| intake.spool().read(id)).await?;
        if let Some(event) = record.and_then(|record| record.event) {
            send(outbound, receiver_message::Message::Event(event)).await?;
        }
    }
    Some(())
}

/// Deletes an acked event. An ack for an event that is not in flight is ignored.
async fn acknowledge(intake: &Arc<Intake>, sent: &mut BTreeMap<Ulid, Sent>, ack: &Ack) {
    let outcome = ack.outcome();
    let Ok(id) = ack.event_id.parse::<Ulid>() else {
        return;
    };
    if outcome == AckOutcome::Unspecified || sent.remove(&id).is_none() {
        return;
    }
    blocking(intake, move |intake| {
        if outcome == AckOutcome::Rejected {
            intake.reject(id, Reason::ControlPlane);
        } else {
            intake.spool().remove(id);
        }
    })
    .await;
}

fn spool_status(link: &Link) -> SpoolStatus {
    let stats = link.intake.spool().stats();
    let timestamp = |time: SystemTime| {
        jiff::Timestamp::try_from(time)
            .ok()
            .map(df_proto::time::to_proto)
    };
    let max_age = link.delivery.retention_max_age;
    SpoolStatus {
        spool_events: stats.events,
        spool_bytes: stats.bytes,
        oldest_event: stats.oldest.and_then(timestamp),
        dropped_total: link.intake.metrics.dropped_total(),
        rejected_total: link.intake.metrics.rejected_total(),
        retention_max_age: Some(df_proto::pbjson_types::Duration {
            seconds: i64::try_from(max_age.as_secs()).unwrap_or(i64::MAX),
            nanos: 0,
        }),
        retention_max_bytes: link.delivery.retention_max_bytes,
    }
}
