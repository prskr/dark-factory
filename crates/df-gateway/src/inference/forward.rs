//! The upstream request and the relay of its answer (iter3-inference-gateway design D2, D3).

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;

use bytes::Bytes;
use df_core::model_provider::WireApi;
use df_proto::gateway::v1 as pb;
use df_proto::inference::v1::MinionCaller;
use http_body_util::BodyExt;
use hyper::Response;
use hyper::body::{Frame, Incoming};
use hyper::header::{CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HeaderMap};

use super::RESPONSE_IDLE_TIMEOUT;
use super::headers::is_hop_by_hop;
use super::report::UsageSink;
use super::usage::{Measured, UsageParser};
use crate::convert::wire_api_to_proto;
use crate::metrics::Metrics;
use crate::upstream::{Body, BoxError, ConnectionTask, Guarded, LimitedBody};

/// Request-id headers a provider sets on its answers; the first present one is logged with an
/// error answer, so the operator can correlate it with the provider's own logs.
const PROVIDER_REQUEST_ID_HEADERS: [&str; 3] =
    ["x-request-id", "mistral-correlation-id", "request-id"];

/// Largest excerpt of an error answer body that is logged.
const ERROR_EXCERPT_BYTES: usize = 1024;

/// The provider's request id of `headers`: the first present of [`PROVIDER_REQUEST_ID_HEADERS`].
pub(super) fn provider_request_id(headers: &HeaderMap) -> Option<String> {
    PROVIDER_REQUEST_ID_HEADERS.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    })
}

/// The excerpt of an error answer body that is logged: at most [`ERROR_EXCERPT_BYTES`], cut on a
/// char boundary. `CODING_STANDARDS.md` "Logging" forbids whole request/response bodies in logs;
/// this capped excerpt of an error answer is the exception, so the operator sees why the provider
/// rejected the request. Request headers and the provider credential are never logged.
pub(super) fn error_excerpt(bytes: &[u8]) -> String {
    let mut end = bytes.len().min(ERROR_EXCERPT_BYTES);
    // Back off a multi-byte character the cap cut in half (error_len None = incomplete at the
    // end); invalid bytes inside are replaced by from_utf8_lossy below.
    while let Some(error) = bytes
        .get(..end)
        .and_then(|slice| std::str::from_utf8(slice).err())
    {
        match error.error_len() {
            None => end = error.valid_up_to(),
            Some(_) => break,
        }
    }
    bytes.get(..end).map_or_else(String::new, |slice| {
        String::from_utf8_lossy(slice).into_owned()
    })
}

/// Who made a request: a run, by its ID, or the factory minion for a job.
pub(super) enum Caller {
    Run(String),
    Minion(MinionCaller),
}

/// What is needed to report a request when its response ended.
pub(super) struct Outcome {
    pub(super) sink: Arc<dyn UsageSink>,
    pub(super) metrics: Arc<Metrics>,
    /// Made when the request starts: the headers of a minion call are rendered with it.
    pub(super) request_id: uuid::Uuid,
    pub(super) caller: Caller,
    pub(super) wire_api: WireApi,
    pub(super) started: Instant,
    /// Whether the request is one with usage (`/v1/messages`, chat completions, responses).
    pub(super) measures_usage: bool,
}

impl Outcome {
    /// The request ended with `status` (0 if there was no answer) and `measured`.
    pub(super) fn complete(self, status: u16, measured: Measured) {
        self.metrics.inference_finished(
            self.wire_api.as_str(),
            status_class(status),
            self.started.elapsed().as_secs_f64(),
        );
        if !self.measures_usage {
            return;
        }
        let usage = measured.usage.unwrap_or_default();
        let (run_id, minion) = match self.caller {
            Caller::Run(run_id) => (run_id, None),
            Caller::Minion(minion) => (String::new(), Some(minion)),
        };
        self.sink.record(pb::UsageRecord {
            request_id: self.request_id.to_string(),
            run_id,
            minion,
            at: Some(crate::flow::timestamp_now()),
            model: measured.model.unwrap_or_default(),
            wire_api: wire_api_to_proto(self.wire_api).into(),
            upstream_status: u32::from(status),
            usage_known: measured.usage.is_some(),
            input_tokens: usage.input,
            output_tokens: usage.output,
            cache_read_tokens: usage.cache_read,
            cache_write_tokens: usage.cache_write,
        });
    }

    /// The upstream could not be reached: an error without answer.
    pub(super) fn failed(self) {
        self.complete(0, Measured::default());
    }
}

