//! Tests of the webhook route: status codes, empty bodies and the request counter.

use std::sync::Mutex;

use axum::body::Body;
use axum::http::Request;
use df_telemetry::testing::Probe;
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

use super::*;

/// Plugin, headers and body of a delivery the receiver got.
type Received = (String, Vec<(String, String)>, Vec<u8>);

/// Loads `forgejo` with an endpoint and `github` without one; answers every delivery with
/// `result`.
struct FakeIngest {
    result: fn() -> Outcome,
    received: Mutex<Vec<Received>>,
}

#[async_trait]
impl WebhookIngest for FakeIngest {
    fn is_loaded(&self, plugin: &str) -> bool {
        matches!(plugin, "forgejo" | "github")
    }

    /// `github` is loaded but has no endpoint: no resolved secret.
    fn setup(&self, plugin: &str) -> WebhookSetup {
        match plugin {
            "forgejo" => WebhookSetup::Ready,
            "github" => WebhookSetup::NoSecret,
            _ => WebhookSetup::NotLoaded,
        }
    }

    fn secret(&self, _plugin: &str) -> Option<SecretString> {
        None
    }

    async fn ingest(
        &self,
        plugin: &str,
        headers: &[(String, String)],
        body: &[u8],
        _origin: &Origin,
    ) -> Outcome {
        self.received
            .lock()
            .unwrap()
            .push((plugin.to_string(), headers.to_vec(), body.to_vec()));
        (self.result)()
    }
}

struct Harness {
    receiver: Arc<FakeIngest>,
    webhooks: Webhooks,
    probe: Probe,
    router: Router,
}

fn harness(result: fn() -> Outcome) -> Harness {
    let receiver = Arc::new(FakeIngest {
        result,
        received: Mutex::default(),
    });
    let probe = Probe::new();
    let webhooks = Webhooks::new(receiver.clone(), &probe.meter());
    let router = routes(webhooks.clone());
    Harness {
        receiver,
        webhooks,
        probe,
        router,
    }
}

fn applied() -> Outcome {
    Outcome::Applied
}

fn delivery(plugin: &str, body: impl Into<Body>) -> Request<Body> {
    Request::post(format!("/webhooks/{plugin}"))
        .header("x-forgejo-signature", "abc")
        .body(body.into())
        .unwrap()
}

impl Harness {
    /// Status and body of `request`.
    async fn send(&self, request: Request<Body>) -> (StatusCode, Bytes) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        (
            status,
            response.into_body().collect().await.unwrap().to_bytes(),
        )
    }

    fn requests(&self, plugin: &str, outcome: &str) -> f64 {
        self.probe.total(
            "df.webhook.requests",
            &[("plugin", plugin), ("outcome", outcome)],
        )
    }
}

#[tokio::test]
async fn webhook_delivery_is_accepted_with_an_empty_body_and_counted() {
    let h = harness(applied);

    let (status, body) = h.send(delivery("forgejo", "{}")).await;

    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(body.is_empty());
    assert_eq!(h.requests("forgejo", "accepted"), 1.0);
    let received = h.receiver.received.lock().unwrap();
    let (plugin, headers, body) = &received[0];
    assert_eq!(plugin, "forgejo");
    assert!(headers.contains(&("x-forgejo-signature".into(), "abc".into())));
    assert_eq!(body, b"{}");
}

