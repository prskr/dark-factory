//! Issuance against a fake ACME server: the protocol steps of RFC 8555 without checking the
//! account's signatures, with a real TLS-ALPN-01 validation of the receiver's webhook port.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use df_telemetry::testing::Probe;
use df_tls::testing::{SERVER_NAME, TestPki};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use x509_parser::prelude::{FromDer as _, X509Certificate};

use crate::config::Config;
use crate::server::{TlsListener, start_with};
use crate::testing::ControlPlaneKey;

const DOMAIN: &str = "hooks.example.org";

#[derive(Clone)]
struct Ca {
    base: String,
    receiver: watch::Receiver<Option<std::net::SocketAddr>>,
    issuer: Arc<rcgen::Issuer<'static, rcgen::KeyPair>>,
    state: Arc<Mutex<Order>>,
}

#[derive(Default)]
struct Order {
    validated: bool,
    certificate: Option<String>,
    orders: usize,
}

fn reply(status: StatusCode, location: Option<String>, body: Value) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert("replay-nonce", "bm9uY2U".parse().unwrap());
    if let Some(location) = location {
        headers.insert(header::LOCATION, location.parse().unwrap());
    }
    (status, headers, body.to_string()).into_response()
}

impl Ca {
    fn order(&self) -> Value {
        let state = self.state.lock().unwrap();
        let status = match (&state.certificate, state.validated) {
            (Some(_), _) => "valid",
            (None, true) => "ready",
            (None, false) => "pending",
        };
        let mut order = json!({
            "status": status,
            "authorizations": [format!("{}/authz", self.base)],
            "finalize": format!("{}/finalize", self.base),
        });
        if state.certificate.is_some() {
            order["certificate"] = json!(format!("{}/certificate", self.base));
        }
        order
    }

    fn challenge(&self, status: &str) -> Value {
        json!({
            "type": "tls-alpn-01",
            "url": format!("{}/challenge", self.base),
            "token": "token-1",
            "status": status,
        })
    }
}

async fn directory(State(ca): State<Ca>) -> Response {
    let url = |path| format!("{}/{path}", ca.base);
    let body = json!({
        "newNonce": url("nonce"),
        "newAccount": url("account"),
        "newOrder": url("order"),
    });
    reply(StatusCode::OK, None, body)
}

async fn new_order(State(ca): State<Ca>) -> Response {
    ca.state.lock().unwrap().orders += 1;
    let location = format!("{}/order/1", ca.base);
    reply(StatusCode::CREATED, Some(location), ca.order())
}

async fn authorization(State(ca): State<Ca>) -> Response {
    let body = json!({
        "identifier": {"type": "dns", "value": DOMAIN},
        "status": "pending",
        "challenges": [ca.challenge("pending")],
    });
    reply(StatusCode::OK, None, body)
}

/// Validates like a CA: a handshake with ALPN `acme-tls/1` must present a certificate with the
/// `acmeIdentifier` extension.
async fn validate(State(ca): State<Ca>) -> Response {
    let mut receiver = ca.receiver.clone();
    let addr = receiver.wait_for(Option::is_some).await.unwrap().unwrap();
    let presented = handshake(addr, &[b"acme-tls/1"]).await.unwrap();
    let (_, certificate) = X509Certificate::from_der(&presented).unwrap();
    let identifier = certificate
        .extensions()
        .iter()
        .any(|e| e.oid.to_id_string() == "1.3.6.1.5.5.7.1.31");
    assert!(identifier, "no acmeIdentifier in the challenge certificate");
    ca.state.lock().unwrap().validated = true;
    reply(StatusCode::OK, None, ca.challenge("valid"))
}

async fn order(State(ca): State<Ca>) -> Response {
    reply(StatusCode::OK, None, ca.order())
}

async fn finalize(State(ca): State<Ca>, body: String) -> Response {
    let decode = |value: &Value| URL_SAFE_NO_PAD.decode(value.as_str().unwrap()).unwrap();
    let jws: Value = serde_json::from_str(&body).unwrap();
    let payload: Value = serde_json::from_slice(&decode(&jws["payload"])).unwrap();
    let csr = decode(&payload["csr"]).into();
    let request = rcgen::CertificateSigningRequestParams::from_der(&csr).unwrap();
    let certificate = request.signed_by(&ca.issuer).unwrap();
    ca.state.lock().unwrap().certificate = Some(certificate.pem());
    reply(StatusCode::OK, None, ca.order())
}

