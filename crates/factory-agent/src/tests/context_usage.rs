//! The `ContextUsage` messages the runtime derives from the harness's `usage_update`.

use std::time::Duration;

use agent_client_protocol::v1::schema::{Cost, SessionUpdate, UsageUpdate};
use df_proto::agent::v1::{AgentMessage, ContextUsage, RuntimeOperation, agent_message};
use tokio::sync::mpsc;
use tokio::time::{Instant, advance};

use crate::outbox::Outbox;
use crate::runner::{ContextUsageForwarder, forward_session_update};

fn forwarder() -> (ContextUsageForwarder, mpsc::Receiver<AgentMessage>) {
    let (tx, rx) = mpsc::channel(64);
    (ContextUsageForwarder::new(tx), rx)
}

/// What is in the channel now: `(used, size)` of a context usage, `None` for any other message.
fn drain(rx: &mut mpsc::Receiver<AgentMessage>) -> Vec<Option<(u64, u64)>> {
    let mut out = Vec::new();
    while let Ok(message) = rx.try_recv() {
        out.push(match message.body {
            Some(agent_message::Body::ContextUsage(c)) => Some((c.used, c.size)),
            _ => None,
        });
    }
    out
}

/// A `usage_update` of the harness goes through the same entry as every session update.
async fn update(forwarder: &ContextUsageForwarder, update: UsageUpdate) -> usize {
    let (tx, mut transcript_rx) = mpsc::channel(8);
    let translator =
        tokio::sync::Mutex::new(crate::transcript::TranscriptTranslator::new("t1", &[]));
    forward_session_update(
        &tx,
        &translator,
        forwarder,
        SessionUpdate::UsageUpdate(update),
    )
    .await;
    // Never a transcript event.
    std::iter::from_fn(|| transcript_rx.try_recv().ok()).count()
}

async fn report(forwarder: &ContextUsageForwarder, used: u64, size: u64) {
    assert_eq!(update(forwarder, UsageUpdate::new(used, size)).await, 0);
}

#[tokio::test(start_paused = true)]
async fn a_usage_update_of_the_harness_is_forwarded_as_context_usage() {
    let (forwarder, mut rx) = forwarder();

    report(&forwarder, 142_000, 200_000).await;

    assert_eq!(drain(&mut rx), [Some((142_000, 200_000))]);
}

#[tokio::test(start_paused = true)]
async fn the_cost_of_a_usage_update_is_not_forwarded() {
    let (forwarder, mut rx) = forwarder();

    update(
        &forwarder,
        UsageUpdate::new(10, 100).cost(Cost::new(1.5, "USD")),
    )
    .await;

    // `ContextUsage` has the fields `used` and `size` only.
    let message = rx.try_recv().expect("sent");
    assert_eq!(
        message.body,
        Some(agent_message::Body::ContextUsage(ContextUsage {
            used: 10,
            size: 100
        }))
    );
}

#[tokio::test(start_paused = true)]
async fn an_unchanged_value_is_sent_once() {
    let (forwarder, mut rx) = forwarder();

    report(&forwarder, 5, 100).await;
    advance(Duration::from_secs(6)).await;
    report(&forwarder, 5, 100).await;
    advance(Duration::from_secs(6)).await;
    forwarder.end_turn(Instant::now().into_std(), true).await;

    assert_eq!(drain(&mut rx), [Some((5, 100)), None]);
}

#[tokio::test(start_paused = true)]
async fn many_updates_in_one_turn_send_at_most_two_values_in_eight_seconds() {
    let (forwarder, mut rx) = forwarder();

    for i in 1..=40u64 {
        report(&forwarder, i, 200_000).await;
        advance(Duration::from_millis(200)).await;
    }
    let sent_while_running = drain(&mut rx);

    assert!(sent_while_running.len() <= 2, "{sent_while_running:?}");
    assert_eq!(sent_while_running.first(), Some(&Some((1, 200_000))));
    forwarder.end_turn(Instant::now().into_std(), true).await;
    // The latest value of the turn comes before the turn's timing.
    assert_eq!(drain(&mut rx), [Some((40, 200_000)), None]);
}

