//! The receiver as it runs: both listeners on loopback ports.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use df_proto::webhook::v1::webhook_receiver_client::WebhookReceiverClient;
use df_proto::webhook::v1::{
    ControlMessage, ReceiverMessage, Routes, control_message, receiver_message,
};
use df_telemetry::testing::Probe;
use df_tls::testing::{SERVER_NAME, TestPki};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint};
use tonic::{Code, Request, Streaming};

use super::*;
use crate::testing::{ControlPlaneKey, hmac_route, signed_headers};

struct Server {
    running: Running,
    probe: Probe,
    key: ControlPlaneKey,
    pki: TestPki,
    dir: tempfile::TempDir,
}

impl Server {
    /// With TLS files on the gRPC port, and on the webhook port too when `webhook_tls`.
    async fn start(webhook_tls: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let pki = TestPki::new().unwrap();
        pki.write_server_tls(dir.path()).unwrap();
        let key = ControlPlaneKey::new();
        let probe = Probe::new();
        let config = config(dir.path(), &key, webhook_tls);
        let running = start_with(config, &probe.meter(), Duration::ZERO)
            .await
            .unwrap();
        Self {
            running,
            probe,
            key,
            pki,
            dir,
        }
    }

    async fn channel(&self) -> Channel {
        let tls = ClientTlsConfig::new()
            .domain_name(SERVER_NAME)
            .ca_certificate(Certificate::from_pem(&self.pki.ca_pem));
        Endpoint::from_shared(format!("https://{}", self.running.grpc_addr))
            .unwrap()
            .tls_config(tls)
            .unwrap()
            .connect()
            .await
            .unwrap()
    }

