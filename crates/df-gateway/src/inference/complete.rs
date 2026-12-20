//! `Inference.Complete`: model calls of the control plane's features (factory-minion design D1 to
//! D3, ADR-0064). Served on the internal mTLS port to the control plane only.
//!
//! The call is provider-neutral: the gateway builds the request of its minion route's wire API,
//! renders the provider's headers for the call, injects the credential, collects the answer in
//! memory and reports one usage record with the minion job as caller. Errors are gRPC status
//! codes; the upstream's body is never part of one.

mod wire;

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use df_core::header_template::{TemplateVars, render};
use df_core::model_provider::WireApi;
use df_proto::gateway::v1::{InferenceRoute, MinionRoute};
use df_proto::inference::v1::inference_server::Inference as InferenceApi;
use df_proto::inference::v1::{CompleteRequest, CompleteResponse, MinionCaller};
use http_body_util::{BodyExt, Full, Limited};
use hyper::header::{CONTENT_ENCODING, CONTENT_TYPE, HOST, HeaderMap, HeaderValue};
use hyper::{Method, Request as HttpRequest};
use tokio::sync::watch;
use tonic::{Request, Response, Status};

use self::wire::Unreadable;
use super::forward::{Caller, Outcome};
use super::headers::upstream_headers;
use super::report::UsageSink;
use super::usage::{Measured, UsageParser};
use crate::convert;
use crate::metrics::Metrics;
use crate::policy::Policy;
use crate::upstream::{Body, UpstreamConnector, UpstreamUrl};

/// Largest `instructions` plus `input` of a call.
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
/// Largest upstream response that is read.
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// How long before the caller's deadline the upstream part of a call ends, so that the usage
/// record of a call the caller would have dropped is still reported.
const DEADLINE_MARGIN: Duration = Duration::from_secs(2);
/// The upstream timeout of a call without deadline (the head timeout of the inference endpoint).
const DEFAULT_TIMEOUT: Duration = super::RESPONSE_HEAD_TIMEOUT;
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Ends the status message of `INVALID_ARGUMENT` when the provider rejected a request that had a
/// reasoning effort: the control plane tells the board member to look at the setting.
pub const REASONING_EFFORT_HINT: &str = "check the minion's reasoning effort";

/// The `Complete` call of a gateway pod.
pub struct CompleteService {
    connector: UpstreamConnector,
    usage: Arc<dyn UsageSink>,
    metrics: Arc<Metrics>,
    policy: watch::Receiver<Option<Arc<Policy>>>,
}

impl CompleteService {
    /// Calls the minion route of the latest snapshot in `policy` through `connector`, and hands
    /// the usage of every call to `usage`.
    pub fn new(
        connector: UpstreamConnector,
        usage: Arc<dyn UsageSink>,
        metrics: Arc<Metrics>,
        policy: watch::Receiver<Option<Arc<Policy>>>,
    ) -> Self {
        Self {
            connector,
            usage,
            metrics,
            policy,
        }
    }
}

/// Reports the call when it ends, with unknown usage if it ended without a response (also when
/// the caller went away and the future is dropped).
struct Reporting(Option<Outcome>);

impl Reporting {
    fn finish(&mut self, status: u16, measured: Measured) {
        if let Some(outcome) = self.0.take() {
            outcome.complete(status, measured);
        }
    }
}

impl Drop for Reporting {
    fn drop(&mut self) {
        if let Some(outcome) = self.0.take() {
            outcome.failed();
        }
    }
}

