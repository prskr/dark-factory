//! Run metrics derived from the agent messages the control plane persists
//! (`specs/telemetry/spec.md`, design D4, D5).
//!
//! `persist_batch` collects [`Observation`]s while it applies messages and the session records
//! them after the transaction committed, so a replayed message or a rolled-back batch never
//! counts. Recording is best-effort: a crash between commit and recording loses the sample.
//!
//! Attribute values that come from the sandbox are enum names or go through [`BoundedLabel`].

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use df_core::ContinuationSummary;

use crate::summary::SummarySource;
use df_proto::agent::v1::{PushStatus, PushTarget, RunOutcome, RuntimeOperation};
use df_proto::transcript::v1::{StopReason, ToolCallStatus, ToolKind, ToolOrigin};
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram, Meter, UpDownCounter};

/// Longest `model` label value in bytes.
const MODEL_MAX_BYTES: usize = 64;
/// Distinct `model` values per process; further ones are recorded as [`OVERFLOW_LABEL`].
const MODEL_MAX_VALUES: usize = 32;
const OVERFLOW_LABEL: &str = "other";
/// Longest plausible runtime operation; longer (and zero) durations are counted as rejected.
const MAX_RUNTIME_DURATION: Duration = Duration::from_hours(168);

/// Run durations: minutes to a day.
const RUN_DURATION_BOUNDS: [f64; 12] = [
    30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 3600.0, 7200.0, 14400.0, 28800.0, 86400.0,
];
/// Runtime operations: tens of milliseconds to hours.
const RUNTIME_DURATION_BOUNDS: [f64; 16] = [
    0.01, 0.05, 0.1, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0,
    7200.0,
];

/// Continuation summaries: from a few KiB to the 64 KiB cap.
const SUMMARY_BYTES_BOUNDS: [f64; 8] = [
    1024.0, 4096.0, 8192.0, 16384.0, 32768.0, 49152.0, 65535.0, 65536.0,
];
/// Entries left out of a continuation summary.
const DROPPED_ENTRIES_BOUNDS: [f64; 8] = [0.0, 1.0, 5.0, 10.0, 50.0, 100.0, 500.0, 1000.0];

/// Something a persisted message says happened.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Observation {
    RunEnded {
        outcome: RunOutcome,
        duration: Duration,
    },
    Turn {
        stop_reason: StopReason,
    },
    /// A turn ended without a Completion and nothing else continues the task (a stall, design D6
    /// of `wake-parent-on-stopped-subtask`); `model` is the model of the run's persona, read from
    /// the database.
    Stall {
        model: String,
    },
    ToolCall {
        kind: ToolKind,
        origin: ToolOrigin,
        status: ToolCallStatus,
    },
    Push {
        target: PushTarget,
        status: PushStatus,
    },
    Runtime {
        operation: RuntimeOperation,
        duration: Duration,
        ok: bool,
    },
}

/// The instruments of the agent channel. Created from the global meter provider, which the
/// binary registers before the channel starts; without one they do nothing.
#[derive(Debug)]
pub struct Metrics {
    runs_ended: Counter<u64>,
    run_duration: Histogram<f64>,
    turns: Counter<u64>,
    stalls: Counter<u64>,
    tokens: Counter<u64>,
    tool_calls: Counter<u64>,
    pushes: Counter<u64>,
    runtime_duration: Histogram<f64>,
    runtime_rejected: Counter<u64>,
    connections: UpDownCounter<i64>,
    reconnects: Counter<u64>,
    deltas: Counter<u64>,
    delta_bytes: Counter<u64>,
    dropped_events: Counter<u64>,
    continuation_summaries: Counter<u64>,
    continuation_summary_bytes: Histogram<u64>,
    continuation_dropped_entries: Histogram<u64>,
    models: BoundedLabel,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new(&opentelemetry::global::meter("df-agent-channel"))
    }
}

