//! The stream the leader holds to the webhook receiver: routes and acks out, events and status in
//! (`webhook-receiver` design D2, D10).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use df_core::config::WebhookReceiverConfig;
use df_db::PgPool;
use df_db::webhook_deliveries;
use df_db::webhook_receiver_status::{self, StatusReport};
use df_proto::webhook::v1::webhook_receiver_client::WebhookReceiverClient;
use df_proto::webhook::v1::{
    Ack, AckOutcome, ControlMessage, Event, Route, Routes, Status, control_message,
    receiver_message,
};
use df_web::webhooks::{Origin, Outcome, Webhooks};
use jiff::{SignedDuration, Timestamp};
use ring::rand::SystemRandom;
use ring::signature::EcdsaKeyPair;
use secrecy::SecretString;
use tokio::sync::{mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};

use super::key_pair;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(20);
const FIRST_DELAY: Duration = Duration::from_secs(1);
const MAX_DELAY: Duration = Duration::from_secs(60);
const EXPIRY_INTERVAL: Duration = Duration::from_secs(3600);
/// Lifetime of the token of one connection, in seconds.
const TOKEN_LIFETIME: i64 = 300;
/// Acks and events waiting; the receiver's window keeps both far below this.
const BUFFER: usize = 64;

/// What the leader needs to hold the stream.
pub(crate) struct Link {
    address: String,
    /// The receiver ID, the token's audience.
    id: String,
    /// The instance name, the token's issuer.
    issuer: String,
    key: EcdsaKeyPair,
    tls_ca: Option<PathBuf>,
    retention: SignedDuration,
    routes: Vec<Route>,
    webhooks: Webhooks,
    pool: PgPool,
}

