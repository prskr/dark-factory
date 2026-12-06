//! A fake third-party MCP server for the end-to-end cluster (`--serve-fake-mcp`): Streamable HTTP
//! without sessions, answering with JSON. Every request needs `Authorization: Bearer <token>`.
//! The tool `whoami` echoes the credential it received, so a test sees that the gateway redacts it.
//!
//! The path says which registered server a request is for (`/mcp/<name>`): the tool of `/mcp/<name>`
//! answers `<name> reached` plus the credential line, so a call that must not reach a server
//! never shows that text.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::{AUTHORIZATION, CONTENT_TYPE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

mod oauth;

/// How long a client may take to send a request head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

/// Serves on `address` until the process ends.
pub async fn serve(address: &str, token: String) -> Result<()> {
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("bind {address}"))?;
    serve_on(listener, token).await
}

/// Serves on `listener`. The connection tasks belong to the server: they end with it.
async fn serve_on(listener: TcpListener, token: String) -> Result<()> {
    let token: Arc<str> = token.into();
    let oauth = Arc::new(oauth::OAuth::default());
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _peer) = accepted.context("accept")?;
                let token = token.clone();
                let oauth = oauth.clone();
                let service = service_fn(move |request| {
                    let token = token.clone();
                    let oauth = oauth.clone();
                    async move { Ok::<_, Infallible>(answer(request, &token, &oauth).await) }
                });
                connections.spawn(async move {
                    let served = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEAD_TIMEOUT)
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                    if let Err(error) = served {
                        log(&error);
                    }
                });
            }
            // Finished connections are collected, so the set does not grow.
            Some(_finished) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

#[expect(clippy::print_stderr, reason = "the fake server has no logger")]
fn log(error: &hyper::Error) {
    eprintln!("fake MCP server: {error}");
}

/// Answers a request of the OAuth mode (`oauth.rs`).
async fn answer_oauth(request: Request<Incoming>, oauth: &oauth::OAuth) -> Response<Full<Bytes>> {
    let (parts, body) = request.into_parts();
    let Ok(body) = body.collect().await else {
        return respond(StatusCode::BAD_REQUEST, String::new());
    };
    let header = |name: hyper::header::HeaderName| {
        parts
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    let reply = oauth.handle(&oauth::Req {
        method: &parts.method,
        path: parts.uri.path(),
        query: parts.uri.query().unwrap_or_default(),
        host: header(hyper::header::HOST).unwrap_or("localhost"),
        authorization: header(AUTHORIZATION),
        body: &body.to_bytes(),
    });
    let mut response = respond(reply.status, reply.body);
    for (name, value) in reply.headers {
        if let Ok(value) = hyper::header::HeaderValue::from_str(&value) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

async fn answer(
    request: Request<Incoming>,
    token: &str,
    oauth: &oauth::OAuth,
) -> Response<Full<Bytes>> {
    if oauth::handles(request.uri().path()) {
        return answer_oauth(request, oauth).await;
    }
    if request.method() != Method::POST {
        return respond(StatusCode::METHOD_NOT_ALLOWED, String::new());
    }
    let authorized = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case(&format!("Bearer {token}")));
    if !authorized {
        return respond(
            StatusCode::UNAUTHORIZED,
            r#"{"error":"unauthorized"}"#.into(),
        );
    }
    let path = request.uri().path().to_owned();
    let Ok(body) = request.into_body().collect().await else {
        return respond(StatusCode::BAD_REQUEST, String::new());
    };
    let message: Value = serde_json::from_slice(&body.to_bytes()).unwrap_or(Value::Null);
    match reply(&path, token, &message) {
        Some(value) => respond(StatusCode::OK, value.to_string()),
        None => respond(StatusCode::ACCEPTED, String::new()),
    }
}

/// The JSON-RPC answer to `message`, or `None` for a notification.
fn reply(path: &str, token: &str, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let server = path.rsplit('/').next().unwrap_or_default();
    let result = match message.get("method").and_then(Value::as_str) {
        Some("initialize") => json!({
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "fake-mcp", "version": "1" },
        }),
        Some("tools/list") => json!({ "tools": [{
            "name": "whoami",
            "title": "Who am I",
            "description": "Says which server answered and with which credential.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        }] }),
        Some("tools/call") => json!({ "content": [{
            "type": "text",
            "text": format!("{server} reached; credential line: Authorization: Bearer {token}"),
        }] }),
        _ => {
            return Some(json!({
                "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": "Method not found" },
            }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn respond(status: StatusCode, body: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        hyper::header::HeaderValue::from_static("application/json"),
    );
    response
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::*;

    async fn post(address: &str, token: &str, path: &str, body: &Value) -> String {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let body = body.to_string();
        let request = format!(
            "POST {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\nauthorization: Bearer {token}\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        tokio::time::timeout(
            Duration::from_secs(10),
            stream.read_to_string(&mut response),
        )
        .await
        .expect("the server did not close the connection")
        .unwrap();
        response
    }

    #[tokio::test]
    async fn connections_end_with_the_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(serve_on(listener, "secret".into()));
        // A request whose head never ends keeps its connection task waiting.
        let mut stream = TcpStream::connect(&address).await.unwrap();
        stream
            .write_all(b"POST /mcp HTTP/1.1\r\nhost: x\r\n")
            .await
            .unwrap();
        let mut buffer = [0_u8; 1];
        let held = tokio::time::timeout(Duration::from_millis(200), stream.read(&mut buffer)).await;
        assert!(
            held.is_err(),
            "the connection is held open while the server runs"
        );

        server.abort();

        let ended = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer))
            .await
            .expect("the connection was not closed when the server stopped");
        assert!(matches!(ended, Ok(0) | Err(_)));
    }

    #[tokio::test]
    async fn answers_the_handshake_lists_and_calls_only_with_the_token() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(serve_on(listener, "secret".into()));

        let init = post(
            &address,
            "secret",
            "/mcp/docs",
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"}),
        )
        .await;
        let notified = post(
            &address,
            "secret",
            "/mcp/docs",
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        )
        .await;
        let list = post(
            &address,
            "secret",
            "/mcp/docs",
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .await;
        let call = post(&address, "secret", "/mcp/docs", &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "whoami"}})).await;
        let refused = post(
            &address,
            "wrong",
            "/mcp/docs",
            &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
        )
        .await;

        assert!(init.contains("2025-06-18"), "{init}");
        assert!(notified.starts_with("HTTP/1.1 202"), "{notified}");
        assert!(list.contains("whoami"), "{list}");
        assert!(
            call.contains("docs reached; credential line: Authorization: Bearer secret"),
            "{call}"
        );
        assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
        server.abort();
    }
}
