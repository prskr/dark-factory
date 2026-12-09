//! A fake Anthropic upstream for the end-to-end cluster (`--serve-fake-anthropic`): answers
//! `POST /v1/messages` with a canned server-sent-events stream including usage when the request
//! has `stream: true`, and otherwise (also `POST /v1/chat/completions` and `/v1/responses`, the
//! minion's calls) with a JSON body of the same text and usage. `401` when the request does not
//! carry the key the gateway is supposed to inject. A request for a model named `slow-…` is
//! held until the next such request arrives (a test that needs a pending call).

use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The text of the canned answer.
pub const ANSWER: &str = "Hello from the fake upstream.";

const MAX_HEAD_BYTES: usize = 64 * 1024;

/// Serves on `address` until the process ends. Requests need `x-api-key: <expected_key>`.
pub async fn serve(address: &str, expected_key: String) -> Result<()> {
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("bind {address}"))?;
    serve_on(listener, expected_key).await
}

/// Serves on an already bound `listener`; connections wait in its backlog until they are accepted.
async fn serve_on(listener: TcpListener, expected_key: String) -> Result<()> {
    serve_with(listener, expected_key, Arc::new(SlowGate::default())).await
}

/// [`serve_on`] with the gate of the slow models, which a test can look at.
async fn serve_with(
    listener: TcpListener,
    expected_key: String,
    gate: Arc<SlowGate>,
) -> Result<()> {
    loop {
        let (stream, _peer) = listener.accept().await.context("accept")?;
        let key = expected_key.clone();
        let gate = Arc::clone(&gate);
        tokio::spawn(async move {
            if let Err(error) = answer(stream, &key, &gate).await {
                tracing_free_log(&error);
            }
        });
    }
}

#[expect(clippy::print_stderr, reason = "the fake upstream has no logger")]
fn tracing_free_log(error: &anyhow::Error) {
    eprintln!("fake upstream: {error:#}");
}

async fn answer(mut stream: TcpStream, expected_key: &str, gate: &SlowGate) -> Result<()> {
    let (head, mut body) = read_head(&mut stream).await?;
    let lower = head.to_ascii_lowercase();
    let length = lower
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    // The gateway drops `Content-Length` and forwards a run's body chunked.
    let chunked = lower
        .lines()
        .any(|line| line == "transfer-encoding: chunked");
    while if chunked {
        !body.ends_with(b"0\r\n\r\n")
    } else {
        body.len() < length
    } {
        let mut buffer = [0_u8; 4096];
        let read = stream.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(buffer.get(..read).unwrap_or_default());
    }
    if chunked {
        body = dechunk(&body);
    }
    let key_ok = lower
        .lines()
        .any(|line| line == format!("x-api-key: {}", expected_key.to_ascii_lowercase()));
    let path = head
        .strip_prefix("POST ")
        .and_then(|rest| rest.split(' ').next())
        .unwrap_or_default();
    if is_slow(&body) {
        gate.pass().await;
    }
    let response = if !matches!(
        path,
        "/v1/messages" | "/v1/chat/completions" | "/v1/responses"
    ) {
        plain("404 Not Found", "{}")
    } else if !key_ok {
        plain(
            "401 Unauthorized",
            r#"{"type":"error","error":{"type":"authentication_error"}}"#,
        )
    } else if path == "/v1/messages" && streams(&body) {
        events()
    } else {
        plain("200 OK", &json_answer(path))
    };
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await.ok();
    Ok(())
}

/// The request head and the body bytes read with it.
async fn read_head(stream: &mut TcpStream) -> Result<(String, Vec<u8>)> {
    let mut received = Vec::new();
    loop {
        let mut buffer = [0_u8; 4096];
        let read = stream.read(&mut buffer).await?;
        anyhow::ensure!(read > 0, "connection closed before the request head");
        received.extend_from_slice(buffer.get(..read).unwrap_or_default());
        if let Some(end) = received.windows(4).position(|window| window == b"\r\n\r\n") {
            let head =
                String::from_utf8_lossy(received.get(..end).unwrap_or_default()).into_owned();
            let body = received.get(end + 4..).unwrap_or_default().to_vec();
            return Ok((head, body));
        }
        anyhow::ensure!(received.len() < MAX_HEAD_BYTES, "request head too large");
    }
}