impl Link {
    pub(crate) fn new(
        config: &WebhookReceiverConfig,
        issuer: &str,
        key: &SecretString,
        routes: Vec<Route>,
        webhooks: Webhooks,
        pool: PgPool,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            address: config.address.to_string(),
            id: config.id.clone(),
            issuer: issuer.to_string(),
            key: key_pair(key)?,
            tls_ca: config.tls_ca().map(PathBuf::from),
            retention: config.retention,
            routes,
            webhooks,
            pool,
        })
    }

    /// Holds the stream while this replica leads, until `stop`.
    pub(crate) async fn run(self, is_leader: watch::Receiver<bool>, stop: watch::Receiver<bool>) {
        crate::until_stopped(stop, self.while_leader(is_leader)).await;
    }

    async fn while_leader(&self, mut is_leader: watch::Receiver<bool>) {
        loop {
            if is_leader.wait_for(|leader| *leader).await.is_err() {
                return;
            }
            tokio::select! {
                // Also ends the leadership when the election itself ended.
                _ = is_leader.wait_for(|leader| !leader) => {}
                () = self.connect_forever() => {}
                () = self.expire_forever() => {}
            }
            self.disconnected().await;
        }
    }

    async fn connect_forever(&self) {
        let mut delay = FIRST_DELAY;
        loop {
            match self.session(&mut delay).await {
                Ok(()) => tracing::warn!("the webhook receiver closed the stream"),
                Err(error) => {
                    tracing::warn!(error = %format!("{error:#}"), "no stream to the webhook receiver");
                }
            }
            self.disconnected().await;
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(MAX_DELAY);
        }
    }

    async fn disconnected(&self) {
        if let Err(error) = webhook_receiver_status::set_disconnected(&self.pool).await {
            tracing::warn!(error = %error, "storing the receiver status failed");
        }
    }

    async fn expire_forever(&self) {
        let mut due = tokio::time::interval(EXPIRY_INTERVAL);
        loop {
            due.tick().await;
            let before = Timestamp::now() - self.retention;
            if let Err(error) = webhook_deliveries::delete_before(&self.pool, before).await {
                tracing::warn!(error = %error, "deleting old delivery records failed");
            }
        }
    }

    async fn channel(&self) -> anyhow::Result<Channel> {
        let tls = match &self.tls_ca {
            Some(path) => {
                let pem = tokio::fs::read(path).await.with_context(|| {
                    format!("reading `webhookReceiver.tls.ca` `{}`", path.display())
                })?;
                ClientTlsConfig::new().ca_certificate(Certificate::from_pem(pem))
            }
            None => ClientTlsConfig::new().with_native_roots(),
        };
        Endpoint::from_shared(self.address.clone())?
            .connect_timeout(CONNECT_TIMEOUT)
            .http2_keep_alive_interval(KEEPALIVE_INTERVAL)
            .keep_alive_timeout(KEEPALIVE_TIMEOUT)
            .keep_alive_while_idle(true)
            .tls_config(tls)?
            .connect()
            .await
            .context("connecting")
    }

    /// The `authorization` metadata of one connection: an ES384 JWT.
    fn bearer(&self) -> anyhow::Result<String> {
        let now = Timestamp::now().as_second();
        let claims = serde_json::json!({
            "iss": self.issuer,
            "aud": self.id,
            "iat": now,
            "exp": now + TOKEN_LIFETIME,
        });
        let input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"ES384","typ":"JWT"}"#),
            URL_SAFE_NO_PAD.encode(claims.to_string()),
        );
        let signature = self
            .key
            .sign(&SystemRandom::new(), input.as_bytes())
            .map_err(|_unspecified| anyhow::anyhow!("cannot sign the token"))?;
        Ok(format!(
            "Bearer {input}.{}",
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }

    /// One stream, until it ends. A status resets `delay`.
    async fn session(&self, delay: &mut Duration) -> anyhow::Result<()> {
        let mut client = WebhookReceiverClient::new(self.channel().await?);
        let (outbound, messages) = mpsc::channel(BUFFER);
        let routes = Routes {
            routes: self.routes.clone(),
        };
        send(&outbound, control_message::Message::Routes(routes)).await?;
        let mut request = tonic::Request::new(ReceiverStream::new(messages));
        request
            .metadata_mut()
            .insert("authorization", self.bearer()?.parse()?);
        let mut inbound = client.connect(request).await?.into_inner();

        let (events, queued) = mpsc::channel(BUFFER);
        let receive = async {
            let mut warned = false;
            while let Some(message) = inbound.message().await? {
                match message.message {
                    Some(receiver_message::Message::Status(status)) => {
                        *delay = FIRST_DELAY;
                        self.store(&status, &mut warned).await;
                    }
                    Some(receiver_message::Message::Event(event)) => {
                        events.send(event).await?;
                    }
                    None => {}
                }
            }
            anyhow::Ok(())
        };
        // Apart, so a slow event never holds back the status.
        tokio::select! {
            received = receive => received,
            applied = self.apply(queued, &outbound) => applied,
        }
    }

    async fn store(&self, status: &Status, warned: &mut bool) {
        let report = report(status);
        if !*warned && report.expires_too_early(self.retention) {
            *warned = true;
            tracing::warn!(
                receiver_keeps = %format!("{:#}", report.retention_max_age),
                records_kept = %format!("{:#}", self.retention),
                "delivery records expire before the receiver drops events: raise `webhookReceiver.retention`"
            );
        }
        if let Err(error) = webhook_receiver_status::store_status(&self.pool, &report).await {
            tracing::warn!(error = %error, "storing the receiver status failed");
        }
    }

    /// Ingests the events one after the other and acks what is done.
    async fn apply(
        &self,
        mut events: mpsc::Receiver<Event>,
        outbound: &mpsc::Sender<ControlMessage>,
    ) -> anyhow::Result<()> {
        while let Some(event) = events.recv().await {
            let outcome = match event.event_id.parse() {
                Ok(delivery) => {
                    let origin = Origin::Receiver {
                        receiver_id: self.id.clone(),
                        delivery,
                        verified_by_receiver: event.verified_by_receiver,
                    };
                    let headers: Vec<_> = event
                        .headers
                        .into_iter()
                        .map(|header| (header.name, header.value))
                        .collect();
                    let outcome = self
                        .webhooks
                        .ingest(&event.plugin, &headers, &event.body, &origin)
                        .await;
                    ack_of(&outcome)
                }
                Err(error) => {
                    tracing::warn!(error = %error, "receiver event without a ULID");
                    Some(AckOutcome::Rejected)
                }
            };
            if let Some(outcome) = outcome {
                let ack = Ack {
                    event_id: event.event_id,
                    outcome: outcome.into(),
                };
                send(outbound, control_message::Message::Ack(ack)).await?;
            }
        }
        Ok(())
    }
}

async fn send(
    outbound: &mpsc::Sender<ControlMessage>,
    message: control_message::Message,
) -> anyhow::Result<()> {
    let message = ControlMessage {
        message: Some(message),
    };
    // Not the error itself: it carries the message, and routes hold secrets.
    outbound
        .send(message)
        .await
        .map_err(|_closed| anyhow::anyhow!("the stream is closed"))
}

/// `None`: no ack, the receiver sends the event again.
fn ack_of(outcome: &Outcome) -> Option<AckOutcome> {
    match outcome {
        Outcome::Applied | Outcome::Duplicate { applied: true } => Some(AckOutcome::Applied),
        Outcome::Rejected(_) | Outcome::Duplicate { applied: false } => Some(AckOutcome::Rejected),
        Outcome::Transient(_) => None,
    }
}

fn report(status: &Status) -> StatusReport {
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    let max_age = status.retention_max_age.as_ref();
    StatusReport {
        spool_events: count(status.spool_events),
        spool_bytes: count(status.spool_bytes),
        oldest_event: status
            .oldest_event
            .as_ref()
            .and_then(df_proto::time::from_proto),
        dropped_total: count(status.dropped_total),
        rejected_total: count(status.rejected_total),
        retention_max_age: SignedDuration::from_secs(max_age.map_or(0, |age| age.seconds)),
        retention_max_bytes: count(status.retention_max_bytes),
    }
}

#[cfg(test)]
mod tests;