async fn certificate(State(ca): State<Ca>) -> Response {
    let mut response = reply(StatusCode::OK, None, Value::Null);
    let pem = ca.state.lock().unwrap().certificate.clone().unwrap();
    *response.body_mut() = pem.into();
    response
}

/// Accepts any certificate, to look at it.
#[derive(Debug)]
struct Any;

impl ServerCertVerifier for Any {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        df_tls::ring_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// The leaf certificate the port presents for [`DOMAIN`].
async fn handshake(addr: std::net::SocketAddr, alpn: &[&[u8]]) -> std::io::Result<Vec<u8>> {
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(df_tls::ring_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Any))
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    let tcp = TcpStream::connect(addr).await?;
    let name = ServerName::try_from(DOMAIN).unwrap();
    let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await?;
    let certificates = stream.get_ref().1.peer_certificates().unwrap();
    Ok(certificates[0].to_vec())
}

#[tokio::test]
async fn a_certificate_is_ordered_answered_on_the_webhook_port_and_kept_for_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let pki = TestPki::new().unwrap();
    let files = pki.write_server_tls(dir.path()).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let tls = df_tls::TlsReloader::load_server(&files.cert_file, &files.key_file, &[b"http/1.1"])
        .await
        .unwrap();
    let (receiver_addr, receiver) = watch::channel(None);
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca_params = rcgen::CertificateParams::default();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca = Ca {
        base: format!("https://{SERVER_NAME}:{}", addr.port()),
        receiver,
        issuer: Arc::new(rcgen::Issuer::new(ca_params, ca_key)),
        state: Arc::default(),
    };
    let app = Router::new()
        .route("/directory", get(directory))
        .route(
            "/nonce",
            get(|| async { reply(StatusCode::OK, None, Value::Null) }),
        )
        .route(
            "/account",
            post(|State(ca): State<Ca>| async move {
                let location = format!("{}/account/1", ca.base);
                reply(
                    StatusCode::CREATED,
                    Some(location),
                    json!({"status": "valid"}),
                )
            }),
        )
        .route("/order", post(new_order))
        .route("/order/1", post(order))
        .route("/authz", post(authorization))
        .route("/challenge", post(validate))
        .route("/finalize", post(finalize))
        .route("/certificate", post(certificate))
        .with_state(ca.clone());
    let listener = TlsListener::new(df_tls::tls_incoming(listener, tls), addr);
    tokio::spawn(async move { axum::serve(listener, app).await });

    let config = || {
        let toml = format!(
            "dataDir = {:?}\n[auth]\nid = \"a\"\npublicKeys = [{:?}]\n\
             [webhook]\nlisten = \"127.0.0.1:0\"\n[webhook.tls]\nacme = true\n\
             [grpc]\nlisten = \"127.0.0.1:0\"\n[grpc.tls]\nacme = true\n\
             [acme]\ndomains = [{DOMAIN:?}]\ndirectory = \"{}/directory\"\nca = {:?}\n",
            dir.path().join("data"),
            ControlPlaneKey::new().public_pem,
            ca.base,
            files.client_ca_file,
        );
        Config::parse(&toml, []).unwrap()
    };
    let running = start_with(config(), &Probe::new().meter(), Duration::ZERO)
        .await
        .unwrap();
    receiver_addr.send(Some(running.webhook_addr)).unwrap();

    let issued = || {
        let pem = ca.state.lock().unwrap().certificate.clone()?;
        Some(
            CertificateDer::from_pem_slice(pem.as_bytes())
                .unwrap()
                .to_vec(),
        )
    };
    let serves_issued = |addr| async move {
        let served = async {
            let mut presented = None;
            while presented.is_none() || presented != issued() {
                tokio::time::sleep(Duration::from_millis(20)).await;
                presented = handshake(addr, &[b"http/1.1"]).await.ok();
            }
        };
        tokio::time::timeout(Duration::from_secs(30), served)
            .await
            .expect("the issued certificate is served");
    };
    serves_issued(running.webhook_addr).await;
    running.shutdown().await;

    let again = start_with(config(), &Probe::new().meter(), Duration::ZERO)
        .await
        .unwrap();
    serves_issued(again.webhook_addr).await;
    assert_eq!(ca.state.lock().unwrap().orders, 1, "ordered again");
}