impl Metrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            runs_ended: meter
                .u64_counter("df.runs.ended")
                .with_description("Runs that ended")
                .build(),
            run_duration: meter
                .f64_histogram("df.run.duration")
                .with_unit("s")
                .with_description("Time from the start of a run to its report")
                .with_boundaries(RUN_DURATION_BOUNDS.to_vec())
                .build(),
            turns: meter
                .u64_counter("df.agent.turns")
                .with_description("Agent turns that ended")
                .build(),
            stalls: meter
                .u64_counter("df.agent.stalls")
                .with_description(
                    "Turns that ended without a Completion while nothing else continues the task",
                )
                .build(),
            tokens: meter
                .u64_counter("df.agent.tokens")
                .with_description("Tokens used by the agent")
                .build(),
            tool_calls: meter
                .u64_counter("df.agent.tool_calls")
                .with_description("Tool calls that reached a terminal status")
                .build(),
            pushes: meter
                .u64_counter("df.agent.pushes")
                .with_description("Push attempts of the runtime")
                .build(),
            runtime_duration: meter
                .f64_histogram("df.agent.runtime.duration")
                .with_unit("s")
                .with_description("Duration of runtime operations, measured by the runtime")
                .with_boundaries(RUNTIME_DURATION_BOUNDS.to_vec())
                .build(),
            runtime_rejected: meter
                .u64_counter("df.agent.runtime.rejected")
                .with_description("Runtime timings with an implausible duration")
                .build(),
            connections: meter
                .i64_up_down_counter("df.agent.connections")
                .with_description("Open agent channel streams")
                .build(),
            reconnects: meter
                .u64_counter("df.agent.reconnects")
                .with_description("Streams of runs that had a stream before")
                .build(),
            deltas: meter
                .u64_counter("df.transcript.deltas")
                .with_description("Live text notifications published for streaming items")
                .build(),
            delta_bytes: meter
                .u64_counter("df.transcript.delta_bytes")
                .with_unit("By")
                .with_description("Text bytes in the live text notifications")
                .build(),
            dropped_events: meter
                .u64_counter("df.transcript.dropped_events")
                .with_description("Runtime transcript events dropped instead of stored")
                .build(),
            continuation_summaries: meter
                .u64_counter("df.continuation.summaries")
                .with_description("Continuation summaries sent in an Assign")
                .build(),
            continuation_summary_bytes: meter
                .u64_histogram("df.continuation.summary_bytes")
                .with_unit("By")
                .with_description("Size of the continuation summaries sent in an Assign")
                .with_boundaries(SUMMARY_BYTES_BOUNDS.to_vec())
                .build(),
            continuation_dropped_entries: meter
                .u64_histogram("df.continuation.dropped_entries")
                .with_description("Entries a continuation summary left out to fit its size cap")
                .with_boundaries(DROPPED_ENTRIES_BOUNDS.to_vec())
                .build(),
            models: BoundedLabel::new(MODEL_MAX_VALUES, MODEL_MAX_BYTES),
        }
    }

    /// Records a continuation summary of `bytes` that left out `dropped` entries: built with
    /// `strategy` from `source`.
    pub(crate) fn record_continuation(
        &self,
        strategy: ContinuationSummary,
        source: SummarySource,
        bytes: usize,
        dropped: usize,
    ) {
        let strategy_attr = KeyValue::new("strategy", strategy.as_str());
        self.continuation_summaries.add(
            1,
            &[
                strategy_attr.clone(),
                KeyValue::new("source", source.as_str()),
            ],
        );
        let to_u64 = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        self.continuation_summary_bytes
            .record(to_u64(bytes), std::slice::from_ref(&strategy_attr));
        self.continuation_dropped_entries
            .record(to_u64(dropped), std::slice::from_ref(&strategy_attr));
    }

    /// Records `observations` of a run of `project` and `persona`.
    pub(crate) fn record(&self, project: &str, persona: &str, observations: &[Observation]) {
        let project = KeyValue::new("project", project.to_string());
        let persona = KeyValue::new("persona", persona.to_string());
        for observation in observations {
            match observation {
                Observation::RunEnded { outcome, duration } => {
                    let attrs = [project.clone(), persona.clone(), outcome_attr(*outcome)];
                    self.runs_ended.add(1, &attrs);
                    self.run_duration.record(duration.as_secs_f64(), &attrs);
                }
                Observation::Turn { stop_reason } => {
                    let reason = label(stop_reason.as_str_name(), "STOP_REASON_");
                    self.turns.add(
                        1,
                        &[
                            project.clone(),
                            persona.clone(),
                            KeyValue::new("stop_reason", reason),
                        ],
                    );
                }
                Observation::Stall { model } => {
                    self.stalls.add(
                        1,
                        &[
                            project.clone(),
                            persona.clone(),
                            KeyValue::new("model", self.models.map(model)),
                        ],
                    );
                }
                Observation::ToolCall {
                    kind,
                    origin,
                    status,
                } => self.tool_calls.add(
                    1,
                    &[
                        project.clone(),
                        persona.clone(),
                        KeyValue::new("kind", label(kind.as_str_name(), "TOOL_KIND_")),
                        KeyValue::new("origin", label(origin.as_str_name(), "TOOL_ORIGIN_")),
                        KeyValue::new("status", label(status.as_str_name(), "TOOL_CALL_STATUS_")),
                    ],
                ),
                Observation::Push { target, status } => self.pushes.add(
                    1,
                    &[
                        project.clone(),
                        persona.clone(),
                        KeyValue::new("target", label(target.as_str_name(), "PUSH_TARGET_")),
                        KeyValue::new("status", label(status.as_str_name(), "PUSH_STATUS_")),
                    ],
                ),
                Observation::Runtime {
                    operation,
                    duration,
                    ok,
                } => self.record_runtime(&project, &persona, *operation, *duration, *ok),
            }
        }
    }

    /// Counts `count` live text notifications with `bytes` of text (`df.transcript.deltas`,
    /// `df.transcript.delta_bytes`).
    pub(crate) fn record_deltas(&self, count: u64, bytes: u64) {
        self.deltas.add(count, &[]);
        self.delta_bytes.add(bytes, &[]);
    }

    /// Counts `count` runtime events of an ended run that were dropped
    /// (`df.transcript.dropped_events`).
    pub(crate) fn record_dropped_events(
        &self,
        project: &str,
        persona: &str,
        reason: &'static str,
        count: u64,
    ) {
        self.dropped_events.add(
            count,
            &[
                KeyValue::new("project", project.to_string()),
                KeyValue::new("persona", persona.to_string()),
                KeyValue::new("reason", reason),
            ],
        );
    }

    /// Records the token counts of one stored gateway usage record (`df.agent.tokens`). The
    /// model is a bounded label; `counts` pair a token type (`input`, `output`, `cache_read`,
    /// `cache_write`) with its count.
    pub fn record_tokens(
        &self,
        project: &str,
        persona: &str,
        model: &str,
        counts: impl IntoIterator<Item = (&'static str, u64)>,
    ) {
        let project = KeyValue::new("project", project.to_string());
        let persona = KeyValue::new("persona", persona.to_string());
        let model = KeyValue::new("model", self.models.map(model));
        for (token_type, count) in counts {
            if count > 0 {
                self.tokens.add(
                    count,
                    &[
                        project.clone(),
                        persona.clone(),
                        model.clone(),
                        KeyValue::new("token_type", token_type),
                    ],
                );
            }
        }
    }

    fn record_runtime(
        &self,
        project: &KeyValue,
        persona: &KeyValue,
        operation: RuntimeOperation,
        duration: Duration,
        ok: bool,
    ) {
        let operation = KeyValue::new(
            "operation",
            label(operation.as_str_name(), "RUNTIME_OPERATION_"),
        );
        if duration.is_zero() || duration > MAX_RUNTIME_DURATION {
            self.runtime_rejected
                .add(1, &[project.clone(), persona.clone(), operation]);
            return;
        }
        let result = if ok { "ok" } else { "error" };
        self.runtime_duration.record(
            duration.as_secs_f64(),
            &[
                project.clone(),
                persona.clone(),
                operation,
                KeyValue::new("result", result),
            ],
        );
    }

    /// Counts an open stream of a run of `project` and `persona` until the guard is dropped;
    /// `reconnect` if the run had a stream before.
    pub(crate) fn connection(
        &self,
        project: &str,
        persona: &str,
        reconnect: bool,
    ) -> ConnectionGuard {
        let attrs = vec![
            KeyValue::new("project", project.to_string()),
            KeyValue::new("persona", persona.to_string()),
        ];
        self.connections.add(1, &attrs);
        if reconnect {
            self.reconnects.add(1, &attrs);
        }
        ConnectionGuard {
            connections: self.connections.clone(),
            attrs,
        }
    }
}

