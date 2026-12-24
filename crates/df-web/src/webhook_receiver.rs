//! The settings page "Webhook receiver" (`/webhook-receiver`) and its config bundle
//! (`webhook-receiver` spec). Both exist only with `webhookReceiver` configured and need the
//! role `admin`.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router, middleware};
use df_core::webhooks::{CredentialFormat, SignatureScheme};
use df_db::webhook_receiver_status::{self, ReceiverStatus, StatusReport};
use jiff::{SignedDuration, Timestamp};
use maud::{Markup, html};

use crate::WebState;
use crate::auth::{CurrentUser, require_admin};
use crate::components::{ButtonKind, Icon, action_class, icon};
use crate::layout::{Nav, Shell, layout};
use crate::responses::{internal_error, not_found};

const PATH: &str = "/webhook-receiver";
const BUNDLE_PATH: &str = "/webhook-receiver/bundle";
const CARD: &str = "mb-4 rounded-xl border border-border bg-panel px-6 py-5";
const NOT_CONNECTED_NOTE: &str = "The control plane retries with growing delay. Webhooks keep \
    arriving at the receiver and wait in its spool. The values below are from the receiver's last \
    status.";

/// What the UI knows of the configured receiver.
#[derive(Debug, Clone)]
pub struct ReceiverSettings {
    /// The receiver ID.
    pub id: String,
    /// The gRPC endpoint the control plane dials.
    pub address: url::Url,
    /// The public base URL of the receiver's webhook port.
    pub public_url: Option<url::Url>,
    /// Lifetime of a delivery record.
    pub retention: SignedDuration,
    /// PEM `PUBLIC KEY` of the control plane's signing key.
    pub public_key: String,
    /// The signature scheme of every plugin routed through the receiver.
    pub routes: BTreeMap<String, SignatureScheme>,
}

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route(PATH, get(status_page))
        .route(BUNDLE_PATH, get(download))
        .route_layer(middleware::from_fn(require_admin))
}

async fn status_page(
    State(state): State<WebState>,
    Extension(user): Extension<CurrentUser>,
) -> Response {
    let Some(receiver) = &state.receiver else {
        return not_found("The page");
    };
    let status = match webhook_receiver_status::status(&state.pool).await {
        Ok(status) => status,
        Err(e) => return internal_error(&e),
    };
    let shell = Shell::new(&user, &state).await;
    let body = page(receiver, status.as_ref(), Timestamp::now());
    layout("Webhook receiver", Nav::WebhookReceiver, &shell, body).into_response()
}

/// The receiver's configuration as far as the control plane knows it: no private key, no secret.
pub fn bundle(receiver: &ReceiverSettings) -> String {
    format!(
        "# Webhook receiver configuration. Add dataDir, [webhook] and [grpc].\n\
         [auth]\nid = {id}\npublicKeys = ['''{key}''']\n\n\
         [retention]\nmaxAge = \"{max_age:#}\"\n",
        // A JSON string is a TOML basic string.
        id = serde_json::Value::from(receiver.id.as_str()),
        key = receiver.public_key,
        max_age = receiver.retention,
    )
}

async fn download(State(state): State<WebState>) -> Response {
    let Some(receiver) = &state.receiver else {
        return not_found("The config bundle");
    };
    (
        [
            (CONTENT_TYPE, "application/toml; charset=utf-8"),
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"df-webhook-receiver.toml\"",
            ),
        ],
        bundle(receiver),
    )
        .into_response()
}

fn page(receiver: &ReceiverSettings, status: Option<&ReceiverStatus>, now: Timestamp) -> Markup {
    let host = receiver.address.host_str().unwrap_or_default();
    let endpoint = receiver
        .address
        .port_or_known_default()
        .map_or_else(|| host.to_string(), |port| format!("{host}:{port}"));
    let connected = status.is_some_and(|status| status.connected);
    let warning = status.and_then(|status| retention_warning(&status.report, receiver.retention));
    html! {
        header class="mb-5 flex items-center justify-between gap-4" {
            div {
                h1 class="text-2xl font-semibold" { "Webhook receiver" }
                p class="mt-1 break-words text-sm text-muted" { "Receiver " (receiver.id) " · " (endpoint) }
            }
            div class="hidden md:block" { (download_link("")) }
        }
        @if let Some(warning) = warning {
            div class="mb-4 rounded-lg bg-status-limited-bg px-4 py-3 text-sm text-status-limited-fg" { (warning) }
        }
        (section("connection-heading", "Connection", html! {
            p class="mt-3 flex items-center gap-2 text-sm" {
                span aria-hidden="true" class={"size-2 shrink-0 rounded-full " (if connected { "bg-status-completed-fg" } else { "bg-status-limited-fg" })} {}
                span class="font-semibold" { (if connected { "Connected" } else { "Not connected" }) }
                @if let Some(seen) = status.map(|status| status.last_seen) {
                    span class="text-muted" { "· last seen " (age(now.duration_since(seen))) " ago" }
                }
            }
            @if !connected {
                p class="mt-2 text-sm text-muted" { (NOT_CONNECTED_NOTE) }
            }
        }))
        (section("spool-heading", "Spool", spool(receiver, status, now)))
        (section("routes-heading", "Routes", html! {
            p class="mt-3 text-sm text-muted" {
                "Plugins with webhookReceiver: true. A static credential binds nothing to the payload, so the control plane trusts the receiver's check."
            }
            dl class="mt-2" {
                @for (plugin, scheme) in &receiver.routes {
                    (row(plugin, trust(scheme)))
                }
            }
        }))
        div class="md:hidden" { (download_link(" w-full")) }
    }
}

