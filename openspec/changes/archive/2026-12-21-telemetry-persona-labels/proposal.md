# Proposal

## Why

With several personas per project (for example a coordinator, an implementer and a reviewer), operators cannot see from the metrics which persona runs how often, how long, with which outcome, or how many tokens it uses. That is the main question when tuning personas or choosing a model per persona. The run instruments (`df.runs.ended`, `df.run.duration`, `df.agent.turns`, `df.agent.tool_calls`, `df.agent.pushes`) carry only `project` and `outcome`/`kind`/`status`, and `df.agent.tokens` carries only `model` and `token_type` — no `project`, no `persona`.

## What Changes

- **Persona on run instruments:** every run-scoped instrument of the control plane gains a `persona` attribute carrying the persona's **handle** (the short, unique, lowercase name from the glossary, not the display name and not the UUID). This covers `df.runs.ended`, `df.run.duration`, `df.agent.turns`, `df.agent.tool_calls`, `df.agent.pushes`, `df.agent.runtime.duration`, `df.agent.runtime.rejected`, `df.agent.connections`, `df.agent.reconnects` and `df.transcript.dropped_events`. The `RunContext` already carries the persona at the recording site; `PersonaInfo` gains the `handle` field, which is currently loaded but not copied.
- **Project and persona on `df.agent.tokens`:** the token counter gains `project` (project key) and `persona` (persona handle) attributes. The control plane resolves them from the usage record's `run_id` by joining `runs → tasks → projects` and `runs → tasks → personas` when the usage record is stored. The gateway is not involved: it sends only `run_id` today, and the telemetry spec explicitly keeps runs, models and hosts out of gateway metric attributes.
- **Gateway metrics unchanged:** `df.gateway.inference.*` and the other gateway instruments keep their current attributes. The gateway is infrastructure-level (proxy decisions, bytes, wire APIs); persona analytics belong in the control plane where the domain model lives. The spec's exclusion of runs/models/hosts from gateway attributes is a deliberate security posture and stays.
- **Cardinality:** personas are a short, operator-defined list per instance and handles are bounded `[a-z0-9-]` strings, so the added cardinality is small. No bounding mechanism (like the one for `model`) is needed.

## Capabilities

### Modified Capabilities

- `telemetry`: new requirement "Run attribution attributes" (every run-scoped instrument carries `project` and `persona`; gateway and minion instruments do not carry `persona`); new requirement "Token attribution" (`df.agent.tokens` carries `project` and `persona`, resolved by the control plane from the run of the usage record); "Best-effort run metrics" refers to the new requirement instead of defining `project` itself. The instrument tables keep their instrument-specific attributes.

## Impact

- `df-orchestrator`: `PersonaInfo` gains `handle: String`, populated from `PersonaRecord.handle` in `load_run_context` (`crates/df-orchestrator/src/run_context.rs`).
- `df-agent-channel`: `Metrics::record()` and `Metrics::record_tokens()` accept a `persona` (and `project` for tokens) parameter and add it as a `KeyValue` attribute; the call site in `session.rs` passes `self.rc.persona.handle`; `record_dropped_events` and `connection` also gain the persona attribute (`crates/df-agent-channel/src/metrics.rs`, `crates/df-agent-channel/src/session.rs`).
- `df-gateway-control`: the `TokenCounter` trait gains `project` and `persona` parameters; `UsageRecords::count()` resolves them from the run id (`crates/df-gateway-control/src/usage_records.rs`).
- `df-db`: a query that resolves project key and persona handle for a run id (`crates/df-db/src/model_usage.rs` or `crates/df-db/src/runs.rs`).
- `dark-factory`: the `UsageTokens` implementation of `TokenCounter` passes the new parameters through (`crates/dark-factory/src/policy_watch.rs`).
- Docs: `docs/content/observability/telemetry.md` instrument tables.
- Tech debt: `TD-142` (`crates/df-agent-channel/src/session.rs`) is unrelated to metrics and stays untouched.
- Domain model: unchanged. `handle` is already defined in `product/GLOSSARY.md`; no new terms and no ADRs.

## Out of Scope

- Gateway metric attributes for persona or project: rejected; the gateway is the wrong layer and the spec deliberately excludes runs, models and hosts from gateway attributes.
- A bounding mechanism for the `persona` label (like `BoundedLabel` for `model`): rejected; personas are operator-defined and few, unlike model ids that originate from the sandbox.
- Persona on `df.minion.tokens` or `df.minion.jobs`: the minion is a single control-plane component, not a persona; its `job` attribute already distinguishes its work.
- Per-task or per-run metric attributes: rejected; run ids and task keys are explicitly forbidden as metric attributes by the telemetry spec.
