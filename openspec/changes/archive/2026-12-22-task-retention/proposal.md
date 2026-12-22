# Proposal

## Why

Nothing in Dark Factory is ever deleted. Transcripts (with their blobs), messages, artifacts, session snapshots, tool call records and usage records of every task stay in PostgreSQL forever, so the database only grows, and sensitive text pasted into a task cannot be removed. Board members need to delete closed tasks and archived chats by hand, operators need an optional retention period, and both need a way to keep a readable copy before the content is gone. Operators also cannot see today how much of the database the stored content takes.

## What Changes

- **Delete (manual, first-class):** board members delete a closed task (`completed`, `cancelled`, `failed`) or an archived chat from its page, after a confirmation. This works on every instance, whether or not a retention period is set. A deletion includes the task's subtasks at every depth; it needs the whole subtree closed and no non-terminal run in it.
- **Tombstones:** deleting keeps the `tasks` row and its `runs` rows with the small identifying fields (key, kind, project, persona, status, title, branch, PR link, timestamps, run numbers and outcomes) and marks the task `deleted_at` / `deleted_by`. Every reference (memories, subtasks, dependencies, audit entries, usage) stays valid, with no cascade logic. Description and other long texts are cleared.
- **Purge:** a background job in `df-orchestrator` removes the content of deleted tasks in batches, at least 15 minutes after the deletion: transcript items and the blobs no other task uses, messages, artifacts, session snapshots, tool and MCP call records, agent requests, push records, per-run skill and memory copies, history-search rows, task-scoped egress rules and the volume if it still exists. From the deletion on, no new content or usage is stored for the task.
- **Usage totals:** per-request usage records are summed into per-run and per-minion-job totals before they are deleted; the usage shown for the task stays the same.
- **Automatic retention (optional):** an instance-wide period (`taskRetention.deleteAfterDays`, **off by default**), overridable per project by an admin (another period or "never"). Turning retention on or shortening a period never deletes earlier than 7 days after the change. A task page shows "Will be deleted on …" from 7 days before; the project settings list what is due in the next 7 days; a board member can exempt a task ("Keep").
- **Export:** a board member downloads a task or chat as a zip archive: `manifest.json` (versioned format), the transcript as JSONL (the stored canonical JSON, one transcript item per line), `conversation.md` (user and agent messages), the artifacts under their names and the binary blobs. One task per export, streamed, no import promised. Offered on the task and chat pages and in the delete confirmation ("Export first"); a deletion during the download does not cut it short. Audit entry `task.export`.
- **Storage metrics:** gauges `df.storage.size` (stored bytes per kind: transcript blobs, artifacts, session snapshots; per project) and `df.storage.table_size` (on-disk size of the content tables), computed by a periodic query on the leader, not per scrape.
- **`BlobStore` seam:** a small trait in `df-db` (`put`, `get`, `delete` by key) that artifacts and session snapshots use, with PostgreSQL as the only implementation. An S3-compatible store is a later follow-up; the rule that only the control plane talks to the blob store is written down now.
- **Audit:** `task.delete` per deleted task (board member or retention policy), `task.export` per export, `task.retention_hold` per Keep change. The audit log itself is kept.
- **UI:** deleted tasks are hidden from task and chat lists by default (a "Deleted" filter shows them); a deleted task's page shows its header, runs and usage with "Deleted on … by …; transcript, messages and artifacts were removed"; links from memories, parents, children and dependencies carry a "deleted" marker.
- **Depends on change `transcript-items`:** that change lands first. This change purges, guards and exports transcript items (`transcript_items`); `transcript_events` and `transcript_messages` no longer exist.
- **Tech debt TD-149 (fixed):** the test helper `store_event` (`df-db/src/transcript/testing.rs`) and the session's `BatchApply` (`df-agent-channel/src/session.rs`) call one decision function in `df-db` `transcript` for folding chunks into the open item and closing or interrupting it, instead of two copies. This change touches the transcript item writer (guard, `blob_refs`), and many of its tests seed transcripts through `store_event`.
- **BREAKING (spec):** the `chats` requirement "Chats are never deleted" is removed, and `task-artifacts` no longer keeps artifacts of a deleted task. Pre-MVP, no migration path needed.