#[tonic::async_trait]
impl InferenceApi for CompleteService {
    async fn complete(
        &self,
        request: Request<CompleteRequest>,
    ) -> Result<Response<CompleteResponse>, Status> {
        let started = Instant::now();
        let request_id = uuid::Uuid::now_v7();
        let timeout = upstream_timeout(request.metadata());
        let call = request.into_inner();
        if call.instructions.len() + call.input.len() > MAX_REQUEST_BYTES {
            return Err(Status::invalid_argument("the request is over 1 MiB"));
        }
        if call.max_output_tokens == 0 {
            return Err(Status::invalid_argument("max_output_tokens is 0"));
        }
        let snapshot = self.policy.borrow().clone();
        let (Some(policy), Some(route)) = (
            snapshot.as_deref(),
            snapshot.as_deref().and_then(Policy::minion_route),
        ) else {
            return Err(Status::failed_precondition("the factory minion is off"));
        };
        let credential = policy
            .provider_credential(&route.credential_ref)
            .ok_or_else(|| Status::failed_precondition("the minion's credential is missing"))?
            .value
            .clone();
        let wire_api = convert::wire_api_from_proto(route.wire_api)
            .ok_or_else(|| Status::internal("the minion route has no wire API"))?;
        let upstream = self
            .connector
            .url(&route.upstream_url)
            .ok_or_else(|| Status::internal("the minion's upstream URL is not usable"))?;
        let headers = call_headers(route, wire_api, request_id, &credential)?;
        let outgoing = outgoing_request(
            &upstream,
            wire_api,
            headers,
            call_body(route, wire_api, &call),
        )?;
        let minion = call.caller.clone().unwrap_or_default();
        let mut reporting = Reporting(Some(Outcome {
            sink: self.usage.clone(),
            metrics: self.metrics.clone(),
            request_id,
            caller: Caller::Minion(call.caller.unwrap_or_default()),
            wire_api,
            started,
            measures_usage: true,
        }));
        let deadline = tokio::time::Instant::now() + timeout;
        let (mut sender, _task) = match self.connector.open::<Body>(&upstream).await {
            Ok(pair) => pair,
            Err(error) => {
                tracing::warn!(host = upstream.host(), %error, "minion provider unreachable");
                return Err(Status::unavailable("the model provider is unreachable"));
            }
        };
        let response = tokio::time::timeout_at(deadline, sender.send_request(outgoing))
            .await
            .map_err(|_elapsed| {
                Status::deadline_exceeded("the model provider did not answer in time")
            })?
            .map_err(|error| {
                tracing::warn!(host = upstream.host(), %error, "minion provider request failed");
                Status::unavailable("the model provider is unreachable")
            })?;
        let (parts, incoming) = response.into_parts();
        let status = parts.status.as_u16();
        let bytes = match tokio::time::timeout_at(
            deadline,
            Limited::new(incoming, MAX_RESPONSE_BYTES).collect(),
        )
        .await
        {
            Err(_elapsed) => {
                return Err(Status::deadline_exceeded(
                    "the model provider did not answer in time",
                ));
            }
            Ok(Err(error)) if error.is::<http_body_util::LengthLimitError>() => {
                reporting.finish(status, Measured::default());
                return Err(Status::internal(
                    "the model provider's response is over 4 MiB",
                ));
            }
            Ok(Err(_broken)) => {
                return Err(Status::unavailable("the model provider's response stalled"));
            }
            Ok(Ok(collected)) => collected.to_bytes(),
        };
        if status >= 400 {
            log_provider_error(&minion, status, &upstream, &parts.headers, &bytes);
        }
        let mut parser = UsageParser::new(
            wire_api,
            header_str(&parts.headers, CONTENT_TYPE.as_str()),
            header_str(&parts.headers, CONTENT_ENCODING.as_str()),
        );
        parser.feed(&bytes);
        reporting.finish(status, parser.finish());
        answer(status, wire_api, &bytes, route.reasoning_effort.is_empty())
    }
}

/// Logs the provider's error answer for the operator; the gRPC status keeps its shape — the
/// upstream body never becomes part of one.
fn log_provider_error(
    minion: &MinionCaller,
    status: u16,
    upstream: &UpstreamUrl,
    headers: &HeaderMap,
    body: &[u8],
) {
    tracing::warn!(
        minion_job = %minion.job,
        minion_task_id = %minion.task_id,
        status,
        host = %upstream.host(),
        provider_request_id = %super::forward::provider_request_id(headers)
            .as_deref()
            .unwrap_or_default(),
        excerpt = %super::forward::error_excerpt(body),
        "minion model provider answered with an error"
    );
}

/// `POST <upstream>/<path of the wire API>` with `headers` and `body`.
fn outgoing_request(
    upstream: &UpstreamUrl,
    wire_api: WireApi,
    headers: HeaderMap,
    body: Vec<u8>,
) -> Result<HttpRequest<Body>, Status> {
    let target = format!(
        "{}{}",
        upstream.uri().path().trim_end_matches('/'),
        wire::path(wire_api)
    );
    let mut outgoing = HttpRequest::new(
        Full::new(Bytes::from(body))
            .map_err(|never| match never {})
            .boxed_unsync(),
    );
    *outgoing.method_mut() = Method::POST;
    *outgoing.uri_mut() = target
        .parse()
        .map_err(|_invalid| Status::internal("the minion's upstream URL is not usable"))?;
    *outgoing.headers_mut() = headers;
    if let Ok(host) = HeaderValue::from_str(upstream.authority()) {
        outgoing.headers_mut().insert(HOST, host);
    }
    Ok(outgoing)
}

