# Design: transcript items

## Context

Today the transcript is stored as transcript events in `transcript_events`: one row per streaming chunk the runtime sends (`AgentMessageChunk`, `AgentThoughtChunk`), plus one row per tool call event, tool call update, plan, notice, turn marker and activity event. Every reader joins the chunks back into messages and merges tool call updates into tool calls:

| Reader | Where | What it rebuilds |
|---|---|---|
| Task and chat transcript (page and SSE) | `df-web/src/transcript/mod.rs` (`Folder`), `df-web/src/sse.rs` | everything; every SSE connection refolds the whole transcript from id 0 |
| Chat list (last message, list search) | `df-db/src/chat_views.rs` (`list_chats`) | agent text by `string_agg` over chunks |
| History search | `df-db/src/history_search.rs`, table `transcript_messages` | a second copy of every user and agent message, appended per chunk |
| Continuation summary | `df-db/src/transcript.rs` (`continuation_events`), `df-agent-channel/src/summary.rs` (`fold_summary`) | agent text, tool call title and status |
| Session state, turn state | `df-db/src/task_session_states.rs`, `transcript.rs` (`turn_open`, `last_turn_end`, `stored_tool_call`) | turn markers, the original tool call |
| Planned: export `conversation.md` (change `task-retention`) | — | again agent text |
| Planned: minion summary (change `better-continuation-summary`) | — | again, plus a cursor over event ids |

The runtime (`factory-agent`) sends one transcript `Event` per ACP chunk over the agent channel, with a per-run `seq`, from an fsynced on-disk outbox. The control plane session (`df-agent-channel/src/session.rs`) persists up to 50 messages per transaction (`persist_batch`), sets `runs.last_persisted_seq` and acks cumulatively; on reconnect the runtime replays everything after `HelloAck.last_persisted_seq`. One `transcript_event {task_id, id}` notification per transaction wakes the SSE streams (`df-db/src/notify.rs`).

Kaneo DF-221 asks to store finished items instead and to send the chunks only live. This is about architecture, not storage size: one place builds messages, every reader reads them. Pre-MVP is the time for this breaking change.

## Goals / Non-Goals

**Goals:**
- One table of transcript items; every reader reads items, none joins chunks.
- Chunks are never stored; live text goes over PostgreSQL `NOTIFY`.
- No transcript text is lost when a control plane replica fails.
- The live transcript still resumes from an authoritative sequence (ADR-0042).
- History search, continuation summary, chat list and the planned export read the item table; `transcript_messages` is dropped.
- Existing transcripts are migrated.
- No new infrastructure (no Redis, no NATS), no sticky routing.

**Non-Goals:**
- A change of the agent protocol or the runtime (D2). Batched fsync of the runtime outbox: backlog (proposed at archive), only if it shows up as a cost.
- A new transcript protobuf package (`transcript.v2`): all changes are additive in `v1` (ADR-0017).
- Size-based spilling of large text into the blob store (ADR-0012 "payloads above a threshold spill"): still not built; the 1 MiB cap (D11) bounds items instead. Rejected for now.
- Archival of finished runs into objects (ADR-0012 consequence). Not part of this change; backlog (proposed at archive).
- NOTIFY throughput beyond homelab scale (hundreds of parallel streaming runs). D8 coalesces and adds a metric; a different transport is backlog (proposed at archive) once the metric shows a need.

## Decisions

Decisions marked **(Peter)** were decided by Peter Kurfer during exploration; the others were taken while writing this design and can be corrected in review.

### D1: One table `transcript_items` (Peter: store items, migrate)

A **transcript item** is one entry of the transcript as a reader sees it: a user message, an agent message, a thought, a tool call with all its updates and its result, a plan, a notice, a turn start or end, a forge activity or a factory activity. Transcript events stay the wire unit between runtime and control plane (ADR-0017); they are no longer stored.

