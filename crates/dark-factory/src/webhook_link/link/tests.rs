//! The link against a real receiver on loopback ports; the ingest is a fake.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use df_db::webhook_deliveries::DeliveryOutcome;
use df_proto::webhook::v1::signature_scheme::Scheme;
use df_proto::webhook::v1::{HmacSha256, SignatureScheme};
use df_tls::testing::{SERVER_NAME, TestPki};
use df_web::webhook_receiver::ReceiverSettings;
use df_web::webhooks::{IngestError, WebhookIngest, WebhookRejection, WebhookSetup};
use df_webhook_receiver::config::Config;
use df_webhook_receiver::server::{self, Running};
use tempfile::TempDir;

use super::*;
use crate::webhook_link::{generate, key_pair, public_key_pem};

const HMAC_SECRET: &str = "s3cret";

/// Answers by the body: `rejected` is refused, `transient` fails on its first attempt.
#[derive(Default)]
struct FakeIngest {
    /// Plugin, body and whether it came from the receiver.
    seen: Mutex<Vec<(String, String, bool)>>,
}

impl FakeIngest {
    fn attempts(&self, body: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, seen, _)| seen == body)
            .count()
    }
}

#[async_trait]
impl WebhookIngest for FakeIngest {
    fn is_loaded(&self, _plugin: &str) -> bool {
        true
    }

    fn setup(&self, _plugin: &str) -> WebhookSetup {
        WebhookSetup::Ready
    }

    fn secret(&self, _plugin: &str) -> Option<SecretString> {
        None
    }

    async fn ingest(
        &self,
        plugin: &str,
        _headers: &[(String, String)],
        body: &[u8],
        origin: &Origin,
    ) -> Outcome {
        let body = String::from_utf8_lossy(body).into_owned();
        let from_receiver =
            matches!(origin, Origin::Receiver { receiver_id, .. } if receiver_id == "df-edge");
        let first = self.attempts(&body) == 0;
        self.seen
            .lock()
            .unwrap()
            .push((plugin.to_string(), body.clone(), from_receiver));
        match body.as_str() {
            "rejected" => Outcome::Rejected(WebhookRejection::Invalid),
            "transient" if first => Outcome::Transient(IngestError::Apply("database down".into())),
            _ => Outcome::Applied,
        }
    }
}

struct Fixture {
    dir: TempDir,
    pki: TestPki,
    key: SecretString,
    pool: PgPool,
    ingest: Arc<FakeIngest>,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let pki = TestPki::new().unwrap();
        pki.write_server_tls(dir.path()).unwrap();
        std::fs::write(dir.path().join("ca.pem"), &pki.ca_pem).unwrap();
        Self {
            dir,
            pki,
            key: generate().unwrap(),
            pool: df_test_postgres::migrated_pool(&df_db::MIGRATOR).await,
            ingest: Arc::default(),
        }
    }

    async fn receiver(&self, grpc_port: u16) -> Running {
        let paths = self.pki.write_server_tls(self.dir.path()).unwrap();
        // The receiver runs with the config bundle of the UI.
        let bundle = df_web::webhook_receiver::bundle(&ReceiverSettings {
            id: "df-edge".into(),
            address: "https://localhost:8443".parse().unwrap(),
            public_url: None,
            retention: SignedDuration::from_hours(168),
            public_key: public_key_pem(&key_pair(&self.key).unwrap()),
            routes: std::collections::BTreeMap::new(),
        });
        let toml = format!(
            r#"
dataDir = '{data}'
{bundle}
[webhook]
listen = "127.0.0.1:0"
[grpc]
listen = "127.0.0.1:{grpc_port}"
[grpc.tls]
certFile = '{cert}'
keyFile = '{private}'
"#,
            data = self.dir.path().join("spool").display(),
            cert = paths.cert_file.display(),
            private = paths.key_file.display(),
        );
        let config = Config::parse(&toml, []).unwrap();
        server::start(config, &opentelemetry::global::meter("test"))
            .await
            .unwrap()
    }

    /// Starts the link to `grpc_port`; `private_ca` trusts the test CA.
    fn link(&self, grpc_port: u16, private_ca: bool) -> Started {
        self.link_keeping(grpc_port, private_ca, "168h")
    }

    /// [`Self::link`] that keeps delivery records for `retention`.
    fn link_keeping(&self, grpc_port: u16, private_ca: bool, retention: &str) -> Started {
        let mut config = serde_json::json!({
            "address": format!("https://{SERVER_NAME}:{grpc_port}"),
            "id": "df-edge",
            "retention": retention,
        });
        if private_ca {
            config["tls"] = serde_json::json!({ "ca": self.dir.path().join("ca.pem") });
        }
        let config = serde_json::from_value(config).unwrap();
        let route = Route {
            plugin: "forgejo".into(),
            scheme: Some(SignatureScheme {
                scheme: Some(Scheme::HmacSha256(HmacSha256 {
                    header: "X-Signature".into(),
                    prefix: String::new(),
                })),
            }),
            secret: HMAC_SECRET.into(),
        };
        let meter = opentelemetry::global::meter("test");
        let webhooks = Webhooks::new(self.ingest.clone(), &meter);
        let link = Link::new(
            &config,
            "test-instance",
            &self.key,
            vec![route],
            webhooks,
            self.pool.clone(),
        )
        .unwrap();
        let (leader, is_leader) = watch::channel(false);
        let (stop, stopped) = watch::channel(false);
        Started {
            leader,
            _stop: stop,
            task: tokio::spawn(link.run(is_leader, stopped)),
        }
    }

    async fn connected(&self) -> bool {
        webhook_receiver_status::status(&self.pool)
            .await
            .unwrap()
            .is_some_and(|status| status.connected)
    }

    async fn wait_connected(&self, expected: bool) {
        eventually(async || self.connected().await == expected).await;
    }
}

