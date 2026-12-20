//! `Inference.Complete` against the fake upstream, in process (no containers).

use std::sync::Arc;
use std::time::Duration;

use df_proto::gateway::v1 as pb;
use df_proto::inference::v1::MinionCaller;
use hyper::StatusCode;
use tokio::sync::watch;
use tonic::Code;

mod mtls;

use super::*;
use crate::inference::testing::{Collector, FakeUpstream, LogCapture, Reply};
use crate::policy::Policy;

const CREDENTIAL: &str = "sk-provider-secret";

struct Route {
    api: pb::WireApi,
    effort: &'static str,
    max_output_tokens: u32,
    headers: Vec<(&'static str, &'static str)>,
}

impl Route {
    fn new(api: pb::WireApi) -> Self {
        Self {
            api,
            effort: "",
            max_output_tokens: 0,
            headers: Vec::new(),
        }
    }

    fn into_proto(self, url: String) -> MinionRoute {
        MinionRoute {
            wire_api: self.api.into(),
            upstream_url: url,
            model_id: "claude-haiku-5-5".into(),
            max_output_tokens: self.max_output_tokens,
            reasoning_effort: self.effort.into(),
            credential_ref: "cred".into(),
            scheme: pb::CredentialScheme::Bearer.into(),
            headers: self
                .headers
                .into_iter()
                .map(|(name, value)| pb::Header {
                    name: name.into(),
                    value: value.into(),
                })
                .collect(),
            ..MinionRoute::default()
        }
    }
}

struct Setup {
    service: CompleteService,
    usage: Arc<Collector>,
    /// Keeps the snapshot channel open.
    policy: watch::Sender<Option<Arc<Policy>>>,
}

fn setup(route: Option<MinionRoute>, credential: bool) -> Setup {
    let credentials = credential.then(|| {
        (
            "cred".to_string(),
            pb::ProviderCredential {
                value: CREDENTIAL.into(),
            },
        )
    });
    let policy = Policy::new(1, [])
        .with_inference([], credentials)
        .with_minion(route);
    let (tx, rx) = watch::channel(Some(Arc::new(policy)));
    let usage = Arc::new(Collector::default());
    let service = CompleteService::new(
        UpstreamConnector::new().unwrap().allowing_plain_http(true),
        usage.clone(),
        Arc::new(Metrics::default()),
        rx,
    );
    Setup {
        service,
        usage,
        policy: tx,
    }
}

fn request(input: &str) -> Request<CompleteRequest> {
    Request::new(CompleteRequest {
        instructions: "Write a title.".into(),
        input: input.into(),
        max_output_tokens: 2048,
        caller: Some(MinionCaller {
            job: "task-title".into(),
            project_id: "11111111-1111-7111-8111-111111111111".into(),
            task_id: "22222222-2222-7222-8222-222222222222".into(),
            persona_id: String::new(),
        }),
    })
}

fn body_of(seen: &crate::inference::testing::Seen) -> serde_json::Value {
    serde_json::from_slice(&seen.body).unwrap()
}

fn header(seen: &crate::inference::testing::Seen, name: &str) -> Option<String> {
    seen.headers
        .get(name)
        .map(|value| value.to_str().unwrap().to_string())
}

#[tokio::test]
async fn an_anthropic_model_gets_one_non_streaming_json_request_and_its_text_is_returned() {
    let upstream = FakeUpstream::start().await;
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );

    let reply = setup
        .service
        .complete(request("the data"))
        .await
        .unwrap()
        .into_inner();

    assert_eq!(reply.text, "hello");
    assert!(!reply.truncated);
    let seen = upstream.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path_and_query, "/v1/messages");
    assert_eq!(
        header(&seen[0], "content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(
        header(&seen[0], "anthropic-version").as_deref(),
        Some("2023-06-01")
    );
    assert_eq!(
        header(&seen[0], "authorization").as_deref(),
        Some("Bearer sk-provider-secret")
    );
    let body = body_of(&seen[0]);
    assert_eq!(body["model"], "claude-haiku-5-5");
    assert_eq!(body["system"], "Write a title.");
    assert_eq!(body["messages"][0]["content"], "the data");
    assert_eq!(body["max_tokens"], 2048);
    assert!(body.get("tools").is_none());
    assert!(body.get("stream").is_none());
}

