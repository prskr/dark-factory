//! `POST /webhooks/{plugin}`: forge webhook deliveries (`iter3-webhooks` design D1), and the
//! ingest both this route and the webhook receiver link call (`webhook-receiver` design D1). No
//! login, session or CSRF token: the delivery's signature is verified. Every response body is
//! empty.

use std::sync::Arc;

use async_trait::async_trait;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use df_core::IntegrationError;
use df_core::webhooks::{DeliveryId, SignatureScheme};
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};
use secrecy::SecretString;

/// Largest accepted body (spec "Webhook endpoint").
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// `plugin` label of requests for a plugin that is not loaded; keeps the label set bounded.
const UNKNOWN_PLUGIN: &str = "unknown";

/// Verifies, parses and applies webhook deliveries; implemented over the forge plugins.
#[async_trait]
pub trait WebhookIngest: Send + Sync {
    /// Whether `plugin` (the name under `plugins`) loaded.
    fn is_loaded(&self, plugin: &str) -> bool;

    /// How far the incoming webhook of `plugin` is set up.
    fn setup(&self, plugin: &str) -> WebhookSetup;

    /// The webhook secret of `plugin` (`Some` only when [`Self::setup`] is
    /// [`WebhookSetup::Ready`]), for an admin who reads it on the settings page.
    fn secret(&self, plugin: &str) -> Option<SecretString>;

    /// Whether `plugin` loaded, exports `webhooks` and has a webhook secret.
    fn has_endpoint(&self, plugin: &str) -> bool {
        self.setup(plugin) == WebhookSetup::Ready
    }

    /// How the deliveries of `plugin` are authenticated; `None` without `webhooks`.
    fn signature_scheme(&self, _plugin: &str) -> Option<SignatureScheme> {
        None
    }

    /// Handles one delivery to `plugin`.
    async fn ingest(
        &self,
        plugin: &str,
        headers: &[(String, String)],
        body: &[u8],
        origin: &Origin,
    ) -> Outcome;
}

/// Where a delivery came from.
#[derive(Debug, Clone)]
pub enum Origin {
    /// `POST /webhooks/{plugin}` of the control plane.
    Direct,
    /// The webhook receiver's stream.
    Receiver {
        receiver_id: String,
        delivery: DeliveryId,
        /// The receiver checked a static credential and removed its header.
        verified_by_receiver: bool,
    },
}

impl Origin {
    fn label(&self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Receiver { .. } => "receiver",
        }
    }
}

/// What became of a delivery.
#[derive(Debug)]
pub enum Outcome {
    /// Applied, ignored or matching no task.
    Applied,
    /// A receiver delivery that was recorded before; `applied` or else rejected.
    Duplicate { applied: bool },
    /// It will never be accepted.
    Rejected(WebhookRejection),
    /// It may succeed later.
    Transient(IngestError),
}

/// Why a delivery failed for now.
#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("applying webhook events failed: {0}")]
    Apply(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("webhook handling failed: {0}")]
    Plugin(#[source] IntegrationError),
    #[error("reading or recording the delivery failed: {0}")]
    Database(#[from] df_db::DbError),
}

/// How far the incoming webhook of a plugin is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookSetup {
    /// The plugin did not load (or does not exist).
    NotLoaded,
    /// The plugin exports no `webhooks`.
    Unsupported,
    /// The plugin exports `webhooks` and has no secret configured.
    NoSecret,
    /// Deliveries are accepted.
    Ready,
}

/// Why a delivery is not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookRejection {
    /// The plugin has no webhook endpoint.
    NotFound,
    /// The signature check failed.
    Unauthorized,
    /// The plugin rejected the payload.
    Invalid,
}

/// The ingest and the request counter of the webhooks.
#[derive(Clone)]
pub struct Webhooks {
    ingest: Arc<dyn WebhookIngest>,
    requests: Counter<u64>,
}

impl Webhooks {
    /// The ingest, for what the UI shows of the endpoints.
    pub fn endpoints(&self) -> Arc<dyn WebhookIngest> {
        self.ingest.clone()
    }

    /// Counts requests as `df.webhook.requests` on `meter`.
    pub fn new(ingest: Arc<dyn WebhookIngest>, meter: &Meter) -> Self {
        let requests = meter
            .u64_counter("df.webhook.requests")
            .with_description("Webhook requests by plugin, outcome and origin.")
            .build();
        Self { ingest, requests }
    }

    /// [`WebhookIngest::ingest`], counted.
    pub async fn ingest(
        &self,
        plugin: &str,
        headers: &[(String, String)],
        body: &[u8],
        origin: &Origin,
    ) -> Outcome {
        let outcome = self.ingest.ingest(plugin, headers, body, origin).await;
        self.count(plugin, Counted::from(&outcome), origin);
        outcome
    }

    fn count(&self, plugin: &str, counted: Counted, origin: &Origin) -> StatusCode {
        let plugin = if self.ingest.is_loaded(plugin) {
            plugin
        } else {
            UNKNOWN_PLUGIN
        };
        self.requests.add(
            1,
            &[
                KeyValue::new("plugin", plugin.to_string()),
                KeyValue::new("outcome", counted.label()),
                KeyValue::new("origin", origin.label()),
            ],
        );
        counted.status()
    }
}

/// The webhook route; mounted next to the health checks, outside login.
pub fn routes(webhooks: Webhooks) -> Router {
    Router::new()
        .route("/webhooks/{plugin}", post(receive))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(webhooks)
}

/// The `outcome` label of the counter, and the status of the direct endpoint.
#[derive(Debug, Clone, Copy)]
enum Counted {
    Accepted,
    Duplicate,
    Unauthorized,
    NotFound,
    TooLarge,
    Invalid,
    Error,
}

impl Counted {
    fn label(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Duplicate => "duplicate",
            Self::Unauthorized => "unauthorized",
            Self::NotFound => "not_found",
            Self::TooLarge => "too_large",
            Self::Invalid => "invalid",
            Self::Error => "error",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::Accepted | Self::Duplicate => StatusCode::ACCEPTED,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Invalid => StatusCode::BAD_REQUEST,
            Self::Error => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl From<&Outcome> for Counted {
    fn from(outcome: &Outcome) -> Self {
        match outcome {
            Outcome::Applied => Self::Accepted,
            Outcome::Duplicate { .. } => Self::Duplicate,
            Outcome::Rejected(WebhookRejection::NotFound) => Self::NotFound,
            Outcome::Rejected(WebhookRejection::Unauthorized) => Self::Unauthorized,
            Outcome::Rejected(WebhookRejection::Invalid) => Self::Invalid,
            Outcome::Transient(_) => Self::Error,
        }
    }
}

/// An unknown plugin is answered before the body size, so a probe learns nothing else.
async fn receive(
    State(webhooks): State<Webhooks>,
    Path(plugin): Path<String>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> StatusCode {
    let count = |counted| webhooks.count(&plugin, counted, &Origin::Direct);
    if !webhooks.ingest.has_endpoint(&plugin) {
        return count(Counted::NotFound);
    }
    let body = match body {
        Ok(body) => body,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return count(Counted::TooLarge);
        }
        Err(_unreadable) => return count(Counted::Invalid),
    };
    // Signature headers are ASCII; a header that is not is no part of the check.
    let headers: Vec<(String, String)> = headers
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
        .collect();
    let outcome = webhooks
        .ingest(&plugin, &headers, &body, &Origin::Direct)
        .await;
    Counted::from(&outcome).status()
}

#[cfg(test)]
mod tests;