struct Started {
    leader: watch::Sender<bool>,
    _stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Started {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn eventually(mut condition: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !condition().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the condition holds in time");
}

/// Posts `body` signed to `plugin` and returns the status.
async fn post(receiver: &Running, plugin: &str, body: &str) -> u16 {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, HMAC_SECRET.as_bytes());
    let signature = hex::encode(ring::hmac::sign(&key, body.as_bytes()));
    reqwest::Client::new()
        .post(format!(
            "http://{}/webhooks/{plugin}",
            receiver.webhook_addr
        ))
        .header("X-Signature", signature)
        .body(body.to_string())
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test]
async fn the_leader_dials_and_acks_by_the_outcome_of_each_event() {
    let f = Fixture::new().await;
    let receiver = f.receiver(0).await;
    let link = f.link(receiver.grpc_addr.port(), true);

    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!f.connected().await, "a follower does not dial");
    link.leader.send_replace(true);
    f.wait_connected(true).await;

    // The routes arrived: the receiver accepts the plugin of a route and no other.
    eventually(async || post(&receiver, "forgejo", "applied").await == 202).await;
    assert_eq!(post(&receiver, "github", "other").await, 404);
    assert_eq!(post(&receiver, "forgejo", "rejected").await, 202);
    assert_eq!(post(&receiver, "forgejo", "transient").await, 202);

    // Only the transient event is sent again.
    eventually(async || f.ingest.attempts("transient") == 2).await;
    assert_eq!(f.ingest.attempts("applied"), 1);
    assert_eq!(f.ingest.attempts("rejected"), 1);
    assert!(
        f.ingest
            .seen
            .lock()
            .unwrap()
            .iter()
            .all(|(plugin, _, from_receiver)| plugin == "forgejo" && *from_receiver)
    );
    // The next status shows the acked spool empty.
    eventually(async || {
        webhook_receiver_status::status(&f.pool)
            .await
            .unwrap()
            .is_some_and(|s| s.report.spool_events == 0 && s.report.rejected_total == 1)
    })
    .await;
    let stored = webhook_receiver_status::status(&f.pool).await.unwrap();
    assert_eq!(stored.unwrap().report.retention_max_bytes, 1 << 30);

    link.leader.send_replace(false);
    f.wait_connected(false).await;
    receiver.shutdown().await;
}

#[tokio::test]
async fn the_leader_deletes_expired_delivery_records_periodically() {
    let f = Fixture::new().await;
    let record = async |id: &str| {
        webhook_deliveries::record(&f.pool, "df-edge", id, DeliveryOutcome::Applied)
            .await
            .unwrap();
    };
    let expire = async |id: &str| {
        sqlx::query(
            "UPDATE webhook_deliveries SET recorded_at = now() - interval '2 hours' \
             WHERE event_id = $1",
        )
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();
    };
    let gone = async |id: &str| {
        webhook_deliveries::recorded(&f.pool, "df-edge", id)
            .await
            .unwrap()
            .is_none()
    };
    record("first").await;
    expire("first").await;
    record("fresh").await;

    // Nobody listens on the port: the cleanup does not need the stream.
    let link = f.link_keeping(1, true, "1h");
    link.leader.send_replace(true);
    eventually(async || gone("first").await).await;

    record("later").await;
    expire("later").await;
    tokio::time::pause();
    tokio::time::advance(EXPIRY_INTERVAL).await;
    tokio::time::resume();
    eventually(async || gone("later").await).await;
    assert!(!gone("fresh").await);
}

#[tokio::test]
async fn an_unreachable_receiver_is_dialled_again() {
    let f = Fixture::new().await;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let link = f.link(port, true);
    link.leader.send_replace(true);
    tokio::time::sleep(Duration::from_millis(500)).await;

    let receiver = f.receiver(port).await;

    f.wait_connected(true).await;
    receiver.shutdown().await;
}

#[tokio::test]
async fn a_certificate_of_an_unknown_ca_is_refused() {
    let f = Fixture::new().await;
    let receiver = f.receiver(0).await;
    let link = f.link(receiver.grpc_addr.port(), false);
    link.leader.send_replace(true);

    tokio::time::sleep(Duration::from_secs(2)).await;

    assert!(!f.connected().await);
    receiver.shutdown().await;
}

#[tokio::test]
async fn delivery_records_that_expire_too_early_are_logged() {
    let (logs, _guard) = df_telemetry::testing::capture("warn");
    let f = Fixture::new().await;
    let receiver = f.receiver(0).await;
    // The receiver keeps events for 7 days.
    let link = f.link_keeping(receiver.grpc_addr.port(), true, "1h");
    link.leader.send_replace(true);

    f.wait_connected(true).await;

    eventually(async || {
        logs.text()
            .contains("delivery records expire before the receiver drops events")
    })
    .await;
    receiver.shutdown().await;
}