```sql
CREATE SEQUENCE transcript_item_revisions;

CREATE TABLE transcript_items (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    task_id        UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    run_id         UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    -- D5: new value from transcript_item_revisions on every insert and update.
    revision       BIGINT NOT NULL,
    -- D5: the revision of the insert. A page that has seen revision R shows the item iff
    -- created_revision <= R, so a reconnect appends an item the page lacks and morphs one it
    -- has but that changed since (an item is never sent twice).
    created_revision BIGINT NOT NULL DEFAULT 0,
    kind           TEXT NOT NULL CHECK (kind IN ('user_message', 'agent_message', 'thought',
                       'tool_call', 'plan', 'notice', 'turn_started', 'turn_ended',
                       'forge_activity', 'factory_activity')),
    state          TEXT NOT NULL CHECK (state IN ('streaming', 'complete', 'interrupted')),
    turn_id        TEXT NOT NULL DEFAULT '',
    -- Runtime items: seq of the first and the last event folded in. Control-plane items: null.
    first_seq      BIGINT,
    last_seq       BIGINT,
    -- Control-plane items (ADR-0046, ADR-0057): `push:<id>`, `artifact:<call_id>`, ...
    source_key     TEXT,
    schema_version INT NOT NULL,
    occurred_at    TIMESTAMPTZ NOT NULL,   -- first event
    updated_at     TIMESTAMPTZ NOT NULL,
    payload        JSONB COMPRESSION lz4 NOT NULL,   -- canonical JSON of transcript.v1.Item
    -- Searchable text (D10): visible text of a user message, text of an agent message; else null.
    text           TEXT,
    search         tsvector GENERATED ALWAYS AS (to_tsvector('english', left(coalesce(text, ''), 32768))) STORED,
    CONSTRAINT transcript_items_origin CHECK (num_nonnulls(first_seq, source_key) = 1),
    CONSTRAINT transcript_items_run_seq UNIQUE (run_id, first_seq),
    CONSTRAINT transcript_items_run_source UNIQUE (run_id, source_key)
);
CREATE INDEX transcript_items_task_revision_idx ON transcript_items (task_id, revision);
CREATE INDEX transcript_items_task_id_idx ON transcript_items (task_id, id);
CREATE INDEX transcript_items_search_idx ON transcript_items USING GIN (search);
```

- **Order** is `id`: an item gets its id when its first event is stored, so items sort in the order they started, across runs, as events do today.
- **Kinds** are all kinds the UI shows or a reader needs. Hidden and factory events (`webhook_received`, `memory_loaded`, `artifact_written`, notices, turn markers) are items of their kind; they are never searched (D10) and the summary skips them as today.
- **States:** `streaming` (an agent message or thought still receiving text, or a tool call that is `pending` or `in_progress`), `complete`, `interrupted` (D7). Turn markers, plans, notices, user messages and activity items are `complete` at insert.
- **Payload** keeps ADR-0017: a versioned protobuf message, stored as canonical JSON with `schema_version`. New message in `darkfactory.transcript.v1` (new messages may be numbered; no field is added to an existing message):

```protobuf
// One stored transcript item. The control plane builds it from transcript events.
message Item {
  oneof kind {
    UserMessage user_message = 1;           // as received
    AgentMessage agent_message = 2;
    AgentMessage thought = 3;
    ToolCall tool_call = 4;                 // with every update merged in
    Plan plan = 5;                          // the last plan of the turn
    Notice notice = 6;
    TurnStarted turn_started = 7;
    TurnEnded turn_ended = 8;
    ForgeActivity forge_activity = 9;
    FactoryActivity factory_activity = 10;
  }
  // Text was cut at the item limit (D11).
  bool truncated = 20;
}

// The joined chunks of one agent message or thought. Consecutive text blocks are merged into
// one; other blocks (images, resource links) keep their position.
message AgentMessage {
  string message_id = 1;
  repeated ContentBlock content = 2;
}
```

*Alternatives:* one table per kind (messages, tool calls, markers). Rejected: every reader that shows the transcript in order would union them again. Keep `transcript_events` next to items. Rejected (Kaneo DF-221): two copies, and readers would still be tempted to read chunks.

### D2: The control plane builds items; wire unchanged (Peter)

The runtime keeps sending one `Event` per chunk; `agent.proto` and `factory-agent` do not change, and older runtime images keep working. The session in `df-agent-channel` folds events into items with one builder in `df-db` (`transcript::items`), which the migration's equivalence test (D12) also uses.

