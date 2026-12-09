//! The seam to the gateway: one provider-neutral model call
//! (`darkfactory.inference.v1.Inference/Complete`, factory-minion design D12).

use async_trait::async_trait;
use uuid::Uuid;

use crate::jobs::JobKind;

/// What a job is about, for the usage record and the log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct About {
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub persona_id: Option<Uuid>,
}

/// What a call is attributed to in the usage records: the job and what it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caller {
    pub job: JobKind,
    pub about: About,
}

/// One model call: the system prompt of the job, the one user message and the output limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteCall {
    pub instructions: String,
    pub input: String,
    pub max_output_tokens: u32,
    /// How long the caller waits: the gRPC deadline of the call. The gateway ends its upstream
    /// part 2 s before it.
    pub deadline: std::time::Duration,
    pub caller: Caller,
}

/// The answer: the output text, and whether the model stopped at the output limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteReply {
    pub text: String,
    pub truncated: bool,
}

/// Why a call failed. The background jobs retry the first kind and give up on the second, so they
/// look at no status code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelCallError {
    /// No gateway pod, a deadline, an unreachable or overloaded provider, a snapshot without the
    /// minion route yet: trying again later can work.
    #[error("{0}")]
    Retryable(String),
    /// A rejected request, an unreadable answer or a caller the gateway refuses: the same call
    /// would fail again.
    #[error("{0}")]
    Permanent(String),
    /// The provider rejected the request while the minion has a reasoning effort: it is the
    /// likely cause. Permanent like [`Self::Permanent`], with its own hint for the board member.
    #[error("{0}")]
    EffortRejected(String),
}

/// One provider-neutral model call; the gateway builds everything provider-specific.
#[async_trait]
pub trait ModelCall: Send + Sync {
    async fn complete(&self, call: CompleteCall) -> Result<CompleteReply, ModelCallError>;
}

/// A [`ModelCall`] with scripted answers that records the calls it got.
#[cfg(any(test, feature = "test-util"))]
pub struct FakeModelCall {
    answers: std::sync::Mutex<std::collections::VecDeque<Result<CompleteReply, ModelCallError>>>,
    calls: std::sync::Mutex<Vec<CompleteCall>>,
}

#[cfg(any(test, feature = "test-util"))]
impl FakeModelCall {
    /// Answers the calls in order; once the answers are used up, every call fails as retryable.
    pub fn new(answers: impl IntoIterator<Item = Result<CompleteReply, ModelCallError>>) -> Self {
        Self {
            answers: std::sync::Mutex::new(answers.into_iter().collect()),
            calls: std::sync::Mutex::default(),
        }
    }

    /// Answers every call with `text`.
    pub fn text(text: &str) -> Self {
        Self::new(std::iter::repeat_n(
            Ok(CompleteReply {
                text: text.into(),
                truncated: false,
            }),
            64,
        ))
    }

    /// Replaces the scripted answers.
    pub fn script(&self, answers: impl IntoIterator<Item = Result<CompleteReply, ModelCallError>>) {
        *self.answers.lock().expect("fake lock") = answers.into_iter().collect();
    }

    /// The calls received so far.
    pub fn calls(&self) -> Vec<CompleteCall> {
        self.calls.lock().expect("fake lock").clone()
    }
}

#[cfg(any(test, feature = "test-util"))]
#[async_trait]
impl ModelCall for FakeModelCall {
    async fn complete(&self, call: CompleteCall) -> Result<CompleteReply, ModelCallError> {
        self.calls.lock().expect("fake lock").push(call);
        self.answers
            .lock()
            .expect("fake lock")
            .pop_front()
            .unwrap_or_else(|| Err(ModelCallError::Retryable("no answer scripted".into())))
    }
}
