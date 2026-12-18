//! The factory minion: one optional, tool-less model call of the control plane per job kind
//! (`specs/factory-minion/spec.md`, ADR-0064).
//!
//! The crate owns the job kinds with their prompts, the framing of untrusted input, the input
//! caps, the sanitizing of the output and the outbox handlers. It knows no wire API, provider or
//! header: the call goes through the provider-neutral [`ModelCall`], which the gateway answers.

#![cfg_attr(
    test,
    expect(
        clippy::disallowed_methods,
        reason = "test fixtures read and seed the database directly (AGENTS.md, \"Database access\")"
    )
)]

mod call;
mod jobs;
mod metrics;
pub mod outbox;
mod prompt;
pub mod sanitize;
mod service;
mod summary;
#[cfg(test)]
mod testing;

pub use call::{About, Caller, CompleteCall, CompleteReply, ModelCall, ModelCallError};
pub use jobs::JobKind;
pub use metrics::{JobOutcome, Metrics};
pub use service::{Minion, MinionError};
pub use summary::entry_budget;

#[cfg(any(test, feature = "test-util"))]
pub use call::FakeModelCall;
