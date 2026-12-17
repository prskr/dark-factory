## Context

See proposal.md - Why. State today:

- `forward_session_update` (`crates/factory-agent/src/runner.rs`) matches the update kinds it translates into transcript events and drops everything else, `UsageUpdate` included. The test `a_usage_update_of_the_harness_is_not_forwarded` pins that.
- `AgentMessage` (`contract/proto/darkfactory/agent/v1/agent.proto`) has bodies up to field 18. `RuntimeTiming` (17) is the precedent for a non-transcript runtime message: it takes its place in the sequence and outbox; the control plane's `session.rs` handles it in `apply`.
- The run card is built from `RunView` (`df-db/src/task_views.rs`) and rendered by `df-web` (`task_pages/view.rs`, `chat_pages/view.rs`). It refreshes on `Notification::RunChanged`.
- `df-harness` (our own in-process agent behind ACP, `crates/df-harness/src/agent.rs`) already emits `UsageUpdate` at each `TurnEnd` (`total_tokens` of the assistant message, window of the model).

## Verified: what the harnesses send

Read from source of the pinned versions (`claude-agent-acp` 0.115.1 from `deploy/images/claude-harness/package.json`, OpenCode 2.5.1 from `MODULE.bazel`). Not run against a live harness; the implementation verifies it with the e2e/fake agent and a manual run (tasks 5.x).

| | `claude-agent-acp` 0.115.1 | `opencode acp` 2.5.1 |
|---|---|---|
| Sends `usage_update` | yes | yes |
| When | during streaming whenever the usage of the last assistant message changes (several per turn, each model call), after a compaction (`used` = post-compaction tokens) and at each `result` (with `cost`) | once at the end of each turn (`turn.rs` `send_usage_update`), with `cost` |
| `used` | input + output + cache read + cache write of the last assistant message (`totalTokens`), i.e. the context as of the last model call | `usage.last.total()`, the last step's total; update skipped when 0 |
| `size` | window of the session's model. Seeded from a per-(backend, model) cache, default `DEFAULT_CONTEXT_WINDOW` = 1,000,000 until a `result.modelUsage` or a background `getContextUsage` reports the real value, then refined. Changes on a model switch (and 1M vs 200K by backend/entitlement) | `model.limit.context` from the model catalog of the cwd; the update is skipped when the model has no known limit |

Consequences: `size` is not constant for a run (model switch, claude's refinement from 1M to the real window after the first result), so the control plane stores the latest pair and does not cache `size` per model. On `claude-agent-acp` the very first updates of a session can carry the 1M default. Both harnesses can skip or delay updates, so "no value" is a normal state.

## Goals / Non-Goals

**Goals:**
- Show the latest context fill of a run, for both harnesses, with no new dependency.
- Keep the wire and the storage minimal: one message, two columns.

**Non-Goals:**
- A history of fill values, a chart, a compaction marker.
- Reconciling the value with gateway usage records (different quantities).

## Decisions

### D1: A new agent message `ContextUsage`, not a transcript event

`message ContextUsage { uint64 used = 1; uint64 size = 2; }` and `ContextUsage context_usage = 19;` in `AgentMessage.body`. A transcript event would put a changing number into the transcript (storage, search, the `transcript-items` change) for a value only the run card reads. Same path as `RuntimeTiming`: sequence, outbox, replay, ack. A control plane that does not know the body keeps the sequence and ignores it (already the rule for unknown bodies), so no version negotiation. `cost` of the ACP update stays dropped (usage and cost come from the gateway).

Alternative: extend `RuntimeTiming` or `RunReport` - rejected, different lifecycle and meaning.

### D2: Runtime coalesces; the control plane stores only the latest

`claude-agent-acp` can send an update on every streamed usage change. The runtime keeps the latest `(used, size)` of the turn and sends a message when at least 5 s passed since the last one, and always the latest value when the turn ends (before `RuntimeTiming{turn}`), so the final value of a turn is never lost and the outbox does not fill with one message per token delta. A value equal to the last one sent is not sent again. `size == 0` or `used > size` is forwarded as is by the runtime and judged by the control plane (D3).

Alternative: send only at turn end - simpler, but a long turn (one hour of tool calls, many model calls) shows nothing. Rejected because following the fill during a run is the goal. The 5 s constant is a runtime constant, not configuration.

### D3: Two nullable columns on `runs`

Migration (additive, one commit reverts it): `ALTER TABLE runs ADD COLUMN context_used BIGINT, ADD COLUMN context_size BIGINT`, both NULL for runs without a value. The channel session applies `ContextUsage` with a checked `UPDATE runs ... WHERE id = $1 AND (context_used, context_size) IS DISTINCT FROM ($2, $3)` in the batch transaction, in `df-db` `runs.rs` (database rules of `AGENTS.md`), and publishes `RunChanged` only when a row changed. A message with `size = 0` is ignored (cannot form a bar); `used` above `size` is stored and shown capped at 100% with the real numbers (a harness can overshoot before compacting). Values are capped to `i64::MAX` on conversion. A run keeps its last value after it ends. A continuation run is a new run row and starts without a value; the card of the earlier run keeps its own.

Alternatives: a table of samples (history is a non-goal), a column on `tasks` (a task has several runs; the card is per run).

### D4: No gateway fallback; no bar without a value

Both harnesses send the update, so a fallback has no user today. A fallback from the latest gateway record (input + cache read + cache write) with the window from the model would need a window per model that Dark Factory does not know (provider model lists carry no window; claude reports 1M or 200K by backend and entitlement) and would show a wrong percentage with a plausible look. A missing bar is honest. Recommendation: add a fallback only when a harness that sends nothing is added, and then with the window from that harness's own configuration.

For `claude-agent-acp` the first updates of a session may carry the 1M default before the real window is learned. Accepted: the first `result` corrects it within the first turn; documenting it in the card tooltip is not planned.

### D5: Rendering

In the run card below the usage table: a label "Context", a bar (`<progress>`-like element styled with the existing tokens, `role="meter"`, `aria-valuenow/min/max`) and text "142k / 200k, 71%" using the existing compact k/M formatter, exact numbers as tooltip. Percent is `round(used / size * 100)` capped at 100. Bar color follows the usual thresholds of the design tokens (neutral below 80%, warning from 80%, danger from 95%); no other behaviour. Same rendering function for task details and chat details (both use `RunView`). `RunView` gets `context: Option<ContextUsage>` read in the existing runs query. Live refresh uses `RunChanged`, as the token table does.

### D6: ADR

A short ADR records that context fill comes from the harness (display only) while usage stays gateway-only; it relates to ADR-0050. Number: the next free one after checking all `origin` branches (open changes claim numbers).

## Risks / Trade-offs

- [Harness semantics differ: claude counts the last call's input+output+cache, opencode the last step's total] -> "used" is the harness's own view; the card says "Context", not "tokens". Percent comparable within a run only.
- [Update flood from claude] -> coalescing in the runtime (D2); a table of samples is not kept.
- [Wrong `size` early in a claude session (1M default)] -> accepted (D4).
- [Harnesses that never send it] -> no bar; no error.
- [Old runtime, new control plane or the reverse] -> unknown bodies are ignored by sequence rules; old rows have NULL columns.

## Migration Plan

Additive migration; deploy the control plane first, then the runtimes (new image); an old control plane ignores the new body. Rollback: revert the commit; the columns stay unused or are dropped by a revert migration. No data to migrate.

## Open Questions

None blocking. The 5 s interval and the color thresholds are small, reversible constants.
