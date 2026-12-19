# Proposal: context usage bar in run details

## Why

A board member wants to follow how close a run gets to the context window of its harness. Token usage per run (gateway records, `model-usage`) is a sum over all requests and says nothing about how full the window is. ACP has the value: `SessionUpdate::UsageUpdate { used, size }`. `factory-agent` drops it on purpose today (`forward_session_update`, test `a_usage_update_of_the_harness_is_not_forwarded`), because per-turn usage comes from the gateway (ADR-0050). Context usage is a different value and does not conflict with that.

## What Changes

- The runtime forwards the harness's `UsageUpdate` as a new agent message `ContextUsage { used, size }` (new `AgentMessage.body` field, not a transcript event). Updates are coalesced: at most one message every 5 seconds (a held value goes out when the interval is over), and the latest value always at turn end.
- The control plane stores the latest `used` and `size` on the run (`runs.context_used`, `runs.context_size`, both NULL until the first update) and publishes `TaskChanged` (read by the web page only) when the stored value changes.
- The run card (task details and chat details) shows a bar with "used / size, percent" (for example "142k / 200k, 71%") below the model usage. A run without a value shows no bar. A finished run keeps its last value.
- No compaction marker or event. No fallback from gateway records for harnesses that send nothing (design D4).
- The `model-usage` rule "No usage from the runtime" is narrowed to token usage per turn; context usage is a separate value.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-channel`: the `ContextUsage` message, its coalescing and delivery.
- `acp-harness`: the runtime forwards `UsageUpdate` as `ContextUsage`.
- `model-usage`: "No usage from the runtime" does not cover context usage.
- `run-orchestration`: the control plane stores the latest context usage of a run.
- `task-ui`: context bar in the run card.
- `chat-ui`: context bar in the run card of the chat details.
- `fake-acp-agent`: a script step that sends a `usage_update`, for the e2e check.

## Tech Debt

- TD-15 (duplicated run update and publish, `crates/df-db/src/runs.rs`): fixed by task 1.4. Run state changes already publish `RunChanged` in one place (`apply_run_event`); the rest is the single-use wrapper `notify_run`, inlined here, and the entry is deleted.

## Out of Scope

- TD-27 (container-backed tests on remote workers and in sandboxes): Bazel and executor-image infrastructure, unrelated to this change; the change only reads `MODULE.bazel` for the pinned OpenCode version.
- TD-142 (teardown aborted at shutdown leaves the sandbox): needs a leader sweep of ended runs; this change adds one `apply` branch to `session.rs` and does not touch teardown.
- TD-7 (behaviors without a test, `crates/factory-agent/src/tests/`): the change adds tests there for its own behavior only; the untested behaviors the entry lists stay as they are.
- A compaction marker or a history of context usage over time (a chart): not wanted by the board; the bar shows the latest value only.
- Gateway-based fallback for harnesses without `UsageUpdate` (D4): Claude Code and OpenCode send it; Mistral Vibe is unverified and shows no bar if it sends nothing. Follow-up rejected (2026-12-19).
- Other ACP features the runtime ignores (terminals, config options, images, slash commands) and ACP v2 (DF-220).
- Warnings or limits based on the context usage (for example ending a run at 95%). Follow-up rejected (2026-12-19).
