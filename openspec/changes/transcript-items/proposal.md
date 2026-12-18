# Proposal: transcript items

## Why

`transcript_events` stores every streaming chunk the runtime sends as its own row, so every reader joins chunks back into messages and merges tool call updates: the transcript UI, the chat list, history search (`transcript_messages`, a second copy of every message), the continuation summary, and the planned export and minion summary. Each new reader adds one more reassembly (Kaneo DF-221). The driver is architecture, not storage size, and pre-MVP is the time for the breaking change.

## What Changes

- **BREAKING** The transcript is stored as transcript items in a new table `transcript_items`: one row per user message, agent message, thought, tool call (updates and result merged), plan, notice, turn start or end, forge activity and factory activity. `transcript_events` and `transcript_messages` are dropped.
- The control plane builds the items from the runtime's transcript events. The agent protocol and the runtime are unchanged.
- A streaming agent message or thought is a draft item, written by the replica holding the agent stream about once per second (new text within one second, at most once per second, plus forced writes at item end and before other agent messages). A draft write never changes an item of an ended run. The control plane acknowledges an event to the runtime only when the draft containing it is stored, so a failing replica loses no text.
- Live text goes only over PostgreSQL `NOTIFY` (new channel `transcript_delta`), at most one notification per item every 150 ms, split below the 8,000-byte payload limit.
- **BREAKING** The live transcript resumes by a task-wide item revision instead of the event id; `transcript_event` notifications become `transcript_item {task_id, revision}`. Pages loaded before the upgrade get the transcript once more on reconnect.
- Items that stop unfinished (interrupt, harness error, run end) are marked `interrupted` and kept in the UI, history search, continuation summary and export with a marker. Run end freezes a run's items; later runtime events of the run are dropped with a warning and a metric.
- Text of one agent message or thought item is capped at 1 MiB (marked truncated).
- History search indexes the item table; thoughts stay out of search, summary and export.
- One migration converts existing transcripts into items. One release, not expand/contract (see design D13).
- New metrics `df.transcript.deltas`, `df.transcript.delta_bytes`, `df.transcript.dropped_events`.
- The artifacts of the open changes `task-retention` and `better-continuation-summary` are updated to items in this PR (purge list, export lines, summary cursor). `transcript-edit-diff` (already implemented): diff content lives in the tool call item, within the runtime's 1 MiB per event; its NUL replacement and e2e helpers move to items. `run-job-tool` (proposed): its control-plane `job.ended` notice is a control-plane item, allowed after run end.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `transcript-storage`: items instead of events; draft items with fenced writers; revisions; interrupted items; items frozen at run end (later runtime events dropped); size cap; live deltas.
- `agent-channel`: acknowledgement only after the draft containing a chunk is stored; duplicates and gaps judged against what the stream delivered; a non-chunk message applied only after earlier chunks are stored.
- `history-search`: the index reads item text; chunk scenarios replaced; backfill from items.
- `task-ui`: live transcript from items and deltas; reconnect by revision; interrupted and truncated markers.
- `run-orchestration`: the continuation summary reads items and marks interrupted ones; the session state checks `turn_started` items.
- `chat-ui`: the last message and the last activity in the chat list come from items.
- `demo-data`: the demo seed writes transcript items.

## Out of Scope

- Batched fsync of the runtime outbox: backlog (proposed at archive), only if per-chunk fsync shows up as a cost.
- A transport other than `NOTIFY` for live text (Redis, NATS): rejected for now; the delta metrics show when it is needed.
- Spilling large text into the blob store (ADR-0012 threshold) and archival of finished runs: backlog (proposed at archive).
- TD-92 (the continuation summary reads every earlier transcript event): stays. Items remove the chunk rows, but the mechanical summary still reads all earlier items; the stored summary of `better-continuation-summary` addresses it.
- TD-146 (the e2e runner keeps its internet tests by hand): stays; this change only checks whether `deploy/e2e/` can run two control plane replicas.
- TD-15 (duplicated run update and publish in `df-db/src/runs.rs`): stays; this change only adds the item lock and the interrupted marking to the run-end path and does not touch the run state updates it describes.
- TD-68 (keep-alive tests wait on real deadlines): stays; this change only ports the fixtures of `keep_alive_tests.rs` to items. Its own timer tests (the draft timer and the 150 ms delta coalescing in `session/draft_tests.rs`) run on a paused clock that the test polls without ever blocking (`settle`), so they add no real-time wait; the keep-alive deadline is not injected.
- TD-142 (a teardown aborted at shutdown leaves the sandbox): stays; unrelated to transcript storage, this change only touches the batch handling in `df-agent-channel/src/session.rs`.

## Impact

- **Code:** `df-db` (new `transcript` item builder and queries, `notify.rs` channels and a separate delta listener, `history_search.rs`, `chat_views.rs` and the SQL function `task_last_activity`, `task_views.rs`, `task_session_states.rs`, `tasks.rs` `open_turn_id`, `runs.rs` run end, migration), `df-agent-channel` (`session.rs` batch handling, drafts, deltas, acks; `summary.rs`), `df-web` (`transcript/` folder, `sse.rs`), `df-proto` (new `Item`, `AgentMessage` messages in `contract/proto/darkfactory/transcript/v1/transcript.proto`), `df-e2e` (direct transcript reads and demo seed).
- **Unchanged:** `factory-agent`, `agent.proto`.
- **Database:** new table `transcript_items` and sequence `transcript_item_revisions`; `transcript_events` and `transcript_messages` dropped after migration. Rollback needs the pre-upgrade backup.
- **Operators:** upgrade note (short transcript errors on old replicas during the rollout), new metrics.
- **Domain model:** new glossary term **Transcript item**; **Transcript event** redefined as the wire unit that is not stored; **Notice** and **Forge activity** are now transcript items. New ADR-0079 "The transcript stores items; chunks are only live", which amends ADR-0012 and relies on ADR-0017 and ADR-0042.
