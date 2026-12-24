//! The delivery over one stream, driven through channels: no sockets, so tokio time can be
//! paused. The gRPC port itself is tested in `server`.

use std::sync::Arc;
use std::time::Duration;

use df_proto::webhook::v1::{
    Ack, AckOutcome, ControlMessage, Event, ReceiverMessage, Route, Routes, control_message,
    receiver_message,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use super::*;
use crate::testing::{Harness, deliver, hmac_route, raw_route};

const SOON: Duration = Duration::from_millis(100);

fn link(harness: &Harness) -> Arc<Link> {
    let key = crate::testing::ControlPlaneKey::new();
    let verifier = Verifier::new("df-test", &[key.public_pem]).unwrap();
    let delivery = Delivery {
        in_flight: 8,
        retention_max_age: Duration::from_hours(168),
        retention_max_bytes: 1 << 30,
    };
    Link::new(harness.intake.clone(), verifier, delivery)
}

/// A control plane on one stream.
struct Stream {
    to_receiver: mpsc::Sender<Result<ControlMessage, Status>>,
    from_receiver: mpsc::Receiver<Result<ReceiverMessage, Status>>,
}

impl Stream {
    async fn open(link: &Arc<Link>) -> Self {
        let (to_receiver, inbound) = mpsc::channel(64);
        let (outbound, from_receiver) = mpsc::channel(64);
        link.start_session(ReceiverStream::new(inbound), outbound)
            .await;
        Self {
            to_receiver,
            from_receiver,
        }
    }

    async fn send(&self, message: control_message::Message) {
        let message = ControlMessage {
            message: Some(message),
        };
        self.to_receiver.send(Ok(message)).await.unwrap();
    }

    async fn push(&self, routes: Vec<Route>) {
        self.send(control_message::Message::Routes(Routes { routes }))
            .await;
    }

    async fn ack(&self, event: &Event, outcome: AckOutcome) {
        let ack = Ack {
            event_id: event.event_id.clone(),
            outcome: outcome.into(),
        };
        self.send(control_message::Message::Ack(ack)).await;
    }

    async fn next(&mut self) -> receiver_message::Message {
        let message = self.from_receiver.recv().await.expect("stream open");
        message.unwrap().message.unwrap()
    }

    async fn event(&mut self) -> Event {
        loop {
            if let receiver_message::Message::Event(event) = self.next().await {
                return event;
            }
        }
    }

    /// The bodies of the events that arrive before the stream is quiet for `quiet`.
    async fn bodies_within(&mut self, quiet: Duration) -> Vec<String> {
        let mut bodies = Vec::new();
        while let Ok(event) = tokio::time::timeout(quiet, self.event()).await {
            bodies.push(body(&event));
        }
        bodies
    }
}

fn body(event: &Event) -> String {
    String::from_utf8(event.body.to_vec()).unwrap()
}

fn routes() -> Vec<Route> {
    vec![hmac_route("github", "s3cret")]
}

#[tokio::test(start_paused = true)]
async fn events_go_out_in_order_with_a_window_of_eight_and_an_ack_deletes_the_file() {
    let harness = Harness::new(routes());
    for n in 0..20 {
        deliver(&harness, "github", "s3cret", &format!("{n:02}"));
    }
    let mut stream = Stream::open(&link(&harness)).await;
    stream.push(routes()).await;

    let mut first = Vec::new();
    for _ in 0..8 {
        first.push(stream.event().await);
    }
    let bodies: Vec<String> = first.iter().map(body).collect();
    assert_eq!(bodies, ["00", "01", "02", "03", "04", "05", "06", "07"]);
    assert!(
        stream.bodies_within(SOON).await.is_empty(),
        "window is full"
    );

    stream.ack(&first[0], AckOutcome::Applied).await;
    assert_eq!(stream.bodies_within(SOON).await, ["08"]);
    assert_eq!(harness.records().len(), 19);

    stream.ack(&first[1], AckOutcome::Rejected).await;
    assert_eq!(stream.bodies_within(SOON).await, ["09"]);
    assert_eq!(harness.records().len(), 18);
    assert_eq!(harness.rejected("control_plane"), 1.0);
}

#[tokio::test(start_paused = true)]
async fn without_an_ack_an_event_is_resent_with_a_growing_delay_even_after_later_acks() {
    let harness = Harness::new(routes());
    let mut stream = Stream::open(&link(&harness)).await;
    stream.push(routes()).await;
    deliver(&harness, "github", "s3cret", "a");
    let a = stream.event().await;
    deliver(&harness, "github", "s3cret", "b");
    let b = stream.event().await;
    let start = tokio::time::Instant::now();
    stream.ack(&b, AckOutcome::Applied).await;

    for after in [1, 3, 7] {
        let again = stream.event().await;
        assert_eq!(again.event_id, a.event_id);
        assert_eq!(start.elapsed().as_secs(), after);
    }
    for _ in 0..8 {
        stream.event().await;
    }
    let before = tokio::time::Instant::now();
    stream.event().await;
    assert_eq!(before.elapsed().as_secs(), 300, "capped at five minutes");
}

#[tokio::test(start_paused = true)]
async fn a_second_stream_replaces_the_first_and_gets_the_unacked_events_at_once() {
    let harness = Harness::new(routes());
    deliver(&harness, "github", "s3cret", "a");
    let link = link(&harness);
    let mut old = Stream::open(&link).await;
    old.push(routes()).await;
    old.event().await;

    let mut new = Stream::open(&link).await;
    new.push(routes()).await;

    assert_eq!(new.bodies_within(SOON).await, ["a"]);
    while old.from_receiver.recv().await.is_some() {}
}

#[tokio::test(start_paused = true)]
async fn nothing_is_delivered_before_the_routes_and_removed_routes_lose_their_events() {
    let harness = Harness::new(routes());
    deliver(&harness, "github", "s3cret", "a");
    let mut stream = Stream::open(&link(&harness)).await;
    assert!(stream.bodies_within(SOON).await.is_empty());

    stream.push(vec![raw_route("probe", "X-Token", "t")]).await;

    assert!(stream.bodies_within(SOON).await.is_empty());
    assert!(harness.records().is_empty());
    assert_eq!(harness.rejected("route_removed"), 1.0);
}

#[tokio::test(start_paused = true)]
async fn a_route_removed_while_in_flight_is_not_resent_and_its_late_ack_is_ignored() {
    let harness = Harness::new(routes());
    deliver(&harness, "github", "s3cret", "a");
    let mut stream = Stream::open(&link(&harness)).await;
    stream.push(routes()).await;
    let a = stream.event().await;

    stream.push(Vec::new()).await;
    stream.ack(&a, AckOutcome::Rejected).await;

    assert!(
        stream
            .bodies_within(Duration::from_secs(600))
            .await
            .is_empty()
    );
    assert!(harness.records().is_empty());
    assert_eq!(harness.rejected("route_removed"), 1.0);
    assert_eq!(harness.rejected("control_plane"), 0.0);
}

#[tokio::test(start_paused = true)]
async fn a_status_is_sent_on_connect_and_every_fifteen_seconds() {
    let harness = Harness::new(routes());
    deliver(&harness, "github", "s3cret", "a");
    let mut stream = Stream::open(&link(&harness)).await;
    let start = tokio::time::Instant::now();

    let mut statuses = Vec::new();
    for _ in 0..3 {
        let receiver_message::Message::Status(status) = stream.next().await else {
            panic!("no routes pushed, so only status messages arrive");
        };
        statuses.push((start.elapsed().as_secs(), status));
    }

    let times: Vec<u64> = statuses.iter().map(|(at, _)| *at).collect();
    assert_eq!(times, [0, 15, 30]);
    let status = &statuses[0].1;
    assert_eq!(status.spool_events, 1);
    assert!(status.spool_bytes > 0 && status.oldest_event.is_some());
    assert_eq!((status.dropped_total, status.rejected_total), (0, 0));
    assert_eq!(status.retention_max_age.as_ref().unwrap().seconds, 604_800);
    assert_eq!(status.retention_max_bytes, 1 << 30);
}

#[tokio::test(start_paused = true)]
async fn no_session_task_outlives_its_replacement_or_shutdown() {
    let harness = Harness::new(routes());
    let link = link(&harness);
    // Each session task holds the link; nothing else does.
    let _old = Stream::open(&link).await;
    let _new = Stream::open(&link).await;
    assert_eq!(Arc::strong_count(&link), 2);

    link.end_session().await;

    assert_eq!(Arc::strong_count(&link), 1);
    assert!(!link.connected());
}

#[tokio::test(start_paused = true)]
async fn a_stream_opened_after_shutdown_began_starts_no_session() {
    let harness = Harness::new(routes());
    let link = link(&harness);
    link.refuse_new();

    let _stream = Stream::open(&link).await;

    assert_eq!(Arc::strong_count(&link), 1);
    assert!(!link.connected());
}