    /// The status of a `/webhooks/github` delivery signed with `secret`.
    async fn post(&self, secret: &str, body: &str) -> String {
        let signature = signed_headers(secret, body.as_bytes());
        let request = format!(
            "POST /webhooks/github HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
             X-Hub-Signature-256: {signature}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let tcp = TcpStream::connect(self.running.webhook_addr).await.unwrap();
        exchange(tcp, &request).await
    }
}

async fn exchange(mut stream: impl AsyncRead + AsyncWrite + Unpin, request: &str) -> String {
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = [0; 12];
    stream.read_exact(&mut response).await.unwrap();
    String::from_utf8(response[9..].to_vec()).unwrap()
}

fn config(dir: &Path, key: &ControlPlaneKey, webhook_tls: bool) -> Config {
    let path = |name| dir.join(name).display().to_string();
    let files = format!(
        "certFile = {:?}\nkeyFile = {:?}\n",
        path("tls.crt"),
        path("tls.key")
    );
    let webhook = if webhook_tls {
        format!("[webhook.tls]\n{files}")
    } else {
        String::new()
    };
    let toml = format!(
        "dataDir = {:?}\n[auth]\nid = \"df-test\"\npublicKeys = [{:?}]\n\
         [webhook]\nlisten = \"127.0.0.1:0\"\n{webhook}\
         [grpc]\nlisten = \"127.0.0.1:0\"\n[grpc.tls]\n{files}",
        path("data"),
        key.public_pem,
    );
    Config::parse(&toml, []).unwrap()
}

struct ControlPlane {
    to_receiver: mpsc::Sender<ControlMessage>,
    from_receiver: Streaming<ReceiverMessage>,
}

async fn connect(channel: Channel, token: Option<String>) -> Result<ControlPlane, tonic::Status> {
    let (to_receiver, messages) = mpsc::channel(8);
    let mut request = Request::new(ReceiverStream::new(messages));
    if let Some(token) = token {
        let bearer = format!("Bearer {token}").parse().unwrap();
        request.metadata_mut().insert("authorization", bearer);
    }
    let response = WebhookReceiverClient::new(channel).connect(request).await?;
    Ok(ControlPlane {
        to_receiver,
        from_receiver: response.into_inner(),
    })
}

impl ControlPlane {
    async fn next(&mut self) -> receiver_message::Message {
        let message = tokio::time::timeout(Duration::from_secs(30), self.from_receiver.message())
            .await
            .expect("a message in time");
        message.unwrap().unwrap().message.unwrap()
    }
}

#[tokio::test]
async fn deliveries_wait_for_the_control_plane_and_then_go_over_its_stream() {
    let server = Server::start(false).await;
    let token = server.key.token("df-test");
    let mut first = connect(server.channel().await, Some(token.clone()))
        .await
        .unwrap();
    let routes = Routes {
        routes: vec![hmac_route("github", "s3cret")],
    };
    let push = ControlMessage {
        message: Some(control_message::Message::Routes(routes)),
    };
    first.to_receiver.send(push.clone()).await.unwrap();
    assert!(matches!(
        first.next().await,
        receiver_message::Message::Status(_)
    ));
    wait_for_route(&server).await;
    drop(first);

    assert_eq!(server.post("s3cret", "away").await, "202");

    let mut back = connect(server.channel().await, Some(token)).await.unwrap();
    back.to_receiver.send(push).await.unwrap();
    let event = loop {
        if let receiver_message::Message::Event(event) = back.next().await {
            break event;
        }
    };
    assert_eq!(&event.body[..], b"away");
    assert_eq!(server.probe.total(metrics::CONNECTED, &[]), 1.0);
}

/// Posts until the pushed route is in place (it arrives on another task).
async fn wait_for_route(server: &Server) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !server.running.intake.serves("github") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_stream_needs_a_token_for_this_receiver() {
    let server = Server::start(false).await;

    for token in [None, Some(server.key.token("df-other"))] {
        let refused = connect(server.channel().await, token).await.err().unwrap();
        assert_eq!(refused.code(), Code::Unauthenticated);
    }
}

#[tokio::test]
async fn the_grpc_port_speaks_tls_only() {
    let server = Server::start(false).await;
    let endpoint = Endpoint::from_shared(format!("http://{}", server.running.grpc_addr)).unwrap();

    let plain = async {
        let channel = endpoint.connect().await.map_err(|e| e.to_string())?;
        connect(channel, Some(server.key.token("df-test")))
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    };

    assert!(plain.await.is_err());
}

#[tokio::test]
async fn once_shutdown_started_a_new_stream_is_unavailable() {
    let server = Server::start(false).await;
    let channel = server.channel().await;
    let token = server.key.token("df-test");
    let _open = connect(channel.clone(), Some(token.clone())).await.unwrap();

    server.running.begin_shutdown();

    let refused = connect(channel, Some(token)).await.err().unwrap();
    assert_eq!(refused.code(), Code::Unavailable);
    assert_eq!(refused.message(), "shutting down");
    server.running.shutdown().await;
}

#[tokio::test]
async fn a_replaced_certificate_is_used_by_new_connections_of_the_webhook_port() {
    let server = Server::start(true).await;
    let handshake = |ca_pem: String| {
        let addr = server.running.webhook_addr;
        async move {
            let mut roots = rustls::RootCertStore::empty();
            roots
                .add(CertificateDer::from_pem_slice(ca_pem.as_bytes()).unwrap())
                .unwrap();
            let config =
                rustls::ClientConfig::builder_with_provider(Arc::new(df_tls::ring_provider()))
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_root_certificates(roots)
                    .with_no_client_auth();
            let tcp = TcpStream::connect(addr).await.unwrap();
            let name = ServerName::try_from(SERVER_NAME).unwrap();
            let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
                .connect(name, tcp)
                .await?;
            let request = "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
            Ok::<_, io::Error>(exchange(stream, request).await)
        }
    };
    assert_eq!(handshake(server.pki.ca_pem.clone()).await.unwrap(), "404");

    let renewed = TestPki::new().unwrap();
    renewed.write_server_tls(server.dir.path()).unwrap();

    assert_eq!(handshake(renewed.ca_pem.clone()).await.unwrap(), "404");
    assert!(handshake(server.pki.ca_pem.clone()).await.is_err());
}

#[tokio::test]
async fn a_certificate_file_that_is_missing_stops_the_start_and_names_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), &ControlPlaneKey::new(), false);

    let error = start(config, &Probe::new().meter()).await.err().unwrap();

    assert!(error.to_string().contains("grpc.tls"), "{error}");
}

#[tokio::test]
async fn the_gauges_show_the_spool_and_that_no_control_plane_is_there() {
    let server = Server::start(false).await;
    server
        .running
        .intake
        .apply_routes(vec![hmac_route("github", "s3cret")])
        .unwrap();

    assert_eq!(server.post("s3cret", "a").await, "202");

    let gauge = |name| server.probe.total(name, &[]);
    assert_eq!(gauge(metrics::SPOOL_EVENTS), 1.0);
    assert!(gauge(metrics::SPOOL_SIZE) > 0.0);
    assert!(gauge(metrics::OLDEST_AGE) >= 0.0);
    assert_eq!(gauge(metrics::CONNECTED), 0.0);
    assert_eq!(gauge(metrics::ACCEPTED), 1.0);
}
