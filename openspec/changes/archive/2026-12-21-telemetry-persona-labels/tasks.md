# Tasks

The product decisions are recorded in the decisions of design.md (D1–D4).

## 1. Persona handle in `RunContext` (D1, D2)

- [x] 1.1 `df-orchestrator`: add `handle: String` to `PersonaInfo` (`crates/df-orchestrator/src/run_context.rs`) and populate it from `PersonaRecord.handle` in `load_run_context`. Unit test: the loaded context's persona handle matches the seeded persona's handle.

## 2. Persona attribute on run metrics (D2)

- [x] 2.1 `df-agent-channel`: change `Metrics::record()` to accept `persona: &str` alongside `project: &str`; build both `KeyValue`s once and include them in every observation's attribute list (`df.runs.ended`, `df.run.duration`, `df.agent.turns`, `df.agent.tool_calls`, `df.agent.pushes`, `df.agent.runtime.duration`, `df.agent.runtime.rejected`). Update the call site in `session.rs` to pass `&self.rc.persona.handle`. Tests: each instrument's recorded samples carry the expected `persona` value; existing tests updated to pass a persona.
- [x] 2.2 `df-agent-channel`: add `persona` to `record_dropped_events` and `connection` (and thus `ConnectionGuard`), so `df.transcript.dropped_events`, `df.agent.connections` and `df.agent.reconnects` carry `project` and `persona`. Tests: samples carry both attributes; the connection guard decrements with the same attributes it incremented with.
- [x] 2.3 Behavioral tests for the spec scenarios of "Run attribution attributes", using the `df-telemetry` `test-util` metric probe: "Run ended with persona" (a run of a known persona ends and `df.runs.ended{project=...,persona=...,outcome=...}` increases by one), "Reconnect with persona" (`df.agent.reconnects` and `df.agent.connections` carry `project` and `persona`), "Renamed handle" (after the handle changes, a new run's samples carry the new handle).

## 3. Project and persona on `df.agent.tokens` (D3)

- [x] 3.1 `df-db`: add a query `run_metric_labels(pool, run_id) -> Result<Option<(String, String)>, DbError>` in `crates/df-db/src/model_usage.rs` that returns `(project_key, persona_handle)` for a run id by joining `runs → tasks → projects` and `runs → tasks → personas`. Returns `None` when the run does not exist. Test on a seeded database: returns the expected project key and persona handle; returns `None` for an unknown run id. Regenerate `.sqlx/`.
- [x] 3.2 `df-gateway-control`: change the `TokenCounter` trait's `record_tokens` to `record_tokens(&self, project: &str, persona: &str, model: &str, counts: [(&'static str, u64); 4])`. In `UsageRecords::count()` (now `async`), for `UsageCaller::Run(run_id)`, call `run_metric_labels` to resolve project and persona before recording; skip recording (with a warn log line) when it returns `None`. A record for an unknown run is already dropped by `insert_usage` (`Inserted::UnknownRun`); `None` only happens when the run is deleted between insert and resolution. A database error while resolving is logged and the tokens are not counted; the record stays stored and the report still succeeds. `record_minion_tokens` is unchanged. Tests: a stored usage record for a run produces `df.agent.tokens` samples with `project`, `persona`, `model` and `token_type`; a duplicate record does not change the counters; spec scenario "Run deleted before resolution": no sample when the resolution finds no run.
- [x] 3.3 `df-agent-channel`: change `Metrics::record_tokens()` to accept `project: &str` and `persona: &str` and add them as `KeyValue` attributes alongside `model` and `token_type`. Tests: samples carry all four attributes; the `model` bounding (`BoundedLabel`) still applies; the existing "no project" test is updated.
- [x] 3.4 `dark-factory`: update the `UsageTokens` implementation of `TokenCounter` in `crates/dark-factory/src/policy_watch.rs` to pass `project` and `persona` through to `df_agent_channel::Metrics::record_tokens`.
- [x] 3.5 Behavioral test for the spec scenario "Token usage with persona": a gateway usage record for a run of a known persona in a known project is stored and `df.agent.tokens{project=...,persona=...,model=...,token_type=input}` increases by the expected count. Uses the metric probe.

## 4. Docs

- [x] 4.1 Update `docs/content/observability/telemetry.md`: add `persona` to the attribute lists of all run-scoped instruments in the Control plane table; add `project` and `persona` to `df.agent.tokens`; update the note about bounded attributes to mention that `persona` is the operator-defined handle (not sandbox-originated, so not bounded). Verify with `just docs-build`.