## Capabilities

### New Capabilities

- `task-retention`: deleting tasks by hand and by retention period, the tombstone, the purge, the preview and Keep, the deletion audit, and how deleted tasks behave towards agents and other tasks.
- `task-export`: the export archive of one task or chat (layout, manifest and format version, streaming, audit, no import guarantee).

### Modified Capabilities

- `chats`: "Chats are never deleted" is removed; archived chats follow `task-retention`.
- `task-ui`: "Task list filters" gets a Deleted chip; Delete and Export actions, the deleted task page, project counters, the deletion preview, the project retention settings and the "deleted" marker on links.
- `chat-ui`: "Archive modal" gets Export and Delete; a Deleted toggle, Export on the chat page and the deleted chat page.
- `task-artifacts`: "Replacing artifacts" no longer keeps artifacts of a deleted task.
- `history-search`: "Search within one project" excludes deleted tasks and chats.
- `agent-memory`: the Memory section of a deleted task's run has no stored block.
- `human-auth`: the project retention period needs `admin`.
- `model-usage`: records for deleted tasks are ignored; usage of purged runs comes from stored totals.
- `transcript-storage`: blobs are deleted when no other task refers to them.
- `telemetry`: storage size instruments.

## Impact

- `df-db`: migration (tombstone and retention columns, `closed_at` trigger, `instance_retention`, `model_usage_totals`, `blob_refs`, `stored_blobs`); module `task_retention` (due query, tombstone, purge steps); a deleted-task guard in the transcript item writer (runtime and control-plane items), artifact, snapshot and usage writes; module `blob_store` (trait and PostgreSQL implementation) used by `artifacts` and `task_session_states`; export queries; storage size queries; one chunk-folding decision function in `transcript`, used by the test helper `store_event` (TD-149).
- `df-orchestrator`: purge loop next to `Retention`; storage gauge refresh on the leader; outbox handlers finish for deleted tasks.
- `df-web`: delete, export and Keep endpoints and UI; deleted views; list filter and counters; admin-only project retention setting; streaming zip response.
- `df-agent-channel`: artifact reads reject deleted tasks, history search skips them; tool-result blobs get references; `BatchApply` uses the shared chunk-folding decision (TD-149).
- `df-core`: config `task_retention.delete_after_days`.
- Dependencies: `zip` (already in `Cargo.lock` as a transitive dependency) as a workspace dependency of `df-web`.
- Helm: `taskRetention.deleteAfterDays` (default `0` = off).
- Docs: tasks, chats, project settings, telemetry, Helm values, a new operations page on retention and export.
- Related: `read-only-workspace-emptydir` (`task_session_states`, merged design, implementation in progress) adds the session snapshots this change purges and moves behind the seam.

## Out of Scope

- An S3-compatible `BlobStore` implementation: DF-208 (rules in design D13).
- Moving transcript blobs (`blobs`) behind the `BlobStore` seam: with DF-208 (design D13).
- Importing an export: rejected for now; the format is versioned so an import stays possible later.
- Retention of the audit log: DF-209.
- A `task.deleted` lifecycle event for webhook subscribers: DF-210.
- Exporting a parent together with its subtree in one action: rejected (one task per export, design D11).
- Undoing a deletion: rejected; the confirmation, "Export first" and the 7-day preview take its place.
- Hard delete of the `tasks` row: rejected; the title stays as the tombstone's identity.
- Retention of image build logs: DF-94.
- TD-115 (a failed webhook delivery is lost until redelivered): webhook delivery retries are unrelated to deletion; this change only refuses webhook events on deleted tasks.
- TD-122 (no browser test for the live Artifacts tab): this change's e2e scenario covers export, delete and deleted pages, not the live appearance of the Artifacts tab.
- TD-142 (a teardown aborted at shutdown leaves the sandbox): this change only touches `session.rs` for the chunk-folding decision (TD-149); the purge removes a deleted task's leftover volume, not its sandbox.
- TD-148 (syntax colours of the code themes miss the minimum contrast): transcript styling is unrelated to retention.
