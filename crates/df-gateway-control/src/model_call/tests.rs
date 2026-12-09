//! The `ModelCall` client against an in-process gateway stub.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use df_gateway::inference::complete::REASONING_EFFORT_HINT;
use df_gateway::link::LinkError;
use df_minion::{About, Caller, JobKind};
use df_proto::inference::v1::inference_server::{Inference, InferenceServer};
use df_proto::inference::v1::{CompleteRequest, CompleteResponse};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Endpoint, Server};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use super::*;

/// What the stub received: the request and its `grpc-timeout`.
type Seen = Arc<Mutex<Vec<(CompleteRequest, Option<String>)>>>;

struct Stub {
    answer: Mutex<Result<CompleteResponse, Status>>,
    seen: Seen,
}

#[tonic::async_trait]
impl Inference for Stub {
    async fn complete(
        &self,
        request: Request<CompleteRequest>,
    ) -> Result<Response<CompleteResponse>, Status> {
        let timeout = request
            .metadata()
            .get("grpc-timeout")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        self.seen
            .lock()
            .unwrap()
            .push((request.into_inner(), timeout));
        self.answer.lock().unwrap().clone().map(Response::new)
    }
}

struct Directory(Vec<String>);

#[async_trait::async_trait]
impl GatewayDirectory for Directory {
    async fn pods(&self) -> io::Result<Vec<String>> {
        Ok(self.0.clone())
    }

    async fn connect(&self, pod: &str) -> Result<Channel, LinkError> {
        Ok(Endpoint::from_shared(format!("http://{pod}"))?
            .connect()
            .await?)
    }
}

/// A client of a directory with one gateway pod that answers `answer`.
async fn client(answer: Result<CompleteResponse, Status>) -> (GatewayModelCall, Seen) {
    let seen = Seen::default();
    let stub = Stub {
        answer: Mutex::new(answer),
        seen: seen.clone(),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pod = listener.local_addr().unwrap().to_string();
    tokio::spawn(
        Server::builder()
            .add_service(InferenceServer::new(stub))
            .serve_with_incoming(TcpListenerStream::new(listener)),
    );
    (GatewayModelCall::new(Arc::new(Directory(vec![pod]))), seen)
}

fn call() -> CompleteCall {
    CompleteCall {
        instructions: "Write a title.".into(),
        input: "data".into(),
        max_output_tokens: 2048,
        deadline: Duration::from_secs(60),
        caller: Caller {
            job: JobKind::TaskTitle,
            about: About {
                project_id: None,
                task_id: Some(Uuid::nil()),
                persona_id: None,
            },
        },
    }
}

#[tokio::test]
async fn a_call_sends_the_instructions_input_limit_caller_and_deadline_and_returns_the_text() {
    let (client, seen) = client(Ok(CompleteResponse {
        text: "Fix login".into(),
        truncated: true,
    }))
    .await;

    let reply = client.complete(call()).await.unwrap();

    assert_eq!(
        reply,
        CompleteReply {
            text: "Fix login".into(),
            truncated: true
        }
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let (request, timeout) = &seen[0];
    assert_eq!(request.instructions, "Write a title.");
    assert_eq!(request.input, "data");
    assert_eq!(request.max_output_tokens, 2048);
    let caller = request.caller.as_ref().unwrap();
    assert_eq!(caller.job, "task-title");
    assert_eq!(caller.task_id, Uuid::nil().to_string());
    assert_eq!(caller.project_id, "");
    assert_eq!(timeout.as_deref(), Some("60000000u"));
}

#[tokio::test]
async fn a_gateway_pod_that_fails_a_call_gets_it_once_and_the_error_is_returned() {
    let (client, seen) = client(Err(Status::unavailable("gone"))).await;

    let error = client.complete(call()).await.unwrap_err();

    assert!(matches!(error, ModelCallError::Retryable(_)), "{error:?}");
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn every_status_code_maps_to_retryable_or_permanent() {
    use tonic::Code::*;
    for (code, retryable) in [
        (FailedPrecondition, true),
        (Unavailable, true),
        (ResourceExhausted, true),
        (DeadlineExceeded, true),
        (Unimplemented, true),
        (Unknown, true),
        (PermissionDenied, false),
        (InvalidArgument, false),
        (Internal, false),
        (NotFound, false),
    ] {
        let (client, _) = client(Err(Status::new(code, "x"))).await;

        let error = client.complete(call()).await.unwrap_err();

        assert_eq!(
            matches!(error, ModelCallError::Retryable(_)),
            retryable,
            "{code:?}"
        );
    }
}

#[tokio::test]
async fn the_status_message_is_part_of_the_error() {
    let (client, _) = client(Err(Status::invalid_argument(
        "the model provider answered 400: check the minion's reasoning effort",
    )))
    .await;

    let error = client.complete(call()).await.unwrap_err();

    assert!(
        error
            .to_string()
            .contains("check the minion's reasoning effort"),
        "{error}"
    );
}

#[tokio::test]
async fn invalid_argument_with_the_effort_hint_is_an_effort_rejection_and_any_other_one_is_permanent()
 {
    let (with_hint, _) = client(Err(Status::invalid_argument(format!(
        "the model provider answered 400: {REASONING_EFFORT_HINT}"
    ))))
    .await;
    let rejected = with_hint.complete(call()).await.unwrap_err();
    let (without_hint, _) = client(Err(Status::invalid_argument(
        "the model provider answered 400",
    )))
    .await;
    let other = without_hint.complete(call()).await.unwrap_err();

    assert!(
        matches!(rejected, ModelCallError::EffortRejected(_)),
        "{rejected:?}"
    );
    assert!(matches!(other, ModelCallError::Permanent(_)), "{other:?}");
}

#[tokio::test]
async fn without_a_gateway_pod_the_call_is_retryable() {
    let client = GatewayModelCall::new(Arc::new(Directory(Vec::new())));

    let error = client.complete(call()).await.unwrap_err();

    assert!(matches!(error, ModelCallError::Retryable(_)), "{error:?}");
}

#[tokio::test]
async fn a_pod_that_cannot_be_reached_is_retryable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let pod = listener.local_addr().unwrap().to_string();
    drop(listener);
    let client = GatewayModelCall::new(Arc::new(Directory(vec![pod])));

    let error = client.complete(call()).await.unwrap_err();

    assert!(matches!(error, ModelCallError::Retryable(_)), "{error:?}");
}