fn download_link(extra: &str) -> Markup {
    html! {
        a href=(BUNDLE_PATH) download class={(action_class(ButtonKind::Secondary)) (extra)} {
            "Download config bundle"
            span aria-hidden="true" class="[&_svg]:size-3.5" { (icon(Icon::Download)) }
        }
    }
}

fn section(heading_id: &str, title: &str, content: Markup) -> Markup {
    html! {
        section aria-labelledby=(heading_id) class=(CARD) {
            h2 id=(heading_id) class="text-lead font-semibold" { (title) }
            (content)
        }
    }
}

/// Key above the value on a phone, next to it from 768 px.
fn row(key: &str, value: impl maud::Render) -> Markup {
    html! {
        div class="flex flex-col py-1.5 text-sm md:flex-row md:gap-4" {
            dt class="shrink-0 text-meta text-muted md:w-40" { (key) }
            dd class="min-w-0 flex-1 break-words tabular-nums" { (value) }
        }
    }
}

fn spool(receiver: &ReceiverSettings, status: Option<&ReceiverStatus>, now: Timestamp) -> Markup {
    let Some(ReceiverStatus { report, .. }) = status else {
        return html! { p class="mt-3 text-sm text-muted" { "Not reported yet." } };
    };
    let oldest = report
        .oldest_event
        .map_or_else(|| "none".to_string(), |at| age(now.duration_since(at)));
    let size_limit = match report.retention_max_bytes {
        0 => String::new(),
        bytes => format!(" or {}", size(bytes)),
    };
    let retention = format!(
        "{}{size_limit}; delivery records are kept {}",
        period(report.retention_max_age),
        period(receiver.retention)
    );
    let events = format!("{} ({})", report.spool_events, size(report.spool_bytes));
    html! {
        dl class="mt-3" {
            (row("Events in spool", events))
            (row("Oldest event", oldest))
            (row("Dropped", report.dropped_total))
            (row("Rejected", report.rejected_total))
            (row("Retention", retention))
        }
    }
}

fn trust(scheme: &SignatureScheme) -> &'static str {
    match scheme {
        SignatureScheme::HmacSha256 { .. } => {
            "HMAC-SHA256: signature checked again by the control plane"
        }
        SignatureScheme::StaticCredential {
            format: CredentialFormat::Basic,
            ..
        } => "Static credential (Basic): checked by the receiver only",
        SignatureScheme::StaticCredential {
            format: CredentialFormat::Raw,
            ..
        } => "Static credential (Raw): checked by the receiver only",
    }
}

/// The warning when the receiver can resend an event whose delivery record expired.
fn retention_warning(report: &StatusReport, retention: SignedDuration) -> Option<String> {
    let kept = report.retention_max_age;
    report.expires_too_early(retention).then(|| {
        format!(
            "The receiver keeps events for {kept} (retention.maxAge), but delivery records expire \
             after {records} (webhookReceiver.retention). An event the receiver resends later is \
             applied again. Set webhookReceiver.retention to at least {kept}.",
            kept = period(kept),
            records = period(retention),
        )
    })
}

/// A configured period: `7 days`, or `36 h` when it is no whole number of days.
fn period(duration: SignedDuration) -> String {
    let hours = duration.as_hours();
    match (hours % 24, hours / 24) {
        (0, 1) => "1 day".to_string(),
        (0, days) if days > 1 => format!("{days} days"),
        _ => age(duration),
    }
}

/// A rounded-down age in its largest unit: `41 s`, `12 min`, `26 h`, `3 days`.
fn age(duration: SignedDuration) -> String {
    let seconds = duration.as_secs().max(0);
    match seconds {
        ..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..172_800 => format!("{} h", seconds / 3600),
        _ => format!("{} days", seconds / 86_400),
    }
}

/// `512 B`, `18 KiB`, `3 MiB`, rounded down; whole gibibytes as `1 GiB`.
fn size(bytes: i64) -> String {
    const GIB: i64 = 1 << 30;
    match bytes {
        GIB.. if bytes % GIB == 0 => format!("{} GiB", bytes / GIB),
        ..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KiB", bytes / 1024),
        _ => format!("{} MiB", bytes / 1_048_576),
    }
}

#[cfg(test)]
mod tests;
