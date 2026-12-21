# Design

## Context

- Run metrics are recorded in `crates/df-agent-channel/src/session.rs:623` via `self.ctx.metrics.record(&self.rc.project.key, &persisted.observations)`. The `RunContext` (`crates/df-orchestrator/src/run_context.rs:62`) already carries `persona: PersonaInfo` alongside `project: ProjectInfo`, loaded once per stream by `load_run_context`.
- `PersonaInfo` (`crates/df-orchestrator/src/run_context.rs:47`) has `id`, `display_name`, `system_prompt`, `harness`, `model`, `model_provider_id` and `signing_public_key` — but not `handle`. The handle is available in `PersonaRecord` (`crates/df-db/src/catalog.rs:136`) which `load_run_context` already fetches via `catalog::get_persona`.
- Token metrics (`df.agent.tokens`) are recorded in `crates/df-gateway-control/src/usage_records.rs`. The gateway sends usage records with `UsageCaller::Run(run_id)` — only a UUID. The control plane's `count()` method calls `TokenCounter::record_tokens(model, counts)` with no project or persona. The `model_usage` table stores `run_id` for run callers; `runs.task_id → tasks.project_id` and `tasks.persona_id` link to the project and persona.
- The `TokenCounter` trait (`crates/df-gateway-control/src/usage_records.rs:17`) has `record_tokens(model, counts)` and `record_minion_tokens(job, model, counts)`. Its implementation `UsageTokens` lives in `crates/dark-factory/src/policy_watch.rs:27` and forwards to `df_agent_channel::Metrics::record_tokens` and `df_minion::Metrics::record_tokens`.
- `df_minion::Metrics::record_tokens` (`crates/df-minion/src/metrics.rs:72`) already takes a `job` parameter and adds it as a `KeyValue` attribute — the pattern for adding attributes to token metrics already exists.
- The gateway's policy snapshot `Sandbox` struct (`crates/df-gateway/src/policy.rs:94`) carries `persona_id` (UUID string) and `project_key`, but the telemetry spec (`openspec/specs/telemetry/spec.md`) explicitly states "Models, hosts and runs SHALL NOT be attributes" for gateway inference metrics. The gateway is the wrong layer for persona analytics.
- The glossary defines **Handle** as "The short, unique name that identifies a persona to humans and agents" and says _Avoid_: Persona name, username, slug. The handle is the right label value.
- Tech debt `TD-142` touches `crates/df-agent-channel/src/session.rs` (teardown at shutdown) but is unrelated to metrics recording.

## Goals / Non-Goals

**Goals:**

- Operators can filter every run-scoped metric by persona handle.
- Operators can attribute token usage to a project and persona.
- The persona label uses the handle (stable, unique, lowercase, operator-defined), keeping cardinality small.

**Non-Goals:**

- Gateway metric attributes for persona or project: rejected (wrong layer, spec forbids it).
- A bounding mechanism for the `persona` label: rejected (personas are operator-defined and few).
- Persona on minion metrics: rejected (the minion is not a persona; `job` already distinguishes its work).
- Per-task or per-run attributes: rejected (forbidden by the telemetry spec).

## Decisions

### D1 — Persona label value: the handle

The `persona` attribute carries the persona **handle** (e.g. `reviewer`, `implementer`), not the display name and not the UUID. The handle is stable, unique, lowercase `[a-z0-9-]`, operator-defined and short — exactly what the glossary prescribes for identifying a persona to humans. Display names can change and may contain spaces or special characters; UUIDs are opaque and operator-unfriendly.

Alternative: display name. Rejected: not unique, can change, may contain characters that need escaping in Prometheus labels.

Alternative: UUID. Rejected: opaque, hard to use in dashboards and alerts.

### D2 — Run metrics: pass persona through `Metrics::record()`

`PersonaInfo` gains `handle: String`, populated from `PersonaRecord.handle` in `load_run_context`. `Metrics::record()` changes signature from `record(&self, project: &str, observations: &[Observation])` to `record(&self, project: &str, persona: &str, observations: &[Observation])`. The `project` and `persona` `KeyValue`s are built once and cloned into each observation's attribute list, same as `project` is today. The call site in `session.rs:623` passes `&self.rc.persona.handle`.

The same two attributes are added to `record_dropped_events` and `connection` (which builds the `ConnectionGuard` attributes), so `df.transcript.dropped_events`, `df.agent.connections` and `df.agent.reconnects` also carry `persona`.

### D3 — Token metrics: resolve project and persona from the run id

When `UsageRecords::count()` processes a `UsageCaller::Run(run_id)`, it resolves the project key and persona handle with a single query joining `runs → tasks → projects` and `runs → tasks → personas`:

```sql
SELECT p.key, pe.handle
FROM runs r
JOIN tasks t ON t.id = r.task_id
JOIN projects p ON p.id = t.project_id
JOIN personas pe ON pe.id = t.persona_id
WHERE r.id = $1
```

This query lives in `df-db` (per the database access rule: every query lives in the `df-db` module of the table it touches — here `model_usage.rs` since it serves the usage recording path). It runs once per newly stored usage record (only on `Inserted::New`), not per scrape and not per duplicate.

Token counting stays best-effort, like run metrics: if the query finds no run (the run was deleted after the insert) or fails, the control plane logs a warning and does not count the tokens. The usage record stays stored and the report still succeeds, so the gateway does not resend it. Counting the tokens without `project` and `persona` instead would mix two label sets in one series family.

The `TokenCounter` trait gains `project` and `persona` parameters:

```rust
fn record_tokens(&self, project: &str, persona: &str, model: &str, counts: [(&'static str, u64); 4]);
```

`record_minion_tokens` is unchanged — the minion is not a persona and its metrics keep their existing attributes.

**Two-phase processing (review finding):** `UsageRecords::report()` inserts all records of a batch first, then resolves labels and counts tokens in a second pass. A slow label lookup must not delay the persistence of further records in the same batch: if the extra wait consumed the gateway's attempt budget, the gateway would retry the whole batch and records not yet inserted could be lost when the buffer fills. Counting is best-effort and happens after every insert has committed.

Alternative: extend the gateway's usage record proto to carry project and persona. Rejected: the gateway only knows the persona UUID (not the handle), the proto change touches the wire contract for no benefit, and the control plane already has all the data.

Alternative: JOIN in the `insert_run_usage` SQL itself. Rejected: `INSERT ... RETURNING` can only return inserted columns; a CTE that also selects the project/persona would complicate the query significantly for no gain over a simple follow-up SELECT.

### D4 — Gateway metrics unchanged

No gateway instrument gains a `persona` or `project` attribute. The gateway is infrastructure-level; the spec's exclusion of runs, models and hosts from gateway attributes is a deliberate security posture. Persona analytics are a control-plane concern.

## Risks / Trade-offs

- [Cardinality growth from the persona label] → Personas are a short, operator-defined list per instance; handles are bounded `[a-z0-9-]` strings. No bounding mechanism needed, unlike `model` which originates from the sandbox.
- [Extra query per usage record] → One small indexed JOIN per newly stored usage record. Usage records are not high-frequency; the query runs only on `Inserted::New`, never for duplicates.
- [Persona handle changes over time] → The handle is read live from the `personas` table at recording time, same as `project` key is today. If an operator renames a handle, new samples use the new handle; old samples keep the old one. Accepted: matches how `project` already behaves.

## Migration Plan

No database migration. No protobuf changes. No configuration changes. The change is purely additive to metric attributes; existing dashboards and alerts that do not reference `persona` are unaffected.
