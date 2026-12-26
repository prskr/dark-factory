//! The `http.request` span of the HTTP listeners and the `http.response.body` span of the
//! streamed response body (`specs/telemetry/spec.md`, "Span coverage").

use std::pin::Pin;
use std::task::{Context, Poll};

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;

/// Middleware that wraps every request in an `http.request` span (method, route, status). The
/// route is the matched pattern, so neither paths nor query strings reach the span.
///
/// The span ends when the handler returns the response: tracing-opentelemetry stamps the end
/// time with the last exit from the span, so the duration is the server time up to the response
/// headers. The streaming of the body is the child `http.response.body` span (see
/// [`response_body_span`]). The registry delays the close of this parent until that child
/// closes, but the end time stays the last exit, so a slow client does not lengthen this span.
pub async fn request_span(request: Request, next: Next) -> Response {
    use tracing::Instrument as _;

    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("unmatched", MatchedPath::as_str)
        .to_string();
    let span = tracing::info_span!(
        "http.request",
        http.request.method = %request.method(),
        http.route = %route,
        http.response.status_code = tracing::field::Empty,
    );
    let response = next.run(request).instrument(span.clone()).await;
    span.record("http.response.status_code", response.status().as_u16());
    response
}

/// Middleware that wraps the response body in an `http.response.body` span: from the response
/// headers to the last byte, with the bytes sent as `http.response.body.size`. Applied inside
/// the `http.request` middleware and outside the compression layer, the span is a child of
/// `http.request` and stays open while the body streams. Every poll runs with the span entered,
/// so the compression below this middleware shows as its `busy_ns` — the wall-clock time the
/// span was entered, which on an overloaded node includes waiting for a CPU core — and the wait
/// for the client as `idle_ns`, the time it was open but not entered. Because this child closes
/// last, the export of the parent `http.request` is delayed until the body is sent, but its end
/// time stays the handler's return (see [`request_span`]): a slow client lengthens this span,
/// not the parent. SSE responses stay open for a long time and get no span; a body the client
/// drops early ends the span when it is dropped. The body still streams unchanged.
pub async fn response_body_span(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    let sse = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|content_type| content_type.starts_with("text/event-stream"));
    if sse {
        return response;
    }
    let span = tracing::info_span!(
        "http.response.body",
        http.response.body.size = tracing::field::Empty,
    );
    response.map(|body| axum::body::Body::new(SpanBody::new(body, span)))
}

/// The body of a response inside its `http.response.body` span. Every poll runs with the span
/// entered, and the span ends with the body: at the last byte, on an error, or when the client
/// drops the body early.
struct SpanBody {
    inner: axum::body::Body,
    span: tracing::Span,
    bytes: u64,
    ended: bool,
}

impl SpanBody {
    fn new(inner: axum::body::Body, span: tracing::Span) -> Self {
        Self {
            inner,
            span,
            bytes: 0,
            ended: false,
        }
    }

    /// Records the bytes sent so far and ends the span; idempotent.
    fn end(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        self.span.record("http.response.body.size", self.bytes);
    }
}

impl http_body::Body for SpanBody {
    type Data = axum::body::Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let polled = {
            let _entered = this.span.enter();
            Pin::new(&mut this.inner).poll_frame(cx)
        };
        match polled {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.bytes += data.len() as u64;
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(err))) => {
                this.end();
                Poll::Ready(Some(Err(err)))
            }
            Poll::Ready(None) => {
                this.end();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for SpanBody {
    fn drop(&mut self) {
        // A body the client dropped early ends the span here, with the bytes sent so far.
        self.end();
    }
}