#[tokio::test]
async fn webhook_for_a_plugin_without_endpoint_is_not_found_before_its_size() {
    let h = harness(applied);

    let (status, body) = h
        .send(delivery("gitlab", vec![b'x'; MAX_BODY_BYTES + 1]))
        .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.is_empty());
    assert_eq!(h.requests("unknown", "not_found"), 1.0);
    assert!(
        h.probe
            .values("df.webhook.requests", "plugin")
            .contains("unknown")
    );
    assert!(
        !h.probe
            .values("df.webhook.requests", "plugin")
            .contains("gitlab")
    );
    assert!(h.receiver.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn webhook_for_a_loaded_plugin_without_endpoint_is_counted_under_its_name() {
    let h = harness(applied);

    let (status, _) = h.send(delivery("github", "{}")).await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(h.requests("github", "not_found"), 1.0);
    assert!(h.receiver.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn webhook_body_over_one_mib_is_too_large() {
    let h = harness(applied);

    let (status, body) = h
        .send(delivery("forgejo", vec![b'x'; MAX_BODY_BYTES + 1]))
        .await;

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(body.is_empty());
    assert_eq!(h.requests("forgejo", "too_large"), 1.0);
    assert!(h.receiver.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn webhook_body_of_exactly_one_mib_is_passed_on() {
    let h = harness(applied);

    let (status, _) = h
        .send(delivery("forgejo", vec![b'x'; MAX_BODY_BYTES]))
        .await;

    assert_eq!(status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn webhook_rejections_map_to_their_status_and_outcome() {
    type Case = (fn() -> Outcome, StatusCode, &'static str);
    let cases: [Case; 4] = [
        (
            || Outcome::Rejected(WebhookRejection::Unauthorized),
            StatusCode::UNAUTHORIZED,
            "unauthorized",
        ),
        (
            || Outcome::Rejected(WebhookRejection::Invalid),
            StatusCode::BAD_REQUEST,
            "invalid",
        ),
        (
            || {
                Outcome::Transient(IngestError::Plugin(IntegrationError::Internal(
                    "trap".into(),
                )))
            },
            StatusCode::INTERNAL_SERVER_ERROR,
            "error",
        ),
        (
            || Outcome::Rejected(WebhookRejection::NotFound),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
    ];
    for (result, expected, outcome) in cases {
        let h = harness(result);

        let (status, body) = h.send(delivery("forgejo", "{}")).await;

        assert_eq!(status, expected, "{outcome}");
        assert!(body.is_empty(), "{outcome}");
        assert_eq!(h.requests("forgejo", outcome), 1.0, "{outcome}");
    }
}

#[tokio::test]
async fn webhook_requests_are_counted_by_origin() {
    let h = harness(|| Outcome::Duplicate { applied: true });
    let origin = Origin::Receiver {
        receiver_id: "df-edge".into(),
        delivery: "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap(),
        verified_by_receiver: false,
    };

    h.webhooks.ingest("forgejo", &[], b"{}", &origin).await;
    h.webhooks.ingest("gitlab", &[], b"{}", &origin).await;
    h.send(delivery("github", "{}")).await;

    let count = |plugin: &str, outcome: &str, origin: &str| {
        h.probe.total(
            "df.webhook.requests",
            &[("plugin", plugin), ("outcome", outcome), ("origin", origin)],
        )
    };
    assert_eq!(count("forgejo", "duplicate", "receiver"), 1.0);
    assert_eq!(count("unknown", "duplicate", "receiver"), 1.0);
    assert_eq!(count("github", "not_found", "direct"), 1.0);
}

#[tokio::test]
async fn an_applied_receiver_event_is_counted_as_accepted() {
    let h = harness(applied);
    let origin = Origin::Receiver {
        receiver_id: "df-edge".into(),
        delivery: "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap(),
        verified_by_receiver: false,
    };

    h.webhooks.ingest("forgejo", &[], b"{}", &origin).await;

    let labels = [
        ("plugin", "forgejo"),
        ("outcome", "accepted"),
        ("origin", "receiver"),
    ];
    assert_eq!(h.probe.total("df.webhook.requests", &labels), 1.0);
}

#[tokio::test]
async fn webhook_route_accepts_only_post() {
    let h = harness(applied);

    let (status, _) = h
        .send(
            Request::get("/webhooks/forgejo")
                .body(Body::empty())
                .unwrap(),
        )
        .await;

    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}