/// Decrements `df.agent.connections` when the stream ends.
#[derive(Debug)]
pub(crate) struct ConnectionGuard {
    connections: UpDownCounter<i64>,
    attrs: Vec<KeyValue>,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.connections.add(-1, &self.attrs);
    }
}

fn outcome_attr(outcome: RunOutcome) -> KeyValue {
    KeyValue::new("outcome", label(outcome.as_str_name(), "RUN_OUTCOME_"))
}

/// The lower-case enum value name without its type prefix, e.g. `end_turn`.
pub(crate) fn label(name: &str, prefix: &str) -> String {
    name.strip_prefix(prefix).unwrap_or(name).to_lowercase()
}

/// Maps free-form values from the sandbox to a bounded set: values are cut to `max_bytes` and
/// after `capacity` distinct values everything new becomes `other`.
#[derive(Debug)]
struct BoundedLabel {
    seen: Mutex<HashSet<String>>,
    capacity: usize,
    max_bytes: usize,
}

impl BoundedLabel {
    fn new(capacity: usize, max_bytes: usize) -> Self {
        Self {
            seen: Mutex::new(HashSet::new()),
            capacity,
            max_bytes,
        }
    }

    fn map(&self, value: &str) -> String {
        let cut = (0..=self.max_bytes.min(value.len()))
            .rev()
            .find(|i| value.is_char_boundary(*i))
            .unwrap_or(0);
        let value = &value[..cut];
        if value.is_empty() {
            return "unspecified".to_string();
        }
        // A poisoned lock only means another thread panicked while holding it; the set is fine.
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.contains(value) {
            value.to_string()
        } else if seen.len() < self.capacity {
            seen.insert(value.to_string());
            value.to_string()
        } else {
            OVERFLOW_LABEL.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use df_telemetry::testing::Probe;

    use super::*;

    #[test]
    fn bounded_label_truncates_and_caps_distinct_values() {
        let label = BoundedLabel::new(2, 4);
        assert_eq!(label.map("abcdefgh"), "abcd");
        assert_eq!(label.map("abcdzzzz"), "abcd");
        assert_eq!(label.map("b"), "b");
        assert_eq!(label.map("c"), "other");
        assert_eq!(label.map("abcd"), "abcd");
        assert_eq!(label.map(""), "unspecified");
    }

    #[test]
    fn bounded_label_cuts_on_a_char_boundary() {
        let label = BoundedLabel::new(2, 4);
        // "é" is two bytes: the cut at byte 4 would split the second one.
        assert_eq!(label.map("aaéé"), "aaé");
    }

    #[test]
    fn stored_usage_records_count_tokens_per_type_with_project_and_persona() {
        let probe = Probe::new();
        Metrics::new(&probe.meter()).record_tokens(
            "DF",
            "reviewer",
            "claude-sonnet-5-5",
            [("input", 100), ("output", 20), ("cache_read", 0)],
        );
        let base = [
            ("project", "DF"),
            ("persona", "reviewer"),
            ("model", "claude-sonnet-5-5"),
        ];
        assert_eq!(
            probe.total(
                "df.agent.tokens",
                &[base[0], base[1], base[2], ("token_type", "input")]
            ),
            100.0
        );
        assert_eq!(
            probe.total(
                "df.agent.tokens",
                &[base[0], base[1], base[2], ("token_type", "output")]
            ),
            20.0
        );
        assert_eq!(
            probe.total("df.agent.tokens", &[("token_type", "cache_read")]),
            0.0
        );
    }

    #[test]
    fn model_flood_stays_bounded() {
        let probe = Probe::new();
        let metrics = Metrics::new(&probe.meter());
        for i in 0..100 {
            metrics.record_tokens("DF", "reviewer", &format!("model-{i}"), [("input", 1)]);
        }
        assert_eq!(
            probe.values("df.agent.tokens", "model").len(),
            MODEL_MAX_VALUES + 1
        );
    }

    #[test]
    fn run_end_counts_outcome_and_duration_with_persona() {
        let probe = Probe::new();
        Metrics::new(&probe.meter()).record(
            "DF",
            "implementer",
            &[Observation::RunEnded {
                outcome: RunOutcome::Completed,
                duration: Duration::from_secs(90),
            }],
        );
        let attrs = [
            ("project", "DF"),
            ("persona", "implementer"),
            ("outcome", "completed"),
        ];
        assert_eq!(probe.total("df.runs.ended", &attrs), 1.0);
        assert_eq!(probe.total("df.run.duration", &attrs), 1.0);
    }

    #[test]
    fn tool_calls_and_pushes_use_enum_names_with_persona() {
        let probe = Probe::new();
        Metrics::new(&probe.meter()).record(
            "DF",
            "implementer",
            &[
                Observation::ToolCall {
                    kind: ToolKind::Execute,
                    origin: ToolOrigin::Harness,
                    status: ToolCallStatus::Completed,
                },
                Observation::Push {
                    target: PushTarget::TaskBranch,
                    status: PushStatus::RejectedNonFastForward,
                },
            ],
        );
        let call = [
            ("project", "DF"),
            ("persona", "implementer"),
            ("kind", "execute"),
            ("origin", "harness"),
            ("status", "completed"),
        ];
        assert_eq!(probe.total("df.agent.tool_calls", &call), 1.0);
        let push = [
            ("project", "DF"),
            ("persona", "implementer"),
            ("target", "task_branch"),
            ("status", "rejected_non_fast_forward"),
        ];
        assert_eq!(probe.total("df.agent.pushes", &push), 1.0);
    }

    #[test]
    fn implausible_runtime_durations_are_rejected() {
        let probe = Probe::new();
        let timing = |duration_ms| Observation::Runtime {
            operation: RuntimeOperation::Turn,
            duration: Duration::from_millis(duration_ms),
            ok: true,
        };
        Metrics::new(&probe.meter()).record(
            "DF",
            "implementer",
            &[
                timing(1500),
                timing(0),
                timing(30 * 24 * 60 * 60 * 1000),
                Observation::Runtime {
                    operation: RuntimeOperation::Push,
                    duration: Duration::from_millis(20),
                    ok: false,
                },
            ],
        );
        let turn = [
            ("project", "DF"),
            ("persona", "implementer"),
            ("operation", "turn"),
        ];
        assert_eq!(probe.total("df.agent.runtime.duration", &turn), 1.0);
        assert_eq!(probe.total("df.agent.runtime.rejected", &turn), 2.0);
        assert_eq!(
            probe.total(
                "df.agent.runtime.duration",
                &[
                    ("project", "DF"),
                    ("persona", "implementer"),
                    ("operation", "push"),
                    ("result", "error")
                ]
            ),
            1.0
        );
    }

    #[test]
    fn connections_are_balanced_and_reconnects_counted_with_persona() {
        let probe = Probe::new();
        let metrics = Metrics::new(&probe.meter());
        let attrs = [("project", "DF"), ("persona", "reviewer")];
        let first = metrics.connection("DF", "reviewer", false);
        drop(first);
        let second = metrics.connection("DF", "reviewer", true);
        assert_eq!(probe.total("df.agent.connections", &attrs), 1.0);
        drop(second);
        assert_eq!(probe.total("df.agent.connections", &attrs), 0.0);
        assert_eq!(probe.total("df.agent.reconnects", &attrs), 1.0);
    }

    #[test]
    fn dropped_events_carry_project_and_persona() {
        let probe = Probe::new();
        Metrics::new(&probe.meter()).record_dropped_events("DF", "reviewer", "run_ended", 3);
        assert_eq!(
            probe.total(
                "df.transcript.dropped_events",
                &[
                    ("project", "DF"),
                    ("persona", "reviewer"),
                    ("reason", "run_ended")
                ]
            ),
            3.0
        );
    }
}