#[tokio::test(start_paused = true)]
async fn a_held_value_is_sent_when_the_interval_is_over_without_a_further_update() {
    let (forwarder, mut rx) = forwarder();
    let start = Instant::now();
    report(&forwarder, 1, 100).await;
    assert_eq!(drain(&mut rx), [Some((1, 100))]);
    advance(Duration::from_secs(2)).await;
    report(&forwarder, 2, 100).await;
    assert!(drain(&mut rx).is_empty());

    // Nothing else is reported: the timer sends the held value (time advances when all idle).
    let held = rx.recv().await.expect("the held value");

    assert_eq!(
        held.body,
        Some(agent_message::Body::ContextUsage(ContextUsage {
            used: 2,
            size: 100
        }))
    );
    assert_eq!(start.elapsed(), Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn a_value_after_the_turn_end_waits_the_interval_since_the_turn_end_message() {
    let (forwarder, mut rx) = forwarder();
    let start = Instant::now();
    report(&forwarder, 1, 100).await;
    advance(Duration::from_secs(2)).await;
    report(&forwarder, 2, 100).await;
    advance(Duration::from_secs(1)).await;
    forwarder.end_turn(Instant::now().into_std(), true).await;
    assert_eq!(drain(&mut rx), [Some((1, 100)), Some((2, 100)), None]);
    advance(Duration::from_secs(1)).await;
    report(&forwarder, 3, 100).await;

    // Five seconds after the turn end message (at 3 s), not at the old due time (5 s).
    advance(Duration::from_secs(3)).await;
    assert!(drain(&mut rx).is_empty(), "sent too early");
    let held = rx.recv().await.expect("the held value");

    assert_eq!(
        held.body,
        Some(agent_message::Body::ContextUsage(ContextUsage {
            used: 3,
            size: 100
        }))
    );
    assert_eq!(start.elapsed(), Duration::from_secs(8));
}

#[tokio::test(start_paused = true)]
async fn the_turn_end_sends_the_held_value_before_the_turn_timing() {
    let (forwarder, mut rx) = forwarder();
    report(&forwarder, 1, 100).await;
    advance(Duration::from_secs(1)).await;
    report(&forwarder, 2, 100).await;

    forwarder.end_turn(Instant::now().into_std(), true).await;

    let bodies: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
        .map(|m| m.body)
        .collect();
    assert_eq!(bodies.len(), 3);
    assert!(matches!(
        &bodies[1],
        Some(agent_message::Body::ContextUsage(c)) if c.used == 2
    ));
    assert!(matches!(
        &bodies[2],
        Some(agent_message::Body::RuntimeTiming(t)) if t.operation() == RuntimeOperation::Turn
    ));
}

#[tokio::test(start_paused = true)]
async fn an_update_between_turns_is_sent_at_once_after_the_interval_and_else_by_the_timer() {
    let (forwarder, mut rx) = forwarder();
    report(&forwarder, 90, 100).await;
    advance(Duration::from_secs(60)).await;
    drain(&mut rx);

    // After a compaction, outside a turn: the interval is over, so it goes out at once.
    report(&forwarder, 10, 100).await;
    assert_eq!(drain(&mut rx), [Some((10, 100))]);

    // A second one inside the interval waits for the timer; no turn end flushes it.
    report(&forwarder, 11, 100).await;
    assert!(drain(&mut rx).is_empty());
    let held = rx.recv().await.expect("the held value");
    assert!(matches!(
        held.body,
        Some(agent_message::Body::ContextUsage(c)) if c.used == 11
    ));
}

#[tokio::test(start_paused = true)]
async fn a_harness_without_usage_updates_causes_no_context_usage() {
    let (forwarder, mut rx) = forwarder();

    forwarder.end_turn(Instant::now().into_std(), true).await;
    advance(Duration::from_secs(30)).await;

    assert_eq!(drain(&mut rx), [None], "the turn timing only");
}

#[tokio::test(start_paused = true)]
async fn the_run_end_flush_sends_the_held_value_before_the_timer() {
    let (forwarder, mut rx) = forwarder();
    report(&forwarder, 1, 100).await;
    report(&forwarder, 2, 100).await;
    assert_eq!(drain(&mut rx), [Some((1, 100))]);

    // Release or cancel ends an idle run: no turn end, the forwarder is dropped next.
    forwarder.flush().await;

    assert_eq!(drain(&mut rx), [Some((2, 100))]);
}

#[tokio::test(start_paused = true)]
async fn the_turn_timing_does_not_count_the_wait_for_a_full_channel() {
    let (tx, mut rx) = mpsc::channel(2);
    let forwarder = ContextUsageForwarder::new(tx.clone());
    report(&forwarder, 1, 100).await;
    report(&forwarder, 2, 100).await;
    // The channel is full: the held value waits for capacity.
    tx.send(AgentMessage::default()).await.expect("send");
    let turn_started = Instant::now().into_std();

    let drain_later = async {
        advance(Duration::from_secs(10)).await;
        std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>()
    };
    let ((), mut first) = tokio::join!(forwarder.end_turn(turn_started, true), drain_later);
    first.extend(std::iter::from_fn(|| rx.try_recv().ok()));

    let timing = first
        .iter()
        .find_map(|m| match &m.body {
            Some(agent_message::Body::RuntimeTiming(t)) => Some(t.duration_ms),
            _ => None,
        })
        .expect("the turn timing");
    assert!(timing < 1_000, "{timing} ms");
}

#[tokio::test(start_paused = true)]
async fn the_interval_starts_when_the_value_enters_the_channel() {
    let (tx, mut rx) = mpsc::channel(1);
    let forwarder = ContextUsageForwarder::new(tx.clone());
    // The channel is full for ten seconds.
    tx.send(AgentMessage::default()).await.expect("send");
    let free_later = async {
        advance(Duration::from_secs(10)).await;
        rx.recv().await.expect("the filler")
    };
    tokio::join!(report(&forwarder, 1, 100), free_later);
    assert_eq!(drain(&mut rx), [Some((1, 100))]);

    // Inside the interval since the send completed: held, not sent.
    report(&forwarder, 2, 100).await;

    assert!(drain(&mut rx).is_empty(), "sent inside the interval");
}

#[tokio::test]
async fn a_context_usage_written_to_the_outbox_is_replayed_after_a_reconnect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut outbox = Outbox::open(dir.path(), "run-ctx", 1024 * 1024, 64 * 1024).expect("open");
    let body = agent_message::Body::ContextUsage(ContextUsage {
        used: 142_000,
        size: 200_000,
    });

    let seq = outbox
        .append(AgentMessage {
            seq: 0,
            body: Some(body.clone()),
        })
        .expect("append");

    // The stream was down: the new connection asks for everything after the acknowledged seq.
    let replay = outbox.read_unacknowledged(seq - 1).expect("replay");
    assert_eq!(replay.len(), 1);
    assert_eq!(replay[0].body, Some(body));
    outbox.acknowledge(seq).expect("ack");
    assert!(outbox.read_unacknowledged(0).expect("read").is_empty());
}
