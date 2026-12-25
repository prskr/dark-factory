use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use df_telemetry::testing::capture;
use tower::ServiceExt as _;

use super::*;
use crate::testing::{Harness, basic_route, hex_signature, hmac_route, raw_route, signed_headers};

const PEER: &str = "192.0.2.1:4000";

fn app(harness: &Harness, per_minute: u32, trusted: &[&str]) -> Router {
    let trusted = trusted.iter().map(|net| net.parse().unwrap()).collect();
    router(
        harness.intake.clone(),
        RateLimiter::new(per_minute, trusted),
    )
}

fn request(
    peer: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Request<Body> {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = request.body(Body::from(body.to_vec())).unwrap();
    let peer: SocketAddr = peer.parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(Peer(peer)));
    request
}

/// Posts to `/webhooks/{plugin}`; every answer has an empty body.
async fn post(app: &Router, plugin: &str, headers: &[(&str, &str)], body: &[u8]) -> StatusCode {
    let path = format!("/webhooks/{plugin}");
    send(app, request(PEER, "POST", &path, headers, body)).await
}

async fn send(app: &Router, request: Request<Body>) -> StatusCode {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert!(body.is_empty(), "{status}: {body:?}");
    status
}

fn signature(secret: &str, body: &[u8]) -> String {
    format!("sha256={}", hex_signature(secret, body))
}

#[tokio::test]
async fn a_correctly_signed_delivery_is_accepted_and_spooled() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 600, &[]);

    let signature = signature("s3cret", b"{}");
    let status = post(
        &app,
        "github",
        &[("X-Hub-Signature-256", &signature)],
        b"{}",
    )
    .await;

    assert_eq!(status, StatusCode::ACCEPTED);
    let [record] = &harness.records()[..] else {
        panic!("one spool file");
    };
    let event = record.event.clone().unwrap();
    assert_eq!(
        (event.plugin.as_str(), &event.body[..]),
        ("github", &b"{}"[..])
    );
    assert!(!record.unverified && !event.verified_by_receiver);
    assert_eq!(harness.accepted(), 1.0);
}

#[tokio::test]
async fn the_header_is_matched_without_case_and_trimmed() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 600, &[]);

    let signature = format!("{} ", signature("s3cret", b"{}"));
    let status = post(
        &app,
        "github",
        &[("x-hub-signature-256", &signature)],
        b"{}",
    )
    .await;

    assert_eq!(status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn unknown_plugins_and_other_paths_are_not_served() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 600, &[]);

    assert_eq!(
        post(&app, "forgejo", &[], b"{}").await,
        StatusCode::NOT_FOUND
    );
    let other = |method, path| send(&app, request(PEER, method, path, &[], b""));
    assert_eq!(other("GET", "/").await, StatusCode::NOT_FOUND);
    assert_eq!(other("POST", "/webhooks").await, StatusCode::NOT_FOUND);
    assert_eq!(
        other("GET", "/webhooks/github").await,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert!(harness.records().is_empty());
}

#[tokio::test]
async fn a_body_over_one_mebibyte_is_refused() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 600, &[]);
    let body = vec![b'a'; 2 * 1024 * 1024];

    let signature = signature("s3cret", &body);
    let status = post(
        &app,
        "github",
        &[("X-Hub-Signature-256", &signature)],
        &body,
    )
    .await;

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(harness.records().is_empty());
}

#[tokio::test]
async fn a_failed_signature_check_is_unauthorized_and_not_spooled() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 600, &[]);
    let good = hex_signature("s3cret", b"{}");
    let cases: [(&str, Vec<(&str, String)>); 5] = [
        (
            "wrong secret",
            vec![("X-Hub-Signature-256", signature("other", b"{}"))],
        ),
        ("missing header", vec![]),
        (
            "wrong prefix",
            vec![("X-Hub-Signature-256", format!("sha1={good}"))],
        ),
        ("no prefix", vec![("X-Hub-Signature-256", good.clone())]),
        (
            "undeclared header",
            vec![("X-Hub-Signature", format!("sha256={good}"))],
        ),
    ];

    for (case, headers) in cases {
        let headers: Vec<(&str, &str)> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let status = post(&app, "github", &headers, b"{}").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{case}");
    }
    assert!(harness.records().is_empty());
}

#[tokio::test]
async fn a_failed_spool_write_answers_service_unavailable() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 600, &[]);
    harness.intake.spool().fail_writes();

    let headers = signed_headers("s3cret", b"{}");
    let status = post(&app, "github", &[("X-Hub-Signature-256", &headers)], b"{}").await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(harness.records().is_empty());
}

