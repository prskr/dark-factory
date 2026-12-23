//! A test sidecar for the end-to-end cluster (`--serve-sidecar`): an MCP server over Streamable
//! HTTP without sessions, answering with JSON, plus an optional plain TCP port that answers one
//! line. A `GET` answers [`HTTP_LINE`]. It runs from the test project image, so the sidecar tests
//! need no image of their own.
//!
//! Tools: `echo` returns its `text`, `sh` runs its `cmd` (with `arg` as `$0`) in the sidecar and
//! returns the output and exit code, `exit` ends the process after its answer.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::Notify;
use tokio::task::JoinSet;

/// The line the plain TCP port answers.
pub const TCP_LINE: &str = "sidecar tcp says hello";
/// The body of the answer to a `GET`.
pub const HTTP_LINE: &str = "sidecar http says hello";
/// Written to the log at every start: the log view has to show it as text.
pub const LOG_MARKUP: &str = "<script>alert(1)</script>";
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// Time the answer to `exit` gets to reach the client.
const EXIT_GRACE: Duration = Duration::from_millis(500);

/// Serves MCP on `address` and the line on `tcp` until the tool `exit` is called.
#[expect(clippy::print_stdout, reason = "the log of the test sidecar")]
pub async fn serve(address: &str, tcp: Option<&str>) -> Result<()> {
    let http = bind(address).await?;
    let mut connections = JoinSet::new();
    if let Some(tcp) = tcp {
        connections.spawn(serve_line(bind(tcp).await?));
    }
    println!("sidecar listening on {address}\n{LOG_MARKUP}");
    let exit = Arc::new(Notify::new());
    // As PID 1 of its container it has to handle SIGTERM itself, or the pod waits out its grace
    // period and holds its share of the sandbox quota.
    let mut terminate = signal(SignalKind::terminate()).context("handle SIGTERM")?;
    loop {
        tokio::select! {
            _ = terminate.recv() => return Ok(()),
            accepted = http.accept() => {
                let (stream, _peer) = accepted.context("accept")?;
                let exit = exit.clone();
                let service = service_fn(move |request| {
                    let exit = exit.clone();
                    async move { Ok::<_, Infallible>(answer(request, &exit).await) }
                });
                connections.spawn(async move {
                    // A probe connects and leaves: nothing to report.
                    let _closed = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEAD_TIMEOUT)
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
            () = exit.notified() => {
                tokio::time::sleep(EXIT_GRACE).await;
                anyhow::bail!("the tool `exit` was called");
            }
            Some(_finished) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

async fn bind(address: &str) -> Result<TcpListener> {
    TcpListener::bind(address)
        .await
        .with_context(|| format!("bind {address}"))
}

/// Answers every connection with [`TCP_LINE`], as an HTTP/0.9 answer too, so `curl` can read it.
async fn serve_line(listener: TcpListener) {
    while let Ok((mut stream, _peer)) = listener.accept().await {
        // The client may be gone already (a start probe).
        let _sent = stream.write_all(format!("{TCP_LINE}\n").as_bytes()).await;
        let _closed = stream.shutdown().await;
    }
}

async fn answer(request: Request<Incoming>, exit: &Notify) -> Response<Full<Bytes>> {
    if request.method() == Method::GET {
        return respond(StatusCode::OK, HTTP_LINE.into());
    }
    let Ok(body) = request.into_body().collect().await else {
        return respond(StatusCode::BAD_REQUEST, String::new());
    };
    let message: Value = serde_json::from_slice(&body.to_bytes()).unwrap_or(Value::Null);
    match reply(&message, exit).await {
        Some(value) => respond(StatusCode::OK, value.to_string()),
        None => respond(StatusCode::ACCEPTED, String::new()),
    }
}

/// The JSON-RPC answer to `message`, or `None` for a notification.
async fn reply(message: &Value, exit: &Notify) -> Option<Value> {
    let id = message.get("id")?.clone();
    let text = |name: &str| {
        message
            .pointer(&format!("/params/arguments/{name}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let result = match message.get("method").and_then(Value::as_str) {
        Some("initialize") => json!({
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "test-sidecar", "version": "1" },
        }),
        Some("tools/list") => json!({ "tools": (["echo", "sh", "exit"].map(|name| json!({
            "name": name,
            "inputSchema": { "type": "object" },
        }))) }),
        Some("tools/call") => {
            let answer = match message.pointer("/params/name").and_then(Value::as_str) {
                Some("echo") => format!("echo: {}", text("text")),
                Some("sh") => run(text("cmd"), text("arg")).await,
                Some("exit") => {
                    exit.notify_one();
                    "exiting".to_owned()
                }
                _ => "no such tool".to_owned(),
            };
            json!({ "content": [{ "type": "text", "text": answer }] })
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": "Method not found" },
            }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// The output of `sh -c <cmd> <arg>` and its exit code.
async fn run(cmd: &str, arg: &str) -> String {
    let output = tokio::process::Command::new("sh")
        .args(["-c", cmd, arg])
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(COMMAND_TIMEOUT, output).await {
        Ok(Ok(output)) => format!(
            "{}{}exit={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            output.status.code().unwrap_or(-1)
        ),
        Ok(Err(error)) => format!("sh: {error}"),
        Err(_) => "sh: timed out".to_owned(),
    }
}

fn respond(status: StatusCode, body: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_tools_echo_run_commands_and_ask_for_the_exit() {
        let exit = Notify::new();
        let call = |name: &str, arguments: Value| {
            json!({ "id": 1, "method": "tools/call",
                    "params": { "name": name, "arguments": arguments } })
        };
        let text = |reply: Option<Value>| {
            reply.unwrap()["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        };

        let echo = text(reply(&call("echo", json!({ "text": "hi" })), &exit).await);
        let shell = text(
            reply(
                &call("sh", json!({ "cmd": "echo \"$0\"; false", "arg": "a" })),
                &exit,
            )
            .await,
        );
        let exiting = text(reply(&call("exit", json!({})), &exit).await);

        assert_eq!(echo, "echo: hi");
        assert_eq!(shell, "a\nexit=1");
        assert_eq!(exiting, "exiting");
        tokio::time::timeout(Duration::from_secs(1), exit.notified())
            .await
            .expect("the exit was asked for");
        assert!(
            reply(&json!({ "method": "notifications/initialized" }), &exit)
                .await
                .is_none()
        );
    }
}
