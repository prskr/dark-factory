//! The webhook port: `POST /webhooks/{plugin}` and nothing else. Every answer has an empty body.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use df_proto::webhook::v1::Header;

use crate::intake::{Intake, Refusal};
use crate::metrics::Reason;
use crate::ratelimit::RateLimiter;

/// Largest accepted body.
const BODY_LIMIT: usize = 1024 * 1024;
/// Time a client has to send the body.
const BODY_TIMEOUT: Duration = Duration::from_secs(30);

/// The peer address of a connection, whatever the listener.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Peer(pub(crate) SocketAddr);

#[derive(Clone)]
struct Port {
    intake: Arc<Intake>,
    limiter: Arc<RateLimiter>,
}

pub(crate) fn router(intake: Arc<Intake>, limiter: RateLimiter) -> Router {
    let port = Port {
        intake,
        limiter: Arc::new(limiter),
    };
    Router::new()
        .route("/webhooks/{plugin}", post(webhook))
        .layer(middleware::from_fn_with_state(port.clone(), rate_limit))
        .with_state(port)
}

async fn rate_limit(
    State(port): State<Port>,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    request: Request,
    next: Next,
) -> Response {
    let forwarded = request
        .headers()
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|value| value.to_str().ok());
    let client = port.limiter.client(peer.ip(), forwarded);
    if !port.limiter.allow(client) {
        port.intake.metrics.refused(Reason::RateLimited);
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    next.run(request).await
}

async fn webhook(
    State(port): State<Port>,
    Path(plugin): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> StatusCode {
    let intake = port.intake;
    let refuse = |reason, status| {
        intake.metrics.refused(reason);
        status
    };
    if !intake.serves(&plugin) {
        return refuse(Reason::UnknownRoute, StatusCode::NOT_FOUND);
    }
    let body = match tokio::time::timeout(BODY_TIMEOUT, to_bytes(body, BODY_LIMIT)).await {
        Ok(Ok(body)) => body,
        Ok(Err(_)) => return refuse(Reason::TooLarge, StatusCode::PAYLOAD_TOO_LARGE),
        Err(_elapsed) => return StatusCode::REQUEST_TIMEOUT,
    };
    let headers = headers
        .iter()
        .map(|(name, value)| Header {
            name: name.as_str().to_owned(),
            value: String::from_utf8_lossy(value.as_bytes()).into_owned(),
        })
        .collect();
    let writer = intake.clone();
    let received =
        tokio::task::spawn_blocking(move || writer.receive(&plugin, headers, body)).await;
    match received {
        Ok(Ok(())) => StatusCode::ACCEPTED,
        Ok(Err(Refusal::UnknownRoute)) => refuse(Reason::UnknownRoute, StatusCode::NOT_FOUND),
        Ok(Err(Refusal::Unauthorized)) => refuse(Reason::Unauthorized, StatusCode::UNAUTHORIZED),
        Ok(Err(Refusal::SpoolFailed)) => {
            refuse(Reason::SpoolFailed, StatusCode::SERVICE_UNAVAILABLE)
        }
        Ok(Err(Refusal::DroppedBySize)) => StatusCode::SERVICE_UNAVAILABLE,
        Err(error) => {
            tracing::warn!(%error, "spool write task failed");
            refuse(Reason::SpoolFailed, StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

#[cfg(test)]
mod tests;