#[tokio::test]
async fn an_event_the_size_limit_drops_at_once_is_unavailable_and_counted_once() {
    let harness = Harness::with_limits(vec![hmac_route("github", "s3cret")], 1);
    let app = app(&harness, 600, &[]);

    let headers = signed_headers("s3cret", b"{}");
    let status = post(&app, "github", &[("X-Hub-Signature-256", &headers)], b"{}").await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(harness.records().is_empty());
    assert_eq!(
        harness
            .probe
            .total(crate::metrics::DROPPED, &[("limit", "maxBytes")]),
        1.0
    );
    assert_eq!(harness.rejected("spool_failed"), 0.0);
}

#[tokio::test(start_paused = true)]
async fn one_address_over_the_rate_limit_waits_while_others_are_served() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 2, &[]);
    let from = |peer| send(&app, request(peer, "POST", "/webhooks/github", &[], b""));

    assert_eq!(from(PEER).await, StatusCode::UNAUTHORIZED);
    assert_eq!(from(PEER).await, StatusCode::UNAUTHORIZED);
    assert_eq!(from(PEER).await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(from("192.0.2.2:4000").await, StatusCode::UNAUTHORIZED);
    tokio::time::advance(Duration::from_secs(60)).await;
    assert_eq!(from(PEER).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test(start_paused = true)]
async fn forwarded_for_counts_only_from_a_trusted_proxy() {
    let harness = Harness::new(vec![hmac_route("github", "s3cret")]);
    let app = app(&harness, 1, &["10.0.0.0/8"]);
    let from = |peer, client| {
        let headers = [("X-Forwarded-For", client)];
        send(
            &app,
            request(peer, "POST", "/webhooks/github", &headers, b""),
        )
    };

    // An untrusted peer cannot spread its requests over invented addresses.
    assert_eq!(from(PEER, "203.0.113.7").await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        from(PEER, "203.0.113.8").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // The proxy's clients count one by one, by the address it appended itself.
    let proxy = "10.1.2.3:5000";
    assert_eq!(from(proxy, "203.0.113.7").await, StatusCode::UNAUTHORIZED);
    assert_eq!(from(proxy, "203.0.113.8").await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        from(proxy, "198.51.100.1, 203.0.113.8").await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn a_raw_token_is_checked_and_stripped_before_the_event_is_spooled() {
    let harness = Harness::new(vec![raw_route("probe", "X-Gitlab-Token", "t0ken-value")]);
    let app = app(&harness, 600, &[]);

    let status = post(&app, "probe", &[("X-Gitlab-Token", "t0ken-value")], b"{}").await;

    assert_eq!(status, StatusCode::ACCEPTED);
    let [record] = &harness.records()[..] else {
        panic!("one spool file");
    };
    let event = record.event.clone().unwrap();
    assert!(event.verified_by_receiver && !record.unverified);
    assert!(event.headers.iter().all(|h| h.name != "x-gitlab-token"));
    assert!(!harness.data_contains("t0ken-value"));
}

#[tokio::test]
async fn a_wrong_basic_password_is_unauthorized() {
    let harness = Harness::new(vec![basic_route("probe", "df:pa55word")]);
    let app = app(&harness, 600, &[]);

    let wrong = format!("Basic {}", STANDARD.encode("df:other"));
    let status = post(&app, "probe", &[("Authorization", &wrong)], b"{}").await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(harness.records().is_empty());
}

#[tokio::test]
async fn after_a_restart_known_routes_spool_unverified_and_no_secret_is_on_disk_or_in_the_log() {
    let (log, _guard) = capture("trace");
    let routes = vec![
        hmac_route("github", "hmac-s3cret-value"),
        basic_route("probe", "df:basic-s3cret-value"),
    ];
    let harness = Harness::new(routes).restart();
    let app = app(&harness, 600, &[]);

    let basic = format!("basic {}", STANDARD.encode("df:basic-s3cret-value"));
    let status = post(&app, "probe", &[("Authorization", &basic)], b"{}").await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let signature = signature("hmac-s3cret-value", b"{}");
    let status = post(
        &app,
        "github",
        &[("X-Hub-Signature-256", &signature)],
        b"{}",
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let records = harness.records();
    let [basic_record, hmac_record] = &records[..] else {
        panic!("two spool files");
    };
    assert!(basic_record.unverified && hmac_record.unverified);
    let digest = ring::digest::digest(&ring::digest::SHA256, b"df:basic-s3cret-value");
    assert_eq!(basic_record.credential_digest, digest.as_ref());
    let headers = basic_record.event.clone().unwrap().headers;
    assert!(
        headers.iter().all(|h| h.name != "authorization"),
        "{headers:?}"
    );
    for secret in [
        "hmac-s3cret-value",
        "basic-s3cret-value",
        &STANDARD.encode("df:basic-s3cret-value"),
    ] {
        assert!(!harness.data_contains(secret), "{secret} on disk");
        assert!(!log.text().contains(secret), "{secret} logged");
    }
}