#[tokio::test]
async fn a_provider_header_of_the_name_anthropic_version_replaces_the_default() {
    let upstream = FakeUpstream::start().await;
    let route = Route {
        headers: vec![("anthropic-version", "2024-01-01")],
        ..Route::new(pb::WireApi::AnthropicMessages)
    };
    let setup = setup(Some(route.into_proto(upstream.url())), true);

    setup.service.complete(request("x")).await.unwrap();

    assert_eq!(
        header(&upstream.requests()[0], "anthropic-version").as_deref(),
        Some("2024-01-01")
    );
}

#[tokio::test]
async fn a_responses_model_gets_instructions_input_and_store_false() {
    let upstream = FakeUpstream::start().await;
    upstream.reply_with(Reply::Fixed(
        StatusCode::OK,
        vec![],
        r#"{"model":"gpt-r","output":[{"type":"message","content":[{"type":"output_text","text":"Fix login"}]}],"usage":{"input_tokens":5,"output_tokens":1}}"#,
    ));
    let setup = setup(
        Some(Route::new(pb::WireApi::OpenaiResponses).into_proto(upstream.url())),
        true,
    );

    let reply = setup.service.complete(request("data")).await.unwrap();

    assert_eq!(reply.into_inner().text, "Fix login");
    let seen = upstream.requests();
    assert_eq!(seen[0].path_and_query, "/v1/responses");
    let body = body_of(&seen[0]);
    assert_eq!(body["instructions"], "Write a title.");
    assert_eq!(body["input"], "data");
    assert_eq!(body["max_output_tokens"], 2048);
    assert_eq!(body["store"], false);
    assert!(body.get("tools").is_none());
    assert!(header(&seen[0], "anthropic-version").is_none());
}

#[tokio::test]
async fn the_output_ceiling_is_lowered_to_the_models_own_limit() {
    let upstream = FakeUpstream::start().await;
    let route = Route {
        max_output_tokens: 1000,
        ..Route::new(pb::WireApi::AnthropicMessages)
    };
    let setup = setup(Some(route.into_proto(upstream.url())), true);

    setup.service.complete(request("x")).await.unwrap();

    assert_eq!(body_of(&upstream.requests()[0])["max_tokens"], 1000);
}

#[tokio::test]
async fn the_reasoning_effort_is_sent_and_a_rejected_one_is_named_in_the_status_message() {
    let upstream = FakeUpstream::start().await;
    let route = Route {
        effort: "none",
        ..Route::new(pb::WireApi::AnthropicMessages)
    };
    let setup = setup(Some(route.into_proto(upstream.url())), true);
    upstream.reply_with(Reply::Fixed(
        StatusCode::BAD_REQUEST,
        vec![],
        r#"{"error":"effort none is not valid secret-body"}"#,
    ));

    let status = setup.service.complete(request("x")).await.unwrap_err();

    assert_eq!(
        body_of(&upstream.requests()[0])["output_config"],
        serde_json::json!({"effort": "none"})
    );
    assert_eq!(status.code(), Code::InvalidArgument);
    assert!(
        status
            .message()
            .contains("check the minion's reasoning effort")
    );
    assert!(!status.message().contains("secret-body"));
}

#[tokio::test]
async fn two_calls_render_a_header_template_with_different_values() {
    let upstream = FakeUpstream::start().await;
    let route = Route {
        headers: vec![("x-opencode-session", "{{ task_id | sha256 }}")],
        ..Route::new(pb::WireApi::AnthropicMessages)
    };
    let setup = setup(Some(route.into_proto(upstream.url())), true);

    setup.service.complete(request("a")).await.unwrap();
    setup.service.complete(request("b")).await.unwrap();

    let seen = upstream.requests();
    let sessions: Vec<_> = seen
        .iter()
        .map(|seen| header(seen, "x-opencode-session").unwrap())
        .collect();
    assert_eq!(sessions.len(), 2);
    assert_ne!(sessions[0], sessions[1]);
}

