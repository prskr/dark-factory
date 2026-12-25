//! Export of metrics and spans over OTLP (`specs/telemetry/spec.md`): the protocol, the endpoint
//! and the trust of the server certificate.
//!
//! The exporters read their configuration from the environment, and `set_var` is unsafe in
//! edition 2024: every export test re-executes this binary as a child process with the `OTEL_*`
//! variables set (design D4 of `otlp-http-export`). The parent runs an in-process HTTP(S) stub
//! that records what arrives.

use std::io::Write as _;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use bytes::Bytes;
use df_telemetry::otel::{Component, Telemetry};
use df_tls::testing::TestPki;
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoBuilder;
use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
use opentelemetry_proto::tonic::common::v1::any_value;
use prost::Message as _;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tracing_subscriber::layer::SubscriberExt as _;

/// Set by the parent: the re-executed binary runs [`child`] instead of no-oping.
const CHILD: &str = "DF_OTLP_EXPORT_CHILD";

/// The gRPC service path of the OTLP metrics export; the stub records the path of every request.
const GRPC_METRICS_EXPORT: &str = "/opentelemetry.proto.collector.metrics.v1.MetricsService/Export";

/// The gRPC service path of the OTLP logs export.
const GRPC_LOGS_EXPORT: &str = "/opentelemetry.proto.collector.logs.v1.LogsService/Export";

/// The target of the log event the child emits, set explicitly so the test can find it.
const CHILD_LOG_TARGET: &str = "df_test_child";

/// The child side of the export tests: no-op unless the parent re-executed this binary with
/// `CHILD` set. Exports one counter, one span and one log event with the environment the parent
/// chose and flushes all of them on shutdown, so the parent can check what the stub received.
#[tokio::test]
async fn child() -> Result<()> {
    if std::env::var_os(CHILD).is_none() {
        return Ok(());
    }
    // The HTTP exporter builds its client on the process-default provider (design D1); the
    // binaries install it in `main`, a test process must do it itself.
    df_tls::ring_provider()
        .install_default()
        .map_err(|e| anyhow::anyhow!("a crypto provider is already installed: {e:?}"))?;
    let telemetry = Telemetry::start(Component::ControlPlane).await?;
    // The fmt layer goes to stderr, which the parent includes in its failure messages: an
    // export that fails inside the child must be diagnosable from the parent's output.
    let mut layers: Vec<df_telemetry::logging::BoxedLayer> = Vec::new();
    layers.extend(telemetry.trace_layer());
    layers.extend(telemetry.logs_layer());
    let subscriber = tracing_subscriber::registry().with(layers).with(
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .without_time(),
    );
    tracing::subscriber::set_global_default(subscriber)?;
    tracing::info_span!("df.test.child").in_scope(|| {});
    opentelemetry::global::meter("df-test")
        .u64_counter("df.test.export")
        .build()
        .add(1, &[]);
    // The last event before the shutdown: the flush must still export it.
    tracing::info!(target: CHILD_LOG_TARGET, df_test_field = "field-value", "df test log event");
    telemetry.shutdown(Duration::from_secs(10)).await;
    Ok(())
}

/// Re-executes this test binary as the child: a clean `OTEL_*` slate, `CHILD` set and the
/// variables of `env`. Async, so the stub of the parent keeps accepting while the child runs.
async fn run_child(env: &[(&str, &str)]) -> Result<std::process::Output> {
    let mut command = tokio::process::Command::new(std::env::current_exe()?);
    for (name, _) in std::env::vars() {
        if name.starts_with("OTEL_") {
            command.env_remove(name);
        }
    }
    command
        .env(CHILD, "1")
        .args(["--exact", "child", "--nocapture"])
        .envs(env.iter().copied());
    Ok(command.output().await?)
}

