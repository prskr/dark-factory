//! Reading the events of an SSE response in tests.

use axum::body::Body;
use axum::http::Response;

/// One server-sent event.
#[derive(Debug)]
pub(crate) struct Frame {
    pub id: Option<String>,
    pub data: String,
}

/// The event in `raw` (lines up to the blank line); `None` without data, such as a keep-alive.
fn parse_frame(raw: &str) -> Option<Frame> {
    let mut id = None;
    let mut data: Option<String> = None;
    for line in raw.lines() {
        if let Some(value) = line.strip_prefix("id: ") {
            id = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("data: ") {
            match &mut data {
                Some(data) => {
                    data.push('\n');
                    data.push_str(value);
                }
                None => data = Some(value.to_string()),
            }
        }
    }
    data.map(|data| Frame { id, data })
}

/// Reads the events of an SSE response.
pub(crate) struct SseReader {
    body: axum::body::BodyDataStream,
    buf: String,
}

impl SseReader {
    pub(crate) fn new(response: Response<Body>) -> Self {
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        Self {
            body: response.into_body().into_data_stream(),
            buf: String::new(),
        }
    }

    /// The first complete event in the buffer, if any; keep-alives are skipped.
    fn take_frame(&mut self) -> Option<Frame> {
        while let Some(end) = self.buf.find("\n\n") {
            let raw: String = self.buf.drain(..end + 2).collect();
            if let Some(frame) = parse_frame(&raw) {
                return Some(frame);
            }
        }
        None
    }

    /// The next event; panics if none arrives within `timeout`.
    pub(crate) async fn next_within(&mut self, timeout: std::time::Duration) -> Frame {
        use futures::StreamExt;
        tokio::time::timeout(timeout, async {
            loop {
                if let Some(frame) = self.take_frame() {
                    return frame;
                }
                let chunk = self
                    .body
                    .next()
                    .await
                    .expect("stream ended")
                    .expect("body error");
                self.buf.push_str(&String::from_utf8_lossy(&chunk));
            }
        })
        .await
        .expect("timed out waiting for an event")
    }

    pub(crate) async fn next(&mut self) -> Frame {
        self.next_within(std::time::Duration::from_secs(5)).await
    }

    /// Whether the server ends the stream within `timeout`; events before the end are skipped.
    pub(crate) async fn ends_within(&mut self, timeout: std::time::Duration) -> bool {
        use futures::StreamExt;
        tokio::time::timeout(timeout, async { while self.body.next().await.is_some() {} })
            .await
            .is_ok()
    }
}