/// The reply to the caller for an upstream answer.
fn answer(
    status: u16,
    wire_api: WireApi,
    body: &[u8],
    no_effort: bool,
) -> Result<Response<CompleteResponse>, Status> {
    match status {
        200..=299 => {
            let output = wire::read(wire_api, body).map_err(|Unreadable| {
                Status::internal("the model provider's response cannot be read")
            })?;
            Ok(Response::new(CompleteResponse {
                text: output.text,
                truncated: output.truncated,
            }))
        }
        429 => Err(Status::resource_exhausted(
            "the model provider answered 429",
        )),
        400..=499 if no_effort => Err(Status::invalid_argument(format!(
            "the model provider answered {status}"
        ))),
        400..=499 => Err(Status::invalid_argument(format!(
            "the model provider answered {status}: {REASONING_EFFORT_HINT}"
        ))),
        _ => Err(Status::unavailable(format!(
            "the model provider answered {status}"
        ))),
    }
}

fn call_body(route: &MinionRoute, wire_api: WireApi, call: &CompleteRequest) -> Vec<u8> {
    // The ceiling is lowered to the model's own output limit where it has one.
    let ceiling = match route.max_output_tokens {
        0 => call.max_output_tokens,
        limit => call.max_output_tokens.min(limit),
    };
    let body = wire::body(
        wire_api,
        &wire::Request {
            model: &route.model_id,
            instructions: &call.instructions,
            input: &call.input,
            max_output_tokens: ceiling,
            reasoning_effort: Some(route.reasoning_effort.as_str()).filter(|e| !e.is_empty()),
        },
    );
    body.to_string().into_bytes()
}

/// The request headers: JSON, the Anthropic version unless the provider sets one, the provider's
/// headers rendered for this call, and the credential last. Every run variable of a template is
/// `minion-<request ID>`, so a header built from one differs per call.
fn call_headers(
    route: &MinionRoute,
    wire_api: WireApi,
    request_id: uuid::Uuid,
    credential: &str,
) -> Result<HeaderMap, Status> {
    let variable = format!("minion-{request_id}");
    let vars = TemplateVars {
        task_id: &variable,
        task_key: &variable,
        run_id: &variable,
        project_key: &variable,
        persona_id: &variable,
    };
    let mut rendered = Vec::with_capacity(route.headers.len());
    for header in &route.headers {
        let value = render(&header.value, &vars).map_err(|error| {
            tracing::warn!(header = %header.name, %error, "minion provider header does not render");
            Status::internal("a provider header of the minion does not render")
        })?;
        rendered.push(df_proto::gateway::v1::Header {
            name: header.name.clone(),
            value,
        });
    }
    let provider = InferenceRoute {
        wire_api: route.wire_api,
        credential_ref: route.credential_ref.clone(),
        scheme: route.scheme,
        credential_header: route.credential_header.clone(),
        credential_prefix: route.credential_prefix.clone(),
        headers: rendered,
        ..InferenceRoute::default()
    };
    let mut base = HeaderMap::new();
    base.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if wire_api == WireApi::AnthropicMessages {
        base.insert(
            "anthropic-version",
            HeaderValue::from_static(ANTHROPIC_VERSION),
        );
    }
    upstream_headers(&base, &provider, credential)
        .map_err(|_unusable| Status::internal("the minion's credential cannot be sent as header"))
}

/// The time the upstream part may take: the call's deadline minus a margin, at most
/// [`DEFAULT_TIMEOUT`].
fn upstream_timeout(metadata: &tonic::metadata::MetadataMap) -> Duration {
    metadata
        .get("grpc-timeout")
        .and_then(|value| value.to_str().ok())
        .and_then(parse_grpc_timeout)
        .map_or(DEFAULT_TIMEOUT, |deadline| {
            deadline
                .saturating_sub(DEADLINE_MARGIN)
                .min(DEFAULT_TIMEOUT)
        })
}

/// `grpc-timeout`: digits and a unit (`H`, `M`, `S`, `m`, `u`, `n`).
fn parse_grpc_timeout(value: &str) -> Option<Duration> {
    let unit = value.chars().last()?;
    let amount: u64 = value[..value.len() - unit.len_utf8()].parse().ok()?;
    Some(match unit {
        'H' => Duration::from_secs(amount.checked_mul(3600)?),
        'M' => Duration::from_secs(amount.checked_mul(60)?),
        'S' => Duration::from_secs(amount),
        'm' => Duration::from_millis(amount),
        'u' => Duration::from_micros(amount),
        'n' => Duration::from_nanos(amount),
        _ => return None,
    })
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

#[cfg(test)]
mod tests;
