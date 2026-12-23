//! `factory-agent mcp-relay`: a transport bridge between a harness's stdio MCP client and a
//! Streamable HTTP MCP endpoint: the gateway's (iter4-mcp-gateway design D8) or a sidecar's on
//! loopback (sidecar-services design D5).
//!
//! Each JSON-RPC line from stdin becomes one `POST` to the endpoint, each message of the answer
//! (one JSON body or an event stream) one compact line on stdout. The relay is no MCP server: it
//! reads only what the transport needs (the session header, the protocol version of
//! `initialize`, the request id). When the endpoint has lost the session, it opens a new one with
//! the harness's own `initialize`. It connects directly (never through the egress proxy), trusts
//! only the instance CA, speaks plain HTTP only to loopback, sends no credential and opens no
//! listening socket.

mod events;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::Context as _;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{ACCEPT, CONTENT_TYPE, HOST};
use hyper::{HeaderMap, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use rustls::RootCertStore;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_rustls::TlsConnector;

use events::EventParser;

/// Time to connect and complete the TLS handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Time one request may take end to end; the gateway's own call limit is 120 s.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
/// Time requests in flight get to finish after stdin ended.
const EOF_GRACE: Duration = Duration::from_secs(2);
/// JSON-RPC: server error, the code of every error the relay answers with.
const RELAY_ERROR: i64 = -32000;

/// The endpoint and how to reach it.
pub struct Relay {
    url: String,
    host: String,
    port: u16,
    target: String,
    authority: String,
    /// `None`: plain HTTP to loopback.
    tls: Option<TlsConnector>,
    session: Mutex<Session>,
    /// Held while a lost session is replaced, so the others wait for the new one.
    renewal: tokio::sync::Mutex<()>,
}

/// The session with the endpoint and what it takes to open a new one.
#[derive(Debug, Default)]
struct Session {
    id: Option<String>,
    protocol: Option<String>,
    /// The harness's `initialize` request.
    initialize: Option<String>,
    /// The harness's `notifications/initialized`.
    initialized: Option<String>,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Stream for S {}

/// A response whose body is still being read; the connection lives as long as this does.
struct Answer {
    response: Response<Incoming>,
    _driver: AbortOnDrop,
}

impl Relay {
    /// Parses `url` and, for `https`, reads the CA at `ca_path`. Plain `http` is accepted only
    /// for a loopback host, and then takes no CA.
    pub fn new(url: &str, ca_path: Option<&Path>) -> anyhow::Result<Self> {
        let uri: Uri = url
            .parse()
            .with_context(|| format!("invalid endpoint URL {url}"))?;
        let host = uri
            .host()
            .with_context(|| format!("the endpoint URL {url} has no host"))?
            .trim_matches(['[', ']'])
            .to_owned();
        let (tls, default_port) = match uri.scheme_str() {
            Some("https") => {
                let ca = ca_path.with_context(|| format!("--ca is required for {url}"))?;
                (Some(tls_connector(ca)?), 443)
            }
            Some("http") => {
                anyhow::ensure!(
                    matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1"),
                    "the endpoint URL {url} must be https: plain http is only for loopback"
                );
                anyhow::ensure!(ca_path.is_none(), "--ca does not apply to {url}");
                (None, 80)
            }
            _ => anyhow::bail!("the endpoint URL {url} must be https"),
        };
        Ok(Self {
            url: url.to_owned(),
            host,
            port: uri.port_u16().unwrap_or(default_port),
            target: uri
                .path_and_query()
                .map_or_else(|| "/".into(), ToString::to_string),
            authority: uri.authority().map_or_default(ToString::to_string),
            tls,
            session: Mutex::new(Session::default()),
            renewal: tokio::sync::Mutex::new(()),
        })
    }

    /// Forwards the lines of `input` and writes the answers to `output` until `input` ends.
    /// Requests run concurrently; one writer keeps the lines apart.
    pub async fn run<R, W>(self: Arc<Self>, input: R, output: W) -> anyhow::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (lines, mut written) = mpsc::unbounded_channel::<String>();
        let writer = tokio::spawn(async move {
            let mut output = output;
            while let Some(line) = written.recv().await {
                let mut line = line.into_bytes();
                line.push(b'\n');
                if output.write_all(&line).await.is_err() || output.flush().await.is_err() {
                    return;
                }
            }
        });
        let mut tasks = JoinSet::new();
        let mut input = input.lines();
        // A read error ends the loop like EOF, so the writer and the tasks are wound down below.
        let read = loop {
            let line = match input.next_line().await {
                Ok(Some(line)) => line,
                Ok(None) => break Ok(()),
                Err(error) => break Err(error).context("cannot read stdin"),
            };
            if line.trim().is_empty() {
                continue;
            }
            let (relay, lines) = (self.clone(), lines.clone());
            tasks.spawn(async move { relay.forward(&line, &lines).await });
        };
        // The harness is gone: calls in flight have no reader any more. Short ones, such as a
        // notification being delivered, get a moment to finish; the rest ends.
        let _finished = tokio::time::timeout(EOF_GRACE, async {
            while tasks.join_next().await.is_some() {}
        })
        .await;
        tasks.abort_all();
        drop(lines);
        writer.await.ok();
        read
    }

    /// Posts one message and sends the lines of its answer to `lines`: what the endpoint said,
    /// or an error for the request id. A notification gets no line.
    async fn forward(&self, line: &str, lines: &mpsc::UnboundedSender<String>) {
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(error) => {
                log(&format!("ignoring a line that is not JSON: {error}"));
                return;
            }
        };
        let id = message
            .get("id")
            .filter(|_| message.get("method").is_some());
        let post = self.post(line, &message, id, lines);
        let failure = match tokio::time::timeout(REQUEST_TIMEOUT, post).await {
            Ok(Ok(())) => return,
            Ok(Err(error)) => error,
            Err(_elapsed) => format!("endpoint {} did not answer in time", self.url),
        };
        if let Some(id) = id {
            let error = json!({ "code": RELAY_ERROR, "message": failure });
            let answer = json!({ "jsonrpc": "2.0", "id": id, "error": error });
            // The writer ended only if stdout is gone; nothing is left to tell.
            lines.send(answer.to_string()).ok();
        } else {
            log(&format!("notification not delivered: {failure}"));
        }
    }

    async fn post(
        &self,
        line: &str,
        message: &Value,
        id: Option<&Value>,
        lines: &mpsc::UnboundedSender<String>,
    ) -> Result<(), String> {
        let method = message.get("method").and_then(Value::as_str);
        if method == Some("notifications/initialized") {
            self.session()?.initialized = Some(line.to_owned());
        }
        let (session, protocol) = self.session_headers()?;
        let mut answer = self
            .send(line, session.as_deref(), protocol.as_deref())
            .await?;
        if answer.response.status() == StatusCode::NOT_FOUND
            && let Some(stale) = session
        {
            self.renew(&stale).await?;
            let (session, protocol) = self.session_headers()?;
            answer = self
                .send(line, session.as_deref(), protocol.as_deref())
                .await?;
        }
        self.check_status(&answer)?;
        let headers = answer.response.headers().clone();
        self.read_answer(answer, id, |message| {
            if method == Some("initialize") && is_response(message, id) {
                self.remember(line, &headers, message);
            }
            if id.is_some() {
                lines.send(message.to_string()).ok();
            }
        })
        .await
    }

    /// Replaces the session `stale`, which the endpoint no longer knows, with a new one, unless
    /// another request did so meanwhile.
    async fn renew(&self, stale: &str) -> Result<(), String> {
        // Held across the renewal on purpose: requests that lost the same session wait for one
        // renewal, each at most `REQUEST_TIMEOUT` (`forward`).
        let _renewing = self.renewal.lock().await;
        let (initialize, initialized) = {
            let session = self.session()?;
            if session.id.as_deref() != Some(stale) {
                return Ok(());
            }
            (session.initialize.clone(), session.initialized.clone())
        };
        let lost = || format!("endpoint {} lost the session", self.url);
        let initialize = initialize.ok_or_else(lost)?;
        let id = serde_json::from_str::<Value>(&initialize)
            .ok()
            .and_then(|message| message.get("id").cloned());
        let answer = self.send(&initialize, None, None).await?;
        self.check_status(&answer)?;
        let headers = answer.response.headers().clone();
        let mut accepted = None;
        // The harness already has its answer to `initialize`: this one is not passed on.
        self.read_answer(answer, id.as_ref(), |message| {
            if is_response(message, id.as_ref()) && message.get("error").is_none() {
                accepted = Some(message.clone());
            }
        })
        .await?;
        let accepted = accepted.ok_or_else(lost)?;
        let (session_id, protocol) = (session_id(&headers), protocol_version(&accepted));
        if let Some(initialized) = initialized {
            let answer = self
                .send(&initialized, session_id.as_deref(), protocol.as_deref())
                .await?;
            self.check_status(&answer)?;
        }
        // Only now: the waiting requests find a session that is ready.
        let mut session = self.session()?;
        session.id = session_id;
        session.protocol = protocol;
        Ok(())
    }

    fn session(&self) -> Result<MutexGuard<'_, Session>, String> {
        self.session
            .lock()
            .map_err(|_poisoned| "relay state unavailable".to_owned())
    }

    fn session_headers(&self) -> Result<(Option<String>, Option<String>), String> {
        let session = self.session()?;
        Ok((session.id.clone(), session.protocol.clone()))
    }

    /// Keeps what the next requests and a new session need from an `initialize` exchange.
    fn remember(&self, initialize: &str, headers: &HeaderMap, answer: &Value) {
        let Ok(mut session) = self.session() else {
            return;
        };
        session.id = session_id(headers);
        session.protocol = protocol_version(answer);
        session.initialize = Some(initialize.to_owned());
    }

    async fn send(
        &self,
        line: &str,
        session: Option<&str>,
        protocol: Option<&str>,
    ) -> Result<Answer, String> {
        let stream = tokio::time::timeout(CONNECT_TIMEOUT, self.connect())
            .await
            .map_err(|_elapsed| self.unreachable(&"connect timed out"))??;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|error| self.unreachable(&error))?;
        let driver = AbortOnDrop(tokio::spawn(async move {
            connection.await.ok();
        }));
        let mut request = Request::builder()
            .method("POST")
            .uri(&self.target)
            .header(HOST, &self.authority)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream");
        if let Some(session) = session {
            request = request.header("mcp-session-id", session);
        }
        if let Some(protocol) = protocol {
            request = request.header("mcp-protocol-version", protocol);
        }
        let request = request
            .body(Full::new(Bytes::from(line.to_owned())))
            .map_err(|error| format!("invalid request: {error}"))?;
        let response = sender
            .send_request(request)
            .await
            .map_err(|error| self.unreachable(&error))?;
        Ok(Answer {
            response,
            _driver: driver,
        })
    }

    fn check_status(&self, answer: &Answer) -> Result<(), String> {
        let status = answer.response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(format!(
                "endpoint {} answered HTTP {}",
                self.url,
                status.as_u16()
            ))
        }
    }

    /// Passes on each JSON-RPC message of the answer: the one of a JSON body, or those of an
    /// event stream up to the response to `id`.
    async fn read_answer(
        &self,
        answer: Answer,
        id: Option<&Value>,
        mut pass: impl FnMut(&Value),
    ) -> Result<(), String> {
        let Answer { response, _driver } = answer;
        let is_stream = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"));
        let interrupted =
            |error: hyper::Error| format!("endpoint {} answer interrupted: {error}", self.url);
        let parse = |bytes: &[u8]| {
            serde_json::from_slice::<Value>(bytes).map_err(|_error| {
                format!(
                    "endpoint {} answered with something that is not JSON",
                    self.url
                )
            })
        };
        let mut body = response.into_body();
        if !is_stream {
            let body = body.collect().await.map_err(interrupted)?.to_bytes();
            if !body.iter().all(u8::is_ascii_whitespace) {
                pass(&parse(&body)?);
            }
            return Ok(());
        }
        let mut events = EventParser::default();
        while let Some(frame) = body.frame().await {
            let Ok(chunk) = frame.map_err(interrupted)?.into_data() else {
                continue;
            };
            for data in events.push(&chunk) {
                let message = parse(data.as_bytes())?;
                pass(&message);
                if is_response(&message, id) {
                    return Ok(());
                }
            }
        }
        if id.is_some() {
            return Err(format!(
                "endpoint {} ended its event stream without the response",
                self.url
            ));
        }
        Ok(())
    }

    async fn connect(&self) -> Result<Box<dyn Stream>, String> {
        let tcp = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(|error| self.unreachable(&error))?;
        let Some(tls) = &self.tls else {
            return Ok(Box::new(tcp));
        };
        let name =
            ServerName::try_from(self.host.clone()).map_err(|error| self.unreachable(&error))?;
        let stream = tls
            .connect(name, tcp)
            .await
            .map_err(|error| self.unreachable(&error))?;
        Ok(Box::new(stream))
    }

    fn unreachable(&self, cause: &dyn std::fmt::Display) -> String {
        format!("endpoint {} unreachable: {cause}", self.url)
    }
}