Folding rules (the same as today's `Folder` and `fold_summary`):
- `AgentMessageChunk` / `AgentThoughtChunk`: joins the run's open item of the same kind and `message_id`; otherwise a new item. Any other runtime event of the run closes the open message or thought (`complete`). The runtime assigns a new `message_id` whenever text resumes after another kind (`factory-agent/src/transcript.rs`), so this matches its boundaries. A `message_id` reused after a runtime restart starts a new item, because the earlier one was closed.
- `ToolCall`: a new item keyed by `(run, turn_id, tool_call_id)`. `ToolCallUpdate`: merged into the item with that key: set optional fields replace, `content` and `locations` lists replace as a whole. An update without a stored call creates the item from the update, as the `Folder` does today. Updates are written at once, in the batch's transaction (no throttle): they are few and carry status changes.
- `Plan`: one item per turn, replaced by a later plan of the same turn.
- `UserMessage`, `Notice`, `TurnStarted`, `TurnEnded`: one item each, `complete`.
- Tool call diff content (`Diff` with `path`, `old_text`, `new_text`, `truncated`, built by the runtime since the archived change `transcript-edit-diff`) lives in the tool call item's merged `content`. The runtime bounds the diffs of one event to 1 MiB (`MAX_DIFF_EVENT_BYTES` in `factory-agent/src/transcript/diff_limits.rs`); because an update replaces the content list as a whole, the item's content is the last event's list and stays within that bound. No new limit in the control plane.
- NUL characters: since `transcript-edit-diff`, `payload_of` (`df-db/src/transcript/runtime.rs`) replaces every NUL in the JSON with U+FFFD, because PostgreSQL rejects `\u0000` in JSONB and NUL in TEXT and a batch that fails to store is replayed forever. The item writer applies the same replacement to every item it stores, runtime and control-plane alike (agent-controlled strings reach control-plane payloads too, for example artifact names; on `main` `append_control` already uses `payload_of`), to the payload and to `text` (D10). Delta text (D6) gets the same replacement before it is published, so that delta offsets and text match the stored draft byte for byte (NUL is 1 byte, U+FFFD 3); the JSON payload of `pg_notify` would accept an escaped NUL, so that is not the reason.

*Alternative:* the runtime builds items and sends finished items plus live deltas. Rejected (Peter): it changes the protocol, needs two streams that the control plane must match, and the control plane still needs this logic for older runtimes. Its only real gain, fewer fsyncs in the outbox, can be had by batching fsyncs.

### D3: Draft rows, written about once per second

The session holds the open agent message or thought of its run in memory. Its row is inserted with the first chunk (`state = streaming`), so the item has an id before the first live delta goes out (D6), and it is rewritten:
- within one second after the oldest chunk it does not contain yet, and for new text not more than once per second (the forced writes below and for non-text blocks, D6, come on top): a timer in the session loop fires also when no further chunk arrives (a pause of the agent, the runtime's shutdown drain);
- when the item closes (another event of the run, `TurnEnded`);
- before the session applies any other agent message of the run (a transcript event, `ToolCallRequest`, `PushReport`, `PhaseChanged`, `RunReport`, ...), in the transaction that applies it, so `id` order and `seq` order agree and that message is never applied while older chunks are unstored (D4);
- when the run ends (D7).

Every write sets `last_seq` to the newest chunk in the stored text. A replica that takes over a stream (D4) loads the run's `streaming` items and continues them.

Each transaction of the session that advances `runs.last_persisted_seq` (draft writes and the application of other messages) is a compare-and-set under the run row lock: it checks that `runs.last_persisted_seq` still equals the value this session wrote last (or read at connect). On a mismatch another session has written for the run since (a replica that did not notice its stream broke, or a takeover); the session discards its in-memory draft and closes the stream, and the runtime reconnects and replays from the stored value. So a stale session can never overwrite newer text.

The same check, under the same lock, also requires that the run is not terminal. Run end from outside the session (hard timeout, lost sandbox, stop) marks the items `interrupted` without changing `last_persisted_seq`; without this check a later timer write would set the item back to `streaming`. On a terminal run the session discards its draft and treats the held chunks as events of an ended run (D8). Only runtime transcript events are dropped there: other agent messages of the transaction (`PushReport`, `RunReport`, the `JobEnded` of the proposed change `run-job-tool`, ...) are still applied by their own rules, control-plane items they write (such as the `job.ended` notice of `run-job-tool`, whose scenario "Job end after an outside run end" covers it) are stored, and `last_persisted_seq` advances, so they are acked once.

### D4: Ack only what is stored (Peter: ack after the draft is written)

`runs.last_persisted_seq` and the cumulative ack only cover events whose effect is stored: a chunk counts as persisted when a draft write includes it. While a draft has unwritten chunks, the ack stays at the seq before the oldest unwritten chunk; the write at most one second later moves it forward.

- A failing replica loses no text: the runtime did not get the ack, reconnects to another replica, gets `HelloAck.last_persisted_seq` = the draft's `last_seq`, and replays the rest. The new replica loads the draft (D3) and continues it.
- Two marks per session: `received`, the highest seq the session took from its stream (in memory, starts at `last_persisted_seq` on connect), and `last_persisted_seq`, what is stored. Duplicates and gaps are judged against `received`: a seq at or below it is dropped, a seq above `received + 1` closes the stream with `DATA_LOSS`. So chunks held in memory do not make the next batch look like a gap. `last_persisted_seq` and the ack mean only "stored".
- Every agent message other than a chunk first writes the open draft (D3). So a non-chunk message is never applied while older chunks are unstored: after a replay it is dropped as a duplicate, and no chunk before it is lost. A factory tool call or a push report is applied once.
- Cost: the outbox holds up to about one second more, the ack comes up to about one second later. The outbox limit (256 MiB) is far away.
- Only a lost sandbox pod loses text: the chunks it had not sent. That is the same as today.

*Alternative:* ack at once and accept up to one second of lost text on replica failure. Rejected (Peter).

### D5: A task-wide revision is the live cursor (Peter)

Rows change after insert (draft text, tool call status, `interrupted`), so the item id is not a cursor. Every insert and update sets `revision = nextval('transcript_item_revisions')`. Every writer of items holds the run row and then the task row (`lock_run_and_task`) before it takes a revision, until commit, so revisions of one task become visible in order; ADR-0042's condition (one authoritative, gap-free-in-visibility sequence) holds. This includes the run-end writer (D7): today `apply_end` callers such as `end_overdue` and `end_run` (`df-db/src/runs.rs`) lock only the run row before the task row is touched in `raise_run_ended`; the run-end transaction therefore calls `lock_run_and_task` before it marks items. The item writer API takes the `RunTaskLock` proof, so no writer can skip it.

- One notification per committed transaction: `transcript_item {task_id, revision}` (replaces `transcript_event {task_id, id}`), published inside the transaction as today.
- SSE message ids become `r<revision>`. The stream reads items with `revision > cursor` and swaps them in by item id (new items appended, changed items morphed), with the rule for streaming text in D6.
- A cursor without the `r` prefix (a page loaded before the upgrade) makes the stream re-send the whole transcript region once, then continue by revision.
- The stream no longer refolds from id 0: it reads the items once on connect.

*Alternative:* a full snapshot on every connection (ADR-0042 snapshot rule), no cursor. Rejected (Peter): the stream ends at every token refresh, so every refresh re-sends the whole transcript.

### D6: Live deltas over NOTIFY, coalesced to 150 ms (Peter)

New channel `transcript_delta` with payload `{task_id, item_id, offset, delta}`:
- The **item text** is the concatenation of the text of all text blocks of the item, in order. `offset` is the byte length of the item text before `delta`. A non-text block (image, resource link) is not sent as a delta: the session writes the draft at once, which gives a new revision.
- The session collects the chunks of an item and sends at most one notification per item every 150 ms. A delta whose serialized payload would exceed 7,900 bytes is split at character boundaries into several notifications (PostgreSQL limit: 8,000 bytes).
- Deltas are published outside any transaction (`pg_notify` on the pool), before the draft write that contains them.
- New counter `df.transcript.deltas` (notifications sent) and `df.transcript.delta_bytes`, so throughput with many parallel runs is visible.
- Deltas get their own listener connection and broadcast in `df-db/src/notify.rs`, which only SSE streams subscribe to. The existing broadcast (capacity 1024), which carries `RunInterrupt` to the agent sessions, never sees deltas, so a burst of deltas cannot make a session lag and lose an interrupt.

A viewer (the SSE stream of `df-web` on any replica) applies a delta to a `streaming` item it shows:
- `offset` equal to its text length: append.
- `offset` below its length: append only the part beyond its length (a replayed delta after a failover, D4); nothing if none.
- `offset` above its length (a delta was missed): re-read the item; if the stored draft is still behind, wait for the next draft write (at most one second).
- On `Reconnected` or a lagged broadcast it re-reads by revision, as today.

When a viewer reads a changed `streaming` item by revision (a draft write), the text it shows wins if the stored text is a prefix of it: a delta can arrive before the draft write that contains it commits. The viewer then updates only the other fields (state, truncated, non-text blocks) and does not re-send the text to the browser. It re-sends the whole item when the stored text is longer than what it shows, when it is not a prefix (cannot happen unless the stored text was rebuilt after a takeover; the stored text then wins), or when the state changes. So a draft write does not send up to 1 MiB to every browser every second.

*Alternative:* one notification per chunk. Rejected (Peter): 5 to 20 times more notifications for no visible difference; the page already coalesces at 150 ms.

### D7: Interrupted items, kept everywhere with a marker (Peter)

An item becomes `interrupted` when:
- a `TurnEnded` with stop reason `cancelled` or `error` closes it (messages, thoughts, and tool calls still `pending` or `in_progress`);
- the run ends while it is `streaming` (run finalization, every end path through `df_db::runs::apply_end`): lost sandbox, hard timeout, stop, crash.

A `TurnEnded` with any other stop reason closes messages as `complete` and leaves tool call status as reported.

A `ToolCallUpdate` that arrives later in the same run for an `interrupted` tool call (a harness that reports a result after the cancel) is applied: newer information wins, and the state follows the reported status (`completed` or `failed` gives `complete`). Messages and thoughts stay `interrupted`. After the run ended, D8 applies.

The run-end transaction locks the run row and then the task row (`lock_run_and_task`) before it marks items, see D5. When it marks at least one item, it also writes a control-plane notice item of the run: code `run.ended`, level `error`, message "<outcome label>: <detail>" from the run's `outcome` and `detail` (labels in `design-boards.md`). It is a control-plane item, so D8's freeze does not block it; history search, summary and export skip notices as today. The transcript UI renders this notice as a row like "Interrupted by <name>" (Peter).

Interrupted items are shown with an "interrupted" marker, indexed by history search, and included in the continuation summary and the `conversation.md` export with "(interrupted)". The partial text is often what the next run needs.

*Alternatives:* show them in the UI only; delete them. Rejected (Peter).

### D8: Run end freezes the run's items (Peter)

Run finalization marks the run's `streaming` items `interrupted` in the transaction that ends the run. After that, runtime events of a terminal run are acked and dropped: a warning log and the counter `df.transcript.dropped_events` (attribute `reason = run_ended`). Today `persist_batch` still stores them. Items of an ended run never change again; control-plane items (written by the control plane with a source key: forge and factory activity today, and the `job.ended` notice the proposed change `run-job-tool` writes for a run that is already ending) are not affected and can still be added.

Normally nothing is lost: the runtime sends `RunReport` last, and events before it in the same batch are applied first.

Consequence for `better-continuation-summary`: its cursor becomes "highest item id of an ended run" (one active run per task, `runs_one_active_per_task_idx`), and the re-read of late tool updates of covered calls goes away.

*Alternative:* keep storing late events into the ended run's items. Rejected (Peter).

### D9: Readers read items

- **Transcript UI** (`df-web`): the `Folder` keeps its grouping and rendering (run dividers, tool call groups, cards) but takes items instead of events: no chunk joining and no update merging. Thoughts are shown as today, collapsed. Interrupted items get a marker.
- **Chat list** (`chat_views::list_chats`): last message = newest `user_message` or `agent_message` item; list search over item text.
- **Turn state**: `turn_open`, `last_turn_end` read the newest `turn_started` / `turn_ended` item of the run; `tasks::open_turn_id` (used by the interrupt) reads the `turn_id` of the newest of them; `stored_tool_call` reads the tool call item; `task_session_states` checks for a `turn_started` item.
- **Last activity**: the SQL function `task_last_activity` (migration `20261119000001_chats.sql`, used by `chat_views`) reads `max(transcript_items.updated_at)` instead of `max(transcript_events.occurred_at)`, so a reply that streams for minutes moves the last activity. A `LANGUAGE sql` body is not a tracked dependency, so the migration must redefine it before the drop (D12).
- **Continuation summary**: `continuation_events` becomes `continuation_items`: user message items (visible text), agent message items, tool call items (final title and status), each with its state. `fold_summary` loses chunk joining and update merging and keeps collapsing and the budget.
- **Export** (`task-retention`): `transcript.jsonl` has one line per item, with its `turn_id`; `conversation.md` reads items.

### D10: History search indexes items (Peter: thoughts not searched)

`transcript_items.text` is set for `user_message` (visible blocks only, hidden blocks left out) and `agent_message` items; a generated `tsvector` over its first 32,768 characters, as today. Thoughts, tool calls, notices and activity items have no text. `transcript_messages` and `index_event` are removed. Drafts are searchable while they stream (with the text written so far); interrupted items stay searchable.

### D11: 1 MiB per message or thought item (Peter)

The text of one agent message or thought item is capped at 1 MiB. At the cap the text is cut at a character boundary, `Item.truncated` is set, the item stays open until it closes normally, and later chunks of it are acked and dropped. The UI shows "truncated". The cap applies to text written after the migration: the migration (D12) keeps the text of the items it builds, so a migrated message can be longer than 1 MiB. User messages keep their current behavior (a 3 MiB message is stored complete, `history-search` "Oversized messages"); tool call items keep the runtime's limits (64 KiB raw input and output, 64 KiB per diff text and 1 MiB of diffs per event, D2).

### D12: Migration of existing transcripts (Peter: migrate)

One SQL migration in `crates/df-db/migrations/` (sqlx runs it in one transaction):
0. Starts with `LOCK TABLE transcript_events, transcript_messages IN ACCESS EXCLUSIVE MODE`. Old replicas still ingest while the `migrate` job runs (`docs/content/operations/upgrades.md`); without the lock an old replica could commit and ack events after the fold read the table and before the drop, and they would be lost for good. With the lock, old writers wait, then fail after the drop and roll back without an ack, so the runtime replays them to a new replica (D13).
1. Creates `transcript_items` and the revision sequence.
2. Folds `transcript_events` into items per run in `seq` order (control-plane events by `id`): chunks join while kind and `message_id` stay the same between consecutive events of the run (window function over `seq`), tool call updates merge field by field into their call, the last plan of a turn wins. Every migrated item is `complete`, except open messages and tool calls of runs that already ended without a `TurnEnded` (`interrupted`) and of a run that is still active (`streaming`), and the messages and tool calls that a `TurnEnded` with stop reason cancelled or error found open (`interrupted`, as the builder does). The migration keeps the text it folds: the 1 MiB cap of D11 applies to text written after it. The `id` order of items follows the `id` of their first event; revisions are assigned in that order.
3. Fills `text` like the `transcript_messages` backfill did.
4. Lets the identity and the revision sequence continue after the migrated rows: rows are inserted without explicit ids and revisions, in the order of the first event's id, so both continue by themselves; if the implementation inserts explicit values, it calls `setval` on `transcript_item_revisions` and restarts the `id` identity past the maximum.
5. Redefines `task_last_activity` over `transcript_items.updated_at` (D9).
6. Drops `transcript_messages` and `transcript_events`.

A test seeds events with the current writer, runs the migration, and compares the migrated items with what the Rust builder (D2) produces from the same events. It also inserts one item after the migration (no id or revision collision) and runs an old-style insert into `transcript_events` concurrently with the migration: that insert is either migrated or fails, never committed and lost.

### D13: One breaking release (Peter)

The migration drops the old tables in the same release. During the rolling update, old replicas fail to write the transcript (from the moment the migration takes its lock, D12); the runtime gets no ack, keeps the events in its outbox and replays them to a new replica (D4), so no runtime text is lost. Old replicas' pages fail for the rollout minutes. The upgrade notes say so. This is a deliberate, one-time exception to ADR-0012's expand/contract rule, recorded in ADR-0079.

*Alternative:* two releases with dual write (expand/contract). Rejected (Peter): more code for one release, for a rollout window of minutes pre-MVP.

### D14: New ADR-0079

ADR-0079 (number checked against all remote branches; 0076 to 0078 are taken) "The transcript stores items; chunks are only live" records D1, D2, D4, D5, D6 and D13. It amends ADR-0012 (no event table keyed by `(run_id, seq)`; items instead) and states that ADR-0017 still holds for the wire and the stored payload; ADR-0042 stays (the cursor is now the item revision).

## Effects on open changes

This change lands before them; their artifacts are updated in this change's PR (Peter):

- **`task-retention`**: the purge list names `transcript_items` instead of `transcript_events` and `transcript_messages`; the `blob_refs` backfill scans item payloads; `transcript.jsonl` has one line per item (`id`, `run_number`, `turn_id`, `revision`, `kind`, `state`, `schema_version`, payload), bounded by the highest item id when the export started; each item is written in its current state, which may be later than at the start; `conversation.md` reads items; the size metric names the new table.
- **`better-continuation-summary`**: `task_summaries.covers_through` = highest item id the text covers; `limit` = highest summary item id of an ended run (D8); no re-read of late updates; tool details (`kind`, `locations`, raw input keys, final content) are read from the merged tool call item.
- **`transcript-edit-diff`** (implemented and archived on `main`): its diff content lives in the tool call item (D2). What this change must carry over: `Diff.truncated` and the renderer `df-web/src/transcript/diff.rs` read the item's merged content unchanged; the NUL replacement `payload_of` moves into the item writer for runtime and control-plane items (D2); the e2e helpers `append_edit_tool_call` and `append_call` (`df-e2e/src/db.rs`), the demo seed's edit tool calls (`df-e2e/src/seed/demo/`) and the tests in `df-e2e/tests/transcript.rs` and `demo_seed.rs` write or read tool call items (task 4.7); the `history-search` test for a NUL in an agent message (`df-db/src/history_search/tests.rs`) is ported to item text.
- **`read-only-subtasks`** (implemented and archived): its `workspace.read_only_checkout` notice is a `notice` item; `search_history` reads items. No edit needed.
- **`run-job-tool`** (proposed): the end of a job is a `UserMessage` item, a kill at run end is a runtime `Notice` sent before `RunReport`, and a job end that reaches a run that is already ending is a `job.ended` notice written by the control plane. That last one is a control-plane item with a source key (for example `job-ended:<job_id>`), allowed after the run ended (D8). Today `append_control` only accepts forge and factory activity; the item writer accepts control-plane notices too. No edit of `run-job-tool` needed; its implementation uses the item writer.
- Archived **`iter6-agent-memory`** (history search) and **`read-only-workspace-emptydir`** (`turn_started` for the session state): their main specs are modified by this change's deltas (`history-search`, `run-orchestration`).

## Risks / Trade-offs

- [NOTIFY is one queue per database; every replica receives every delta] → coalescing (D6) and the new metrics; at homelab size this is a few notifications per second per streaming run.
- [A draft write every second per streaming run rewrites the whole text (up to 1 MiB)] → at most 1 MiB/s per run in the worst case; usual messages are a few KiB. lz4 compression applies.
- [A viewer may show text up to one second behind after a missed delta] → accepted; it catches up at the next draft write.
- [The migration folds tool call updates in SQL, a second implementation of the builder] → the equivalence test (D12) compares both on the same events.
- [Old pages reconnect with an event id after the upgrade] → the `r` prefix detects it and the region is re-sent once (D5).
- [Rollout window errors] → D13; the migration's table lock (D12) keeps old replicas from acking events that the drop would lose.
- [Two sessions for one run after a half-open connection] → compare-and-set on `last_persisted_seq` (D3); the losing session closes its stream.
- [A burst of deltas overflows a broadcast] → deltas have their own listener and broadcast (D6); interrupts and other control notifications stay on the existing one.
- Review findings of the read-only review subtask (H1 to H3, M1 to M6, L1 to L5, N1 to N4) are folded into D3 to D12 and the specs.

## Migration Plan

One release: `dark-factory migrate` runs the migration (D12) before the new replicas start. Rollback means restoring the database backup taken before the upgrade (`docs/content/operations/upgrades.md`), because the old tables are gone.

## Open Questions

None. All decisions above marked (Peter) were confirmed by Peter Kurfer; the others can be corrected in review.
