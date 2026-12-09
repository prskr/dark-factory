//! The minion's metrics (`df.minion.jobs`, `df.minion.tokens`; factory-minion design D7, D9).

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};

use crate::jobs::JobKind;

/// How a job ended (`df.minion.jobs{outcome}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobOutcome {
    /// The output was written or returned.
    Ok,
    /// The call failed.
    Failed,
    /// The output was empty or did not have the required shape.
    RejectedOutput,
    /// Nothing was called: the minion is off.
    Skipped,
}

impl JobOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::RejectedOutput => "rejected_output",
            Self::Skipped => "skipped",
        }
    }
}

/// The instruments of the minion.
#[derive(Debug, Clone)]
pub struct Metrics {
    jobs: Counter<u64>,
    tokens: Counter<u64>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new(&opentelemetry::global::meter("df-minion"))
    }
}

impl Metrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            jobs: meter
                .u64_counter("df.minion.jobs")
                .with_description("Factory minion jobs by job kind and outcome")
                .build(),
            tokens: meter
                .u64_counter("df.minion.tokens")
                .with_description("Tokens used by the factory minion")
                .build(),
        }
    }

    /// Counts one finished job of kind `job`.
    pub fn record_job(&self, job: JobKind, outcome: JobOutcome) {
        self.jobs.add(
            1,
            &[
                KeyValue::new("job", job.name()),
                KeyValue::new("outcome", outcome.as_str()),
            ],
        );
    }

    /// Counts the tokens of one stored usage record. `counts` pair a token type (`input`,
    /// `output`, `cache_read`, `cache_write`) with its count.
    pub fn record_tokens(
        &self,
        job: &str,
        model: &str,
        counts: impl IntoIterator<Item = (&'static str, u64)>,
    ) {
        for (token_type, count) in counts {
            if count > 0 {
                self.tokens.add(
                    count,
                    &[
                        KeyValue::new("job", job.to_owned()),
                        KeyValue::new("model", model.to_owned()),
                        KeyValue::new("token_type", token_type),
                    ],
                );
            }
        }
    }
}
