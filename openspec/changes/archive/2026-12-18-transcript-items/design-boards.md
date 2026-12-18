# Design boards: transcript-items

- Status: approved (2026-12-17)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Diffs / Transcript · interrupted and truncated | `/tasks/<key>` | manual seed (not built): run #1 with an agent message, a tool group with Read `src/cart/lines.ts` (completed) and Edited `src/cart/total.ts` (interrupted), interrupted by Peter Kurfer; run #2 with a message cut at the 1 MiB cap and a message interrupted while streaming, interrupted by Peter Kurfer; run #3 `sandbox_lost` with detail "pod df-run-3 was evicted (node shutdown)" while a message streams. Partial board: transcript only | 1440 |
| Tasks - Diffs / Phone · interrupted turn | `/tasks/<key>` | manual seed (not built): task DF-12 `running` (an interrupt changes no status); an agent message, then a thought interrupted while streaming, interrupted by Peter Kurfer | 390 |

## Decisions the specs don't carry

- Every marker ("interrupted", "truncated", "· <n> interrupted") is `text-xs text-status-waiting-fg`, as the existing "Truncated" note in an opened tool row. No badge, no icon.
- Agent message: the marker is appended to the meta line under the bubble, after the time: `Linus · 10:53 · interrupted`. The meta line itself stays `text-faint`.
- Tool row: the marker takes the place of the status label (between the kind and the chevron); a tool call never shows a status and the marker together.
- Tool group head: `· <n> interrupted` after the call count, in the place and style of `· <n> failed`; both may appear. An interrupted call does not count as running, so the head shows no running indicator for it.
- Thought row: the marker sits before the chevron, after the one-line preview (`Thinking · <preview> · interrupted`).
- A message that is both truncated and interrupted shows both: `· truncated · interrupted`.
- Thought row with the size cap: "truncated" in the same place as "interrupted"; both together read `truncated · interrupted`.
- An interrupted thought, opened, renders its text as Markdown like a completed one (`thought(.., complete)` is true for `interrupted`). The same for an interrupted message.
- The row "Interrupted by <name>" is unchanged (`system_row`, stop icon, `text-accent-strong`) and follows the interrupted items.
- The `run.ended` notice is rendered as `system_row(id, Icon::Stop, true, ..)` (danger tint `text-failed`) with its message, not in the notice layout. Outcome labels: `sandbox_lost` "Sandbox lost", `cancelled` "Run stopped", `limit_reached` "Run limit reached", `failed` "Run failed", `connect_timeout` "Runtime did not connect", `rate_limited` "Rate limited", any other outcome "Run ended".
- Chat list, live streaming, draft writes and reconnect: no visual change; only the data source changes.

## Notes for the implementer

- `ToolStatus` has no interrupted state: the tool row needs it (label "interrupted", class `text-status-waiting-fg`). `GroupHead` needs an interrupted count next to `failed`, and `running` must not count interrupted calls.
- The meta line under an agent message keeps its handle (`Linus @handle · 10:53 · interrupted`); the boards leave the handle out.
- The tool rows on these boards come from the edit-diff board ("Edited path", no kind, no status). The code's tool row (title, kind, status) is the reference; the marker takes the status label's place.
