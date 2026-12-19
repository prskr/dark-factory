# ADR-0085: Context usage comes from the harness, usage stays gateway-only

- **Status:** Proposed (change `acp-context-usage-bar`)
- **Date:** 2026-12-18
- **Related:** [ADR-0050](0050-model-traffic-and-usage-only-through-the-gateway.md), [ADR-0079](0079-the-transcript-stores-items-chunks-are-only-live.md)

## Context

A board member watching a run wants to know how full the harness's context window is: a run near the limit is about to compact or fail. The gateway cannot tell. It sees tokens per request, not the window of the model or what the harness keeps in it. The harness knows both and reports them as the ACP `usage_update` (`used`, `size`, optional `cost`). The runtime dropped these updates until now, because ADR-0050 moved usage and cost to the gateway's records.

The two figures differ in meaning. Usage is the sum of tokens of requests; the context usage is the harness's own view of the last call, and its `size` can change within a run (model switch, a refined window).

## Decision

- The runtime forwards `usage_update` as its own agent message, `ContextUsage { used, size }`. `cost` stays dropped. It is not a transcript event (ADR-0079): a number that changes during a turn has no place in the stored items.
- The runtime coalesces: at most one message per 5 s, the held latest value sent by timer, and always the latest value at the end of a turn before `RuntimeTiming`.
- The control plane stores the latest pair on the run (`runs.context_used`, `runs.context_size`), ignores `size` 0 and publishes `TaskChanged` only when the stored pair changed.
- The run card shows the pair as a display value ("Context"). Nothing computes usage, cost or a limit from it. Usage and cost stay gateway-only (ADR-0050).
- A run without a reported value shows no bar. There is no fallback from gateway records: Dark Factory does not know the window of a model.

## Consequences

- A harness that sends `usage_update` (Claude Code, OpenCode) gets a bar with no per-harness code. A harness that does not send it shows none.
- The percentage is comparable within a run only; harnesses count differently.
- Two columns on `runs` and one message of the agent channel; an older control plane ignores the unknown body.

## Alternatives considered

- **A transcript event:** rejected. It would store and index a value only the run card reads.
- **Context usage from gateway records:** rejected. The window per model is unknown, so the percentage would look right and be wrong.
- **Forwarding every update:** rejected. Claude can send one per streamed usage change; the outbox would fill with values nobody reads.
- **A table of samples:** rejected. A history is not needed.