/// The data of a chunked body: each chunk is `<hex size>\r\n<data>\r\n`, the last has size 0.
fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    while let Some(line_end) = raw.windows(2).position(|window| window == b"\r\n") {
        let size = std::str::from_utf8(raw.get(..line_end).unwrap_or_default())
            .ok()
            .and_then(|hex| usize::from_str_radix(hex.trim(), 16).ok())
            .unwrap_or(0);
        let start = line_end + 2;
        match raw.get(start..start + size) {
            Some(chunk) if size > 0 => data.extend_from_slice(chunk),
            _ => break,
        }
        raw = raw.get(start + size + 2..).unwrap_or_default();
    }
    data
}

fn plain(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A request for a model whose name starts with this is held until the next such request arrives
/// (see [`SlowGate`]): a test that needs a call that is still pending selects such a model, and
/// releases it with a second call.
pub const SLOW_MODEL_PREFIX: &str = "slow-";
/// A held request is answered after this at the latest, so a test that never releases it does not
/// leave it hanging.
const SLOW_HOLD_MAX: std::time::Duration = std::time::Duration::from_secs(120);

/// Holds the first request for a slow model until a second one arrives, which releases the held
/// ones and is answered at once.
#[derive(Default)]
struct SlowGate {
    held: std::sync::Mutex<usize>,
    release: tokio::sync::Notify,
    /// How often a request released the held ones (a test looks at it).
    #[cfg(test)]
    releases: std::sync::atomic::AtomicUsize,
}

impl SlowGate {
    #[cfg(test)]
    fn release_count(&self) -> usize {
        self.releases.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many requests are held right now.
    #[cfg(test)]
    fn held_count(&self) -> usize {
        *self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    async fn pass(&self) {
        let released = self.release.notified();
        tokio::pin!(released);
        // Registered before the count changes, so a release in between is not missed.
        released.as_mut().enable();
        let hold = {
            let mut held = self
                .held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *held > 0 {
                #[cfg(test)]
                self.releases
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.release.notify_waiters();
                false
            } else {
                *held += 1;
                true
            }
        };
        if hold {
            tokio::time::timeout(SLOW_HOLD_MAX, released).await.ok();
            *self
                .held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) -= 1;
        }
    }
}

/// Whether the request body names a slow model.
fn is_slow(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json.get("model")?.as_str().map(str::to_owned))
        .is_some_and(|model| model.starts_with(SLOW_MODEL_PREFIX))
}

/// Whether the JSON request body asks for a server-sent-events answer.
fn streams(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json.get("stream")?.as_bool())
        .unwrap_or(false)
}