/// A TLS connector that trusts only the CA in `ca_path`.
fn tls_connector(ca_path: &Path) -> anyhow::Result<TlsConnector> {
    let pem = std::fs::read(ca_path)
        .with_context(|| format!("cannot read the CA file {}", ca_path.display()))?;
    let mut roots = RootCertStore::empty();
    let mut added = 0;
    for cert in CertificateDer::pem_slice_iter(&pem) {
        let cert = cert.with_context(|| format!("invalid CA file {}", ca_path.display()))?;
        roots.add(cert).context("invalid CA certificate")?;
        added += 1;
    }
    anyhow::ensure!(
        added > 0,
        "no certificate in the CA file {}",
        ca_path.display()
    );
    #[expect(
        deprecated,
        reason = "ring has no post-quantum algorithms; ring is kept on purpose"
    )]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Whether `message` is the response to the request `id`.
fn is_response(message: &Value, id: Option<&Value>) -> bool {
    id.is_some() && message.get("method").is_none() && message.get("id") == id
}

fn session_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

fn protocol_version(initialize_answer: &Value) -> Option<String> {
    initialize_answer
        .pointer("/result/protocolVersion")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[expect(clippy::print_stderr, reason = "the relay reports problems on stderr")]
fn log(message: &str) {
    eprintln!("mcp-relay: {message}");
}

/// Owns a spawned task: dropping the guard aborts it, on every path out of the function that
/// holds it, including a cancelled future.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs the relay on stdin and stdout.
pub async fn run(url: &str, ca_path: Option<&Path>) -> anyhow::Result<()> {
    let relay = Arc::new(Relay::new(url, ca_path)?);
    relay
        .run(
            tokio::io::BufReader::new(tokio::io::stdin()),
            tokio::io::stdout(),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Signals when it is dropped.
    struct SignalOnDrop(Option<tokio::sync::oneshot::Sender<()>>);

    impl Drop for SignalOnDrop {
        fn drop(&mut self) {
            if let Some(sender) = self.0.take() {
                sender.send(()).ok();
            }
        }
    }

    #[tokio::test]
    async fn dropping_the_guard_aborts_the_task() {
        let (sender, dropped) = tokio::sync::oneshot::channel();
        let held = SignalOnDrop(Some(sender));
        let task = tokio::spawn(async move {
            let _held = held;
            std::future::pending::<()>().await;
        });

        drop(AbortOnDrop(task));

        tokio::time::timeout(Duration::from_secs(10), dropped)
            .await
            .expect("the task was not aborted")
            .expect("the signal was lost");
    }
}