/// Fails with the child's output unless it exited successfully.
fn assert_child_ok(output: &std::process::Output) -> Result<()> {
    if !output.status.success() {
        bail!(
            "child exited with {}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

/// What the stub recorded of one request.
#[derive(Debug)]
struct Recorded {
    path: String,
    content_type: String,
    headers: hyper::HeaderMap,
    body: Bytes,
}

/// An in-process OTLP collector stub: it answers every POST with an empty protobuf response and
/// records what arrived. Plain HTTP, or HTTPS with the given server configuration. It serves
/// HTTP/1.1 and HTTP/2 (gRPC) on one port, so one endpoint can receive both protocols.
struct Stub {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Recorded>>>,
    tls_failures: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Stub {
    async fn start(tls: Option<rustls::ServerConfig>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let tls_failures = Arc::new(Mutex::new(Vec::new()));
        let failed = tls_failures.clone();
        let acceptor = tls.map(|config| TlsAcceptor::from(Arc::new(config)));
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve_one(
                    stream,
                    acceptor.clone(),
                    recorded.clone(),
                    failed.clone(),
                ));
            }
        });
        Ok(Self {
            addr,
            seen,
            tls_failures,
            task,
        })
    }

    /// The requests recorded so far.
    fn requests(&self) -> Vec<Recorded> {
        self.seen.lock().map_or_default(|seen| {
            seen.iter()
                .map(|r| Recorded {
                    path: r.path.clone(),
                    content_type: r.content_type.clone(),
                    headers: r.headers.clone(),
                    body: r.body.clone(),
                })
                .collect()
        })
    }

    /// The TLS handshakes that failed, with their error. A client that rejects the server
    /// certificate aborts the handshake, before any request exists.
    fn tls_failures(&self) -> Vec<String> {
        self.tls_failures.lock().map_or_default(|f| f.clone())
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Serves one accepted connection, through TLS when `acceptor` is set. A failed handshake is
/// recorded: a client that rejects the server certificate aborts here, before any request.
async fn serve_one<S>(
    stream: S,
    acceptor: Option<TlsAcceptor>,
    recorded: Arc<Mutex<Vec<Recorded>>>,
    tls_failures: Arc<Mutex<Vec<String>>>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    match acceptor {
        Some(acceptor) => match acceptor.accept(stream).await {
            Ok(tls) => serve(tls, recorded).await,
            Err(err) => {
                if let Ok(mut failures) = tls_failures.lock() {
                    failures.push(err.to_string());
                }
            }
        },
        None => serve(stream, recorded).await,
    }
}

/// Serves one connection: every request is recorded and answered; a gRPC request gets a
/// trailers-only response (`grpc-status` in the headers), any other an empty protobuf response.
async fn serve<S>(stream: S, recorded: Arc<Mutex<Vec<Recorded>>>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |request: Request<Incoming>| {
        let recorded = recorded.clone();
        async move {
            let (parts, body) = request.into_parts();
            let body = body
                .collect()
                .await
                .map_or_else(|_| Bytes::new(), http_body_util::Collected::to_bytes);
            let content_type = parts
                .headers
                .get(hyper::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string();
            if let Ok(mut seen) = recorded.lock() {
                seen.push(Recorded {
                    path: parts.uri.path().to_string(),
                    content_type: content_type.clone(),
                    headers: parts.headers,
                    body,
                });
            }
            let response = Response::builder();
            let response = if content_type.starts_with("application/grpc") {
                response
                    .header(hyper::header::CONTENT_TYPE, "application/grpc")
                    .header("grpc-status", "0")
            } else {
                response.header(hyper::header::CONTENT_TYPE, "application/x-protobuf")
            };
            Ok::<_, std::convert::Infallible>(
                response.body(Full::new(Bytes::new())).expect("response"),
            )
        }
    });
    // A client that hangs up mid-request ends the connection with an error; tests check results.
    // The auto builder tells HTTP/1.1 and HTTP/2 (gRPC) apart per connection, so one stub port
    // serves both protocols of the per-signal test.
    AutoBuilder::new(TokioExecutor::new())
        .serve_connection(TokioIo::new(stream), service)
        .await
        .ok();
}

/// The server configuration of the test PKI (its certificate is for `localhost`).
fn server_tls(pki: &TestPki) -> Result<rustls::ServerConfig> {
    let cert = CertificateDer::from_pem_slice(pki.server_cert_pem.as_bytes())?;
    let key = PrivateKeyDer::from_pem_slice(pki.server_key_pem.as_bytes())?;
    Ok(
        rustls::ServerConfig::builder_with_provider(Arc::new(df_tls::ring_provider()))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)?,
    )
}

/// The paths the stub saw.
fn paths(stub: &Stub) -> Vec<String> {
    stub.requests().iter().map(|r| r.path.clone()).collect()
}

/// Decodes the body of an OTLP logs export request: raw protobuf over HTTP, one length-prefixed
/// frame over gRPC.
fn decode_logs(request: &Recorded) -> Result<ExportLogsServiceRequest> {
    let body = &request.body;
    let message = if request.content_type.starts_with("application/grpc") {
        // Frame header: a compression flag and the big-endian message length.
        const HEADER: usize = 5;
        let header = body
            .get(..HEADER)
            .context("gRPC request shorter than the frame header")?;
        let len = u32::from_be_bytes(
            header
                .get(1..HEADER)
                .context("gRPC frame header without a length")?
                .try_into()
                .context("gRPC frame length is not four bytes")?,
        ) as usize;
        body.get(HEADER..HEADER + len)
            .context("gRPC frame shorter than its header announces")?
    } else {
        body.as_ref()
    };
    Ok(ExportLogsServiceRequest::decode(message)?)
}

/// The string value of a log record body, if it is one.
fn body_string(record: &opentelemetry_proto::tonic::logs::v1::LogRecord) -> Option<&str> {
    match record.body.as_ref()?.value.as_ref()? {
        any_value::Value::StringValue(v) => Some(v),
        _ => None,
    }
}

#[tokio::test]
async fn export_logs_over_grpc_and_http() -> Result<()> {
    for (protocol, path) in [("grpc", GRPC_LOGS_EXPORT), ("http/protobuf", "/v1/logs")] {
        let stub = Stub::start(None).await?;
        let endpoint = format!("http://127.0.0.1:{}", stub.addr.port());
        let output = run_child(&[
            ("OTEL_METRICS_EXPORTER", "none"),
            ("OTEL_LOGS_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", protocol),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
        ])
        .await?;
        assert_child_ok(&output)?;
        let seen = stub.requests();
        let child_err = String::from_utf8_lossy(&output.stderr);
        let request = seen
            .iter()
            .find(|r| r.path == path)
            .with_context(|| format!("no {path} in {seen:?}; child stderr:\n{child_err}"))?;
        let export = decode_logs(request)?;
        // The event the child logged last, delivered by the flush at shutdown. The target
        // becomes the name of the instrumentation scope of the record.
        let scope = export
            .resource_logs
            .iter()
            .flat_map(|r| &r.scope_logs)
            .find(|s| {
                s.scope
                    .as_ref()
                    .is_some_and(|scope| scope.name == CHILD_LOG_TARGET)
            })
            .with_context(|| format!("no scope named {CHILD_LOG_TARGET} in {export:?}"))?;
        let record = scope
            .log_records
            .iter()
            .find(|r| body_string(r) == Some("df test log event"))
            .context("no record with the child's message")?;
        // A tracing event carries no timestamp of its own, so the record has the time the
        // SDK observed it, not an event time.
        assert!(
            record.observed_time_unix_nano > 0,
            "no observed time on {record:?}"
        );
        assert_eq!(record.severity_text, "INFO", "{record:?}");
        let field = record
            .attributes
            .iter()
            .find(|kv| kv.key == "df_test_field")
            .context("no df_test_field attribute")?;
        assert_eq!(
            field.value.as_ref().and_then(|v| v.value.as_ref()),
            Some(&any_value::Value::StringValue("field-value".into())),
            "{field:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn logs_export_is_off_by_default() -> Result<()> {
    let stub = Stub::start(None).await?;
    let endpoint = format!("http://127.0.0.1:{}", stub.addr.port());
    // Metrics and traces are exported; no OTEL_LOGS_EXPORTER is set.
    let output = run_child(&[
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
    ])
    .await?;
    assert_child_ok(&output)?;
    let seen = paths(&stub);
    let child_err = String::from_utf8_lossy(&output.stderr);
    assert!(seen.iter().any(|p| p == "/v1/metrics"), "{seen:?}");
    assert!(seen.iter().any(|p| p == "/v1/traces"), "{seen:?}");
    assert!(
        !seen
            .iter()
            .any(|p| p == "/v1/logs" || p == GRPC_LOGS_EXPORT),
        "logs were exported without OTEL_LOGS_EXPORTER: {seen:?}; child stderr:\n{child_err}"
    );
    Ok(())
}

#[tokio::test]
async fn export_over_https_with_a_private_ca() -> Result<()> {
    let pki = TestPki::new().map_err(|e| anyhow::anyhow!("test PKI: {e}"))?;
    let stub = Stub::start(Some(server_tls(&pki)?)).await?;
    // The CA file the child trusts (`SSL_CERT_FILE`).
    let mut ca = tempfile::NamedTempFile::new()?;
    ca.write_all(pki.ca_pem.as_bytes())?;
    let endpoint = format!("https://localhost:{}", stub.addr.port());
    let output = run_child(&[
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
        (
            "SSL_CERT_FILE",
            ca.path().to_str().context("temp path is not UTF-8")?,
        ),
    ])
    .await?;
    assert_child_ok(&output)?;
    let seen = paths(&stub);
    let child_err = String::from_utf8_lossy(&output.stderr);
    assert!(
        seen.iter().any(|p| p == "/v1/metrics"),
        "{seen:?}; child stderr:\n{child_err}"
    );
    assert!(
        seen.iter().any(|p| p == "/v1/traces"),
        "{seen:?}; child stderr:\n{child_err}"
    );
    Ok(())
}

#[tokio::test]
async fn export_over_http() -> Result<()> {
    let stub = Stub::start(None).await?;
    let endpoint = format!("http://127.0.0.1:{}", stub.addr.port());
    let output = run_child(&[
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
        ("OTEL_EXPORTER_OTLP_HEADERS", "x-df-test=header-value"),
    ])
    .await?;
    assert_child_ok(&output)?;
    // Both signals are flushed by `Telemetry::shutdown` in the child, which exits right after.
    let seen = stub.requests();
    let child_err = String::from_utf8_lossy(&output.stderr);
    for path in ["/v1/metrics", "/v1/traces"] {
        let request = seen
            .iter()
            .find(|r| r.path == path)
            .with_context(|| format!("no {path} in {seen:?}; child stderr:\n{child_err}"))?;
        assert_eq!(request.content_type, "application/x-protobuf");
        assert_eq!(
            request
                .headers
                .get("x-df-test")
                .and_then(|v| v.to_str().ok()),
            Some("header-value")
        );
    }
    Ok(())
}

#[tokio::test]
async fn different_protocols_per_signal() -> Result<()> {
    let stub = Stub::start(None).await?;
    let endpoint = format!("http://127.0.0.1:{}", stub.addr.port());
    let output = run_child(&[
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
        ("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
    ])
    .await?;
    assert_child_ok(&output)?;
    let seen = paths(&stub);
    // Spans go over HTTP/1.1; metrics go over gRPC (HTTP/2) to the same endpoint, which the
    // stub serves as well: the request of the gRPC metrics service must arrive, and no metrics
    // request may go over HTTP.
    assert!(seen.iter().any(|p| p == "/v1/traces"), "{seen:?}");
    assert!(seen.iter().any(|p| p == GRPC_METRICS_EXPORT), "{seen:?}");
    assert!(!seen.iter().any(|p| p == "/v1/metrics"), "{seen:?}");
    Ok(())
}

#[tokio::test]
async fn an_untrusted_server_certificate_sends_nothing() -> Result<()> {
    // The stub presents a certificate of a CA the child does not trust.
    let trusted = TestPki::new().map_err(|e| anyhow::anyhow!("test PKI: {e}"))?;
    let rogue = TestPki::new().map_err(|e| anyhow::anyhow!("test PKI: {e}"))?;
    let stub = Stub::start(Some(server_tls(&rogue)?)).await?;
    let mut ca = tempfile::NamedTempFile::new()?;
    ca.write_all(trusted.ca_pem.as_bytes())?;
    let endpoint = format!("https://localhost:{}", stub.addr.port());
    let output = run_child(&[
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_TRACES_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
        (
            "SSL_CERT_FILE",
            ca.path().to_str().context("temp path is not UTF-8")?,
        ),
        // Milliseconds in opentelemetry-otlp 0.33. The handshake fails long before this bounds
        // anything; it only keeps a retry from stretching the test.
        ("OTEL_EXPORTER_OTLP_TIMEOUT", "2000"),
    ])
    .await?;
    // The export failure is logged in the child; the process ends normally.
    assert_child_ok(&output)?;
    let seen = stub.requests();
    let child_err = String::from_utf8_lossy(&output.stderr);
    // Nothing was sent: with the certificate check off, the handshake would succeed and a
    // request would arrive.
    assert!(seen.is_empty(), "{seen:?}");
    // The reason is the certificate check, not a timeout: the client aborted the handshake
    // with a fatal TLS alert, which the stub recorded (a timeout ends the connection with an
    // eof instead). With the trusted CA the same setup exports (the HTTPS test above).
    let failures = stub.tls_failures();
    assert!(
        failures.iter().any(|f| f.contains("fatal alert")),
        "no handshake aborted with a fatal TLS alert in {failures:?}; child stderr:\n{child_err}"
    );
    // The failure is logged in the child, as the scenario requires.
    assert!(
        child_err.contains("ExportError"),
        "no export failure in the child's stderr:\n{child_err}"
    );
    Ok(())
}

/// "Unreachable collector for logs": every event stays on the log output, the export failure is
/// logged there too, and the failure itself is not exported again — the child must not loop on
/// its own export errors and stretch the flush to the shutdown grace period (design D3).
#[tokio::test]
async fn an_unreachable_collector_for_logs_is_survived() -> Result<()> {
    for protocol in ["grpc", "http/protobuf"] {
        // A closed port: bind to find a free one, then release it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        drop(listener);
        let endpoint = format!("http://127.0.0.1:{port}");
        let started = std::time::Instant::now();
        let output = tokio::time::timeout(
            Duration::from_secs(60),
            run_child(&[
                ("OTEL_METRICS_EXPORTER", "none"),
                ("OTEL_LOGS_EXPORTER", "otlp"),
                ("OTEL_EXPORTER_OTLP_PROTOCOL", protocol),
                ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
                // Milliseconds in opentelemetry-otlp 0.33.
                ("OTEL_EXPORTER_OTLP_TIMEOUT", "1000"),
            ]),
        )
        .await
        .context("the child did not finish")??;
        assert_child_ok(&output)?;
        let elapsed = started.elapsed();
        // The child flushes with a grace period of 10s. Exporting the export's own failure
        // events would keep the flush busy until the grace period ends.
        assert!(
            elapsed < Duration::from_secs(8),
            "{protocol}: the child took {elapsed:?}, the export looped on its own failures"
        );
        let child_err = String::from_utf8_lossy(&output.stderr);
        // Every event is on the log output, and the export failure is logged there too.
        assert!(
            child_err.contains("df test log event"),
            "{protocol}: the event is missing from the child's log output:\n{child_err}"
        );
        // The SDK logs the failed export itself: the batch processor's ExportError event with
        // the protocol-specific message (opentelemetry-sdk/-otlp 0.33, verified by running the
        // child against a closed port).
        let export_error = match protocol {
            "grpc" => "TonicLogsClient export failed with gRPC code: Unavailable",
            _ => "HTTP export failed: network error",
        };
        assert!(
            child_err.contains("BatchLogProcessor.ExportError") && child_err.contains(export_error),
            "{protocol}: no export failure in the child's log output:\n{child_err}"
        );
    }
    Ok(())
}