/// The answer of a request that does not stream: the text and usage of [`events`] in the body
/// of the wire API of `path`.
fn json_answer(path: &str) -> String {
    let body = match path {
        "/v1/chat/completions" => serde_json::json!({
            "model": "fake-model",
            "choices": [{"message": {"role": "assistant", "content": ANSWER}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 7},
        }),
        "/v1/responses" => serde_json::json!({
            "model": "fake-model",
            "status": "completed",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": ANSWER}]}],
            "usage": {"input_tokens": 12, "output_tokens": 7},
        }),
        _ => serde_json::json!({
            "model": "fake-model",
            "content": [{"type": "text", "text": ANSWER}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 12, "output_tokens": 7},
        }),
    };
    body.to_string()
}

fn events() -> String {
    let body = format!(
        concat!(
            "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"model\":\"fake-model\",",
            "\"usage\":{{\"input_tokens\":12,\"output_tokens\":1}}}}}}\n\n",
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"delta\":{{\"type\":\"text_delta\",\"text\":\"{}\"}}}}\n\n",
            "event: message_delta\ndata: {{\"type\":\"message_delta\",\"usage\":{{\"output_tokens\":7}}}}\n\n",
            "event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n",
        ),
        ANSWER
    );
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n{body}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn request(address: &str, key: &str, path: &str) -> String {
        request_with(address, key, path, r#"{"stream":true}"#).await
    }

    async fn request_with(address: &str, key: &str, path: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let request = format!(
            "POST {path} HTTP/1.1\r\nhost: x\r\nx-api-key: {key}\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    }

    #[tokio::test]
    async fn a_request_for_a_slow_model_waits_until_the_next_slow_request_arrives() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let gate = Arc::new(SlowGate::default());
        let server = tokio::spawn(serve_with(listener, "secret".into(), Arc::clone(&gate)));
        let body = format!(r#"{{"model":"{SLOW_MODEL_PREFIX}e2e"}}"#);
        let bound = std::time::Duration::from_secs(10);

        let first = tokio::spawn({
            let (address, body) = (address.clone(), body.clone());
            async move { request_with(&address, "secret", "/v1/messages", &body).await }
        });
        // The gate counts the held request: the quick and the second request are sent only
        // once the first one is held, however slow the runner is.
        tokio::time::timeout(bound, async {
            while gate.held_count() != 1 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the first slow request is held");
        let quick = request_with(&address, "secret", "/v1/messages", r#"{"model":"m"}"#).await;
        // Counted where the gate releases, so a late answer of the held task cannot hide it.
        let releases_after_quick = gate.release_count();
        let held_after_quick = (gate.held_count(), first.is_finished());
        let second = request_with(&address, "secret", "/v1/messages", &body).await;
        let releases_after_second = gate.release_count();
        let first = tokio::time::timeout(bound, first).await;

        assert!(quick.starts_with("HTTP/1.1 200"), "{quick}");
        assert_eq!(
            (releases_after_quick, held_after_quick),
            (0, (1, false)),
            "a request for another model does not release it"
        );
        assert_eq!(releases_after_second, 1, "the second slow request releases");
        assert!(second.starts_with("HTTP/1.1 200"), "{second}");
        assert!(first.unwrap().unwrap().starts_with("HTTP/1.1 200"));
        server.abort();
    }

    #[tokio::test]
    async fn answers_json_with_the_same_text_and_usage_when_the_request_does_not_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(serve_on(listener, "secret".into()));

        for (path, text_at) in [
            ("/v1/messages", "/content/0/text"),
            ("/v1/chat/completions", "/choices/0/message/content"),
            ("/v1/responses", "/output/0/content/0/text"),
        ] {
            let response = request_with(&address, "secret", path, r#"{"model":"m"}"#).await;

            assert!(response.starts_with("HTTP/1.1 200"), "{path}: {response}");
            assert!(
                response.contains("content-type: application/json"),
                "{path}"
            );
            let json: serde_json::Value =
                serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(json.pointer(text_at).and_then(|t| t.as_str()), Some(ANSWER));
            let (input, output) = [
                ("/usage/input_tokens", "/usage/output_tokens"),
                ("/usage/prompt_tokens", "/usage/completion_tokens"),
            ]
            .into_iter()
            .find_map(|(i, o)| Some((json.pointer(i)?.as_u64()?, json.pointer(o)?.as_u64()?)))
            .unwrap();
            assert_eq!((input, output), (12, 7), "{path}");
        }
        let streamed = request_with(&address, "secret", "/v1/messages", r#"{"stream":true}"#).await;
        assert!(streamed.contains("text/event-stream"), "{streamed}");
        server.abort();
    }

    #[tokio::test]
    async fn answers_the_canned_stream_only_for_the_expected_key() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(serve_on(listener, "secret".into()));

        let good = request(&address, "secret", "/v1/messages").await;
        let wrong_key = request(&address, "df-placeholder", "/v1/messages").await;
        let other_path = request(&address, "secret", "/v1/other").await;

        assert!(
            good.starts_with("HTTP/1.1 200") && good.contains(ANSWER),
            "{good}"
        );
        assert!(wrong_key.starts_with("HTTP/1.1 401"), "{wrong_key}");
        assert!(other_path.starts_with("HTTP/1.1 404"), "{other_path}");
        server.abort();
    }

    #[tokio::test]
    async fn a_chunked_streaming_request_as_the_gateway_forwards_it_gets_the_event_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(serve_on(listener, "secret".into()));
        let (first, second) = (r#"{"model":"m","#, r#""stream":true}"#);
        let mut stream = TcpStream::connect(&address).await.unwrap();
        let request = format!(
            "POST /v1/messages HTTP/1.1\r\nhost: x\r\nx-api-key: secret\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{first}\r\n{:x}\r\n{second}\r\n0\r\n\r\n",
            first.len(),
            second.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();

        assert!(response.contains("text/event-stream"), "{response}");
        server.abort();
    }
}
