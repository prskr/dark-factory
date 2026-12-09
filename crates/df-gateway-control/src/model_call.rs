//! The control plane's client of `Inference.Complete` (factory-minion design D1, D12): the
//! [`ModelCall`] of `df-minion` over gRPC to one gateway pod.
//!
//! A pod is picked per call from the gateway's headless Service and each call is sent once. A
//! second pod would not be safe after `UNAVAILABLE`: the first may already have sent the request
//! upstream, and a resend could make a second billed call. Retries belong to the outbox job.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use df_minion::{CompleteCall, CompleteReply, ModelCall, ModelCallError};
use df_proto::inference::v1::inference_client::InferenceClient;
use df_proto::inference::v1::{CompleteRequest, MinionCaller};
use tonic::{Code, Request, Status};

use df_gateway::inference::complete::REASONING_EFFORT_HINT;

use crate::relay::GatewayDirectory;

/// Calls the gateway pods one after the other.
pub struct GatewayModelCall {
    directory: Arc<dyn GatewayDirectory>,
    next: AtomicUsize,
}

impl GatewayModelCall {
    pub fn new(directory: Arc<dyn GatewayDirectory>) -> Self {
        Self {
            directory,
            next: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl ModelCall for GatewayModelCall {
    async fn complete(&self, call: CompleteCall) -> Result<CompleteReply, ModelCallError> {
        let pods =
            self.directory.pods().await.map_err(|error| {
                ModelCallError::Retryable(format!("no gateway pod found: {error}"))
            })?;
        let index = self.next.fetch_add(1, Ordering::Relaxed);
        let Some(pod) = pods.get(index % pods.len().max(1)) else {
            return Err(ModelCallError::Retryable("no gateway pod is ready".into()));
        };
        let channel = self.directory.connect(pod).await.map_err(|error| {
            ModelCallError::Retryable(format!("gateway pod {pod} is unreachable: {error}"))
        })?;
        let id = |id: Option<uuid::Uuid>| id.map_or_default(|id| id.to_string());
        let mut request = Request::new(CompleteRequest {
            instructions: call.instructions,
            input: call.input,
            max_output_tokens: call.max_output_tokens,
            caller: Some(MinionCaller {
                job: call.caller.job.name().into(),
                project_id: id(call.caller.about.project_id),
                task_id: id(call.caller.about.task_id),
                persona_id: id(call.caller.about.persona_id),
            }),
        });
        request.set_timeout(call.deadline);
        let reply = InferenceClient::new(channel)
            .complete(request)
            .await
            .map_err(error_of)?
            .into_inner();
        Ok(CompleteReply {
            text: reply.text,
            truncated: reply.truncated,
        })
    }
}

/// The status codes of design D1: the first group is worth a retry (including `UNIMPLEMENTED`
/// of a gateway pod of the previous version), the rest is not.
fn error_of(status: Status) -> ModelCallError {
    let message = format!("{}: {}", status.code(), status.message());
    match status.code() {
        Code::FailedPrecondition
        | Code::Unavailable
        | Code::ResourceExhausted
        | Code::DeadlineExceeded
        | Code::Unimplemented
        | Code::Unknown => ModelCallError::Retryable(message),
        Code::InvalidArgument if status.message().ends_with(REASONING_EFFORT_HINT) => {
            ModelCallError::EffortRejected(message)
        }
        _ => ModelCallError::Permanent(message),
    }
}

#[cfg(test)]
mod tests;