#[tokio::test]
async fn without_a_minion_route_the_call_fails_the_precondition_and_no_upstream_is_contacted() {
    let upstream = FakeUpstream::start().await;
    let setup = setup(None, true);

    let status = setup.service.complete(request("x")).await.unwrap_err();

    assert_eq!(status.code(), Code::FailedPrecondition);
    assert!(upstream.requests().is_empty());
}

#[tokio::test]
async fn without_the_credential_in_the_snapshot_the_call_fails_the_precondition() {
    let upstream = FakeUpstream::start().await;
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        false,
    );

    let status = setup.service.complete(request("x")).await.unwrap_err();

    assert_eq!(status.code(), Code::FailedPrecondition);
    assert!(upstream.requests().is_empty());
}

async fn failing_with(status: StatusCode) -> Status {
    let upstream = FakeUpstream::start().await;
    upstream.reply_with(Reply::Fixed(status, vec![], r#"{"error":"secret-body"}"#));
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );
    setup.service.complete(request("x")).await.unwrap_err()
}

#[tokio::test]
async fn upstream_statuses_map_to_grpc_codes_without_the_upstream_body() {
    for (upstream, code) in [
        (StatusCode::TOO_MANY_REQUESTS, Code::ResourceExhausted),
        (StatusCode::INTERNAL_SERVER_ERROR, Code::Unavailable),
        (StatusCode::BAD_GATEWAY, Code::Unavailable),
        (StatusCode::UNAUTHORIZED, Code::InvalidArgument),
        (StatusCode::BAD_REQUEST, Code::InvalidArgument),
    ] {
        let status = failing_with(upstream).await;
        assert_eq!(status.code(), code, "{upstream}");
        assert!(!status.message().contains("secret-body"), "{upstream}");
    }
}

#[tokio::test]
async fn a_provider_error_answer_is_logged_with_its_fields() {
    let logs = LogCapture::default();
    let _guard = logs.install();
    let upstream = FakeUpstream::start().await;
    upstream.reply_with(Reply::Fixed(
        StatusCode::UNPROCESSABLE_ENTITY,
        vec![("mistral-correlation-id", "corr-7")],
        r#"{"error":"bad request"}"#,
    ));
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );

    let status = setup.service.complete(request("x")).await.unwrap_err();

    // The gRPC status keeps its shape: the upstream body stays out of it.
    assert_eq!(status.code(), Code::InvalidArgument);
    assert!(!status.message().contains("bad request"));
    let captured = logs.text();
    assert_eq!(
        captured
            .matches("minion model provider answered with an error")
            .count(),
        1,
        "{captured}"
    );
    for field in [
        "WARN",
        "status=422",
        "host=127.0.0.1",
        "provider_request_id=corr-7",
        "minion_job=task-title",
        "minion_task_id=22222222-2222-7222-8222-222222222222",
        "bad request",
    ] {
        assert!(captured.contains(field), "{field} in {captured}");
    }
}

#[tokio::test]
async fn an_unreachable_upstream_is_unavailable_and_reports_unknown_usage() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(url)),
        true,
    );

    let status = setup.service.complete(request("x")).await.unwrap_err();

    assert_eq!(status.code(), Code::Unavailable);
    setup.usage.recorded(1).await;
    assert!(!setup.usage.records()[0].usage_known);
}

#[tokio::test]
async fn a_request_over_1_mib_is_invalid_and_no_upstream_is_contacted() {
    let upstream = FakeUpstream::start().await;
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );

    let status = setup
        .service
        .complete(request(&"x".repeat(MAX_REQUEST_BYTES)))
        .await
        .unwrap_err();

    assert_eq!(status.code(), Code::InvalidArgument);
    assert!(upstream.requests().is_empty());
}

