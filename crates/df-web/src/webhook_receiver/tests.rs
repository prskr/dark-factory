//! The "Webhook receiver" status page and the config bundle (`webhook-receiver` spec).

use axum::http::StatusCode;
use df_core::webhooks::{CredentialFormat, SignatureScheme};
use df_db::webhook_receiver_status::{self, StatusReport};
use jiff::{SignedDuration, Timestamp};

use super::*;
use crate::testkit::{TestApp, header_str, receiver_settings, text};

const PAGE: &str = "/webhook-receiver";
const BUNDLE: &str = "/webhook-receiver/bundle";

fn settings() -> ReceiverSettings {
    let mut settings = receiver_settings();
    settings.routes.insert(
        "azure-devops".into(),
        SignatureScheme::StaticCredential {
            header: "Authorization".into(),
            format: CredentialFormat::Basic,
        },
    );
    settings
}

async fn report(app: &TestApp, kept_days: i64) {
    let report = StatusReport {
        spool_events: 3,
        spool_bytes: 18 * 1024,
        oldest_event: Some(Timestamp::now() - SignedDuration::from_secs(41)),
        dropped_total: 5,
        rejected_total: 7,
        retention_max_age: SignedDuration::from_hours(24 * kept_days),
        retention_max_bytes: 1 << 30,
    };
    webhook_receiver_status::store_status(&app.pool, &report)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_receiver_that_reports_no_size_limit_shows_the_age_limit_only() {
    let app = TestApp::with_receiver(settings()).await;
    let report = StatusReport {
        retention_max_age: SignedDuration::from_hours(168),
        ..StatusReport::default()
    };
    webhook_receiver_status::store_status(&app.pool, &report)
        .await
        .unwrap();

    let html = page(&app).await;

    assert!(
        html.contains("7 days; delivery records are kept 7 days"),
        "{html}"
    );
}

/// The page's text as an admin sees it.
async fn page(app: &TestApp) -> String {
    let response = app.get(PAGE, &app.login_admin().await).await;
    assert_eq!(response.status(), StatusCode::OK);
    text(response).await
}

#[tokio::test]
async fn a_connected_receiver_shows_its_state_spool_and_routes() {
    let app = TestApp::with_receiver(settings()).await;
    report(&app, 7).await;

    let html = page(&app).await;

    for part in [
        "Receiver df-edge-1 · hooks.internal:8443",
        "Download config bundle",
        "Connection",
        "Connected",
        "last seen",
        "Events in spool",
        "3 (18 KiB)",
        "Oldest event",
        "Dropped",
        "Rejected",
        "7 days or 1 GiB; delivery records are kept 7 days",
        "Routes",
        "A static credential binds nothing to the payload",
        "HMAC-SHA256: signature checked again by the control plane",
        "Static credential (Basic): checked by the receiver only",
    ] {
        assert!(html.contains(part), "{part}: {html}");
    }
    assert!(html.contains("41 s") || html.contains("42 s"), "{html}");
    assert!(!html.contains("Not connected"), "{html}");
    assert!(!html.contains("is applied again"), "{html}");
}

#[tokio::test]
async fn without_a_stream_the_page_shows_not_connected_with_the_last_values() {
    let app = TestApp::with_receiver(settings()).await;
    report(&app, 7).await;
    webhook_receiver_status::set_disconnected(&app.pool)
        .await
        .unwrap();

    let html = page(&app).await;

    for part in [
        "Not connected",
        "last seen",
        "The control plane retries with growing delay. Webhooks keep arriving at the receiver \
         and wait in its spool. The values below are from the receiver",
        "3 (18 KiB)",
    ] {
        assert!(html.contains(part), "{part}: {html}");
    }
}

#[tokio::test]
async fn before_the_first_status_the_page_shows_not_connected_and_no_values() {
    let app = TestApp::with_receiver(settings()).await;

    let html = page(&app).await;

    assert!(html.contains("Not connected"), "{html}");
    assert!(html.contains("Not reported yet"), "{html}");
    assert!(!html.contains("last seen"), "{html}");
}

#[tokio::test]
async fn a_receiver_that_keeps_events_longer_than_the_records_is_warned_about() {
    let app = TestApp::with_receiver(settings()).await;
    report(&app, 14).await;

    let html = page(&app).await;

    let warning = "The receiver keeps events for 14 days (retention.maxAge), but delivery records \
                   expire after 7 days (webhookReceiver.retention). An event the receiver resends \
                   later is applied again. Set webhookReceiver.retention to at least 14 days.";
    assert!(html.contains(warning), "{html}");
}

#[tokio::test]
async fn the_sidebar_marks_the_page_and_only_a_configured_instance_has_it() {
    let app = TestApp::with_receiver(settings()).await;
    let html = page(&app).await;
    let link = crate::testkit::tag_around(&html, "href=\"/webhook-receiver\"");
    assert!(link.contains("aria-current=\"page\""), "{link}");

    let plain = TestApp::new().await;
    let cookie = plain.login_admin().await;
    for path in [PAGE, BUNDLE] {
        let response = plain.get(path, &cookie).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let skills = text(plain.get("/skills", &cookie).await).await;
    assert!(!skills.contains("/webhook-receiver"), "{skills}");
}

#[tokio::test]
async fn the_page_and_the_bundle_need_the_role_admin() {
    let app = TestApp::with_receiver(settings()).await;
    let cookie = app.login().await;

    for path in [PAGE, BUNDLE] {
        let response = app.get(path, &cookie).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn the_bundle_holds_the_public_key_the_id_and_the_retention_and_no_secret() {
    let app = TestApp::with_receiver(settings()).await;

    let response = app.get(BUNDLE, &app.login_admin().await).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        header_str(&response, "content-disposition"),
        "attachment; filename=\"df-webhook-receiver.toml\""
    );
    let bundle = text(response).await;
    for part in [
        "[auth]\nid = \"df-edge-1\"",
        "publicKeys = ['''-----BEGIN PUBLIC KEY-----",
        "[retention]\nmaxAge = \"168h\"",
    ] {
        assert!(bundle.contains(part), "{part}: {bundle}");
    }
    assert!(!bundle.contains("PRIVATE KEY"), "{bundle}");
    assert!(!bundle.contains(crate::testkit::WEBHOOK_SECRET), "{bundle}");
}