/// The answer of the upstream for the harness, with the usage read from a copy of its body.
pub(super) fn relay(
    upstream: Response<Incoming>,
    task: ConnectionTask,
    outcome: Outcome,
    host: &str,
) -> Response<Body> {
    let (parts, incoming) = upstream.into_parts();
    let status = parts.status.as_u16();
    let parser = outcome.measures_usage.then(|| {
        UsageParser::new(
            outcome.wire_api,
            header_str(&parts.headers, &CONTENT_TYPE),
            header_str(&parts.headers, &CONTENT_ENCODING),
        )
    });
    // Only an error answer is inspected for the operator log; a 2xx streams by untouched and is
    // never buffered.
    let error = (status >= 400).then(|| ErrorAnswer {
        run_id: match &outcome.caller {
            Caller::Run(run_id) => run_id.clone(),
            Caller::Minion(_) => String::new(),
        },
        status,
        host: host.to_string(),
        provider_request_id: provider_request_id(&parts.headers),
        excerpt: Vec::new(),
    });
    let streamed = LimitedBody::new(
        incoming.map_err(BoxError::from).boxed_unsync(),
        u64::MAX,
        RESPONSE_IDLE_TIMEOUT,
    );
    let body = UsageBody {
        inner: Guarded::new(streamed.boxed_unsync(), task).boxed_unsync(),
        status,
        parser,
        outcome: Some(outcome),
        error,
    };
    let mut response = Response::new(body.boxed_unsync());
    *response.status_mut() = parts.status;
    for (name, value) in &parts.headers {
        if !is_hop_by_hop(name) && name != CONTENT_LENGTH {
            response.headers_mut().append(name.clone(), value.clone());
        }
    }
    response
}

/// `2xx`, `4xx`, `5xx` or `error` (no answer); other classes count as `2xx`.
pub(super) fn status_class(status: u16) -> &'static str {
    match status {
        0 => "error",
        400..=499 => "4xx",
        500.. => "5xx",
        _ => "2xx",
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &hyper::header::HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// The operator log of an error answer, emitted once when the relayed body ends: the fields are
/// known from the response head, the excerpt is collected while the body streams by, so nothing
/// is buffered or delayed.
struct ErrorAnswer {
    run_id: String,
    status: u16,
    host: String,
    provider_request_id: Option<String>,
    excerpt: Vec<u8>,
}

impl ErrorAnswer {
    fn feed(&mut self, data: &[u8]) {
        let take = (ERROR_EXCERPT_BYTES - self.excerpt.len()).min(data.len());
        if let Some(chunk) = data.get(..take) {
            self.excerpt.extend_from_slice(chunk);
        }
    }

    fn log(self) {
        tracing::warn!(
            run_id = %self.run_id,
            status = self.status,
            host = %self.host,
            provider_request_id = %self.provider_request_id.as_deref().unwrap_or_default(),
            excerpt = %error_excerpt(&self.excerpt),
            "model provider answered with an error"
        );
    }
}

/// A response body that passes every frame on unchanged and feeds a copy to the usage parser. The
/// request is reported when the body ends, fails or is dropped (the harness went away).
struct UsageBody {
    /// The upstream's body, ending with an error when it stalls, and keeping the connection to
    /// the upstream alive while it streams.
    inner: Body,
    status: u16,
    parser: Option<UsageParser>,
    outcome: Option<Outcome>,
    error: Option<ErrorAnswer>,
}

impl UsageBody {
    fn finish(&mut self) {
        if let Some(error) = self.error.take() {
            error.log();
        }
        let Some(outcome) = self.outcome.take() else {
            return;
        };
        let measured = self.parser.take().map_or_default(UsageParser::finish);
        outcome.complete(self.status, measured);
    }
}

impl hyper::body::Body for UsageBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        match polled {
            Poll::Ready(Some(Ok(frame))) => {
                if let (Some(data), Some(parser)) = (frame.data_ref(), self.parser.as_mut()) {
                    parser.feed(data);
                }
                if let (Some(data), Some(error)) = (frame.data_ref(), self.error.as_mut()) {
                    error.feed(data);
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(error))) => {
                self.finish();
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(None) => {
                self.finish();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for UsageBody {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use hyper::header::HeaderValue;

    use super::*;

    #[test]
    fn the_error_excerpt_is_capped_at_a_kibibyte() {
        let body = vec![b'a'; 4 * ERROR_EXCERPT_BYTES];
        assert_eq!(error_excerpt(&body).len(), ERROR_EXCERPT_BYTES);
    }

    #[test]
    fn the_error_excerpt_is_cut_on_a_char_boundary() {
        // The two-byte character straddles the cap: the excerpt ends before it, whole.
        let mut body = "a".repeat(ERROR_EXCERPT_BYTES - 1).into_bytes();
        body.extend_from_slice("é".as_bytes());
        body.extend_from_slice(b"tail");
        let excerpt = error_excerpt(&body);
        assert_eq!(excerpt, "a".repeat(ERROR_EXCERPT_BYTES - 1));
        assert!(!excerpt.contains('\u{FFFD}'));
    }

    #[test]
    fn a_short_error_body_is_logged_whole() {
        assert_eq!(error_excerpt(br#"{"error":"bad"}"#), r#"{"error":"bad"}"#);
        assert_eq!(error_excerpt(b""), "");
    }

    #[test]
    fn the_provider_request_id_is_the_first_present_common_header() {
        let mut headers = HeaderMap::new();
        assert_eq!(provider_request_id(&headers), None);
        headers.insert("request-id", HeaderValue::from_static("r1"));
        headers.insert("x-request-id", HeaderValue::from_static("r2"));
        assert_eq!(provider_request_id(&headers).as_deref(), Some("r2"));
        headers.remove("x-request-id");
        assert_eq!(provider_request_id(&headers).as_deref(), Some("r1"));
        headers.insert("mistral-correlation-id", HeaderValue::from_static("r3"));
        assert_eq!(provider_request_id(&headers).as_deref(), Some("r3"));
    }
}