#[tokio::test]
async fn a_response_over_4_mib_is_an_internal_error() {
    let upstream = FakeUpstream::start().await;
    let large: &'static str = Box::leak("x".repeat(5 * 1024 * 1024).into_boxed_str());
    upstream.reply_with(Reply::Fixed(StatusCode::OK, vec![], large));
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );

    let status = setup.service.complete(request("x")).await.unwrap_err();

    assert_eq!(status.code(), Code::Internal);
}

#[tokio::test]
async fn a_response_that_is_not_json_is_an_internal_error() {
    let status = {
        let upstream = FakeUpstream::start().await;
        upstream.reply_with(Reply::Fixed(StatusCode::OK, vec![], "<html>"));
        let setup = setup(
            Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
            true,
        );
        setup.service.complete(request("x")).await.unwrap_err()
    };

    assert_eq!(status.code(), Code::Internal);
}

#[tokio::test(start_paused = true)]
async fn a_provider_that_sends_no_head_ends_2_seconds_before_the_callers_deadline() {
    let upstream = FakeUpstream::start().await;
    upstream.reply_with(Reply::NoHead);
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );
    let mut call = request("x");
    call.metadata_mut()
        .insert("grpc-timeout", "60S".parse().unwrap());
    let started = tokio::time::Instant::now();

    let status = setup.service.complete(call).await.unwrap_err();

    assert_eq!(status.code(), Code::DeadlineExceeded);
    assert_eq!(started.elapsed().as_secs(), 58);
    setup.usage.recorded(1).await;
    assert!(!setup.usage.records()[0].usage_known);
}

#[tokio::test]
async fn a_call_dropped_while_waiting_for_the_provider_reports_unknown_usage() {
    let upstream = FakeUpstream::start().await;
    upstream.reply_with(Reply::NoHead);
    let setup = Arc::new(setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    ));
    let running = tokio::spawn({
        let setup = setup.clone();
        async move { setup.service.complete(request("x")).await }
    });
    tokio::time::timeout(Duration::from_secs(10), async {
        while upstream.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the upstream receives the request within 10 seconds");

    running.abort();

    setup.usage.recorded(1).await;
    let record = setup.usage.records().remove(0);
    assert!(!record.usage_known);
    assert_eq!(record.upstream_status, 0);
}

#[tokio::test]
async fn a_finished_call_reports_one_record_naming_the_minion_job_and_no_run() {
    let upstream = FakeUpstream::start().await;
    let setup = setup(
        Some(Route::new(pb::WireApi::AnthropicMessages).into_proto(upstream.url())),
        true,
    );

    setup.service.complete(request("x")).await.unwrap();

    setup.usage.recorded(1).await;
    let record = setup.usage.records().remove(0);
    assert!(record.run_id.is_empty());
    let minion = record.minion.unwrap();
    assert_eq!(minion.job, "task-title");
    assert_eq!(minion.task_id, "22222222-2222-7222-8222-222222222222");
    assert_eq!(minion.project_id, "11111111-1111-7111-8111-111111111111");
    assert!(record.usage_known);
    assert_eq!(record.input_tokens, 10);
    assert_eq!(record.output_tokens, 3);
    assert_eq!(record.upstream_status, 200);
}

#[test]
fn the_deadline_header_is_parsed_in_all_units_and_leaves_a_margin() {
    let timeout = |value: &str| {
        let mut metadata = tonic::metadata::MetadataMap::new();
        metadata.insert("grpc-timeout", value.parse().unwrap());
        upstream_timeout(&metadata)
    };

    assert_eq!(timeout("60S"), Duration::from_secs(58));
    assert_eq!(timeout("2M"), Duration::from_secs(118));
    assert_eq!(timeout("90000m"), Duration::from_secs(88));
    assert_eq!(timeout("1S"), Duration::ZERO);
    assert_eq!(timeout("10H"), DEFAULT_TIMEOUT);
    assert_eq!(
        upstream_timeout(&tonic::metadata::MetadataMap::new()),
        DEFAULT_TIMEOUT
    );
}
