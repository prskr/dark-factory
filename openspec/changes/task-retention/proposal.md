# Proposal

## Why

Nothing in Dark Factory is ever deleted. Transcripts (with their blobs), messages, artifacts, session snapshots, tool call records and usage records of every task stay in PostgreSQL forever, so the database only grows, and sensitive text pasted into a task cannot be removed. Board members need to delete closed tasks and archived chats by hand, operators need an optional retention period, and both need a way to keep a readable copy before the content is gone. Operators also cannot see today how much of the database the stored content takes.

## What Changes

- **Delete (manual, first-class):** board members delete a closed task (`completed`, `cancelled`, `failed`) or an archived chat from its page, after a confirmation. This works on every instance, whether or not a retention period is set. Never a task with a non-terminal run or a subtask that is not closed.
- **Tombstones:** deleting keeps the `tasks` row and its `runs` rows with the small identifying fields (key, kind, project, persona, status, title, branch, PR link, timestamps, run numbers and outcomes) and marks the task `deleted_at` / `deleted_by`. Every reference (memories, subtasks, dependencies, audit entries, usage) stays valid, with no cascade logic. Description and other long texts are cleared.
- **Purge:** a background job in `df-orchestrator` removes the content of deleted tasks in batches: transcript events and the blobs no other task uses, messages, artifacts, session snapshots, tool and MCP call records, agent requests, push records, per-run skill and memory copies, history-search rows, task-scoped egress rules and the volume if it still exists.
- **Usage totals:** per-request usage records are summed into per-run, per-model totals before they are deleted; sums per task, persona and project stay correct.
- **Automatic retention (optional):** an instance-wide period (`taskRetention.deleteAfterDays`, **off by default**), overridable per project (another period or "never"). A task page shows "Will be deleted on …" from 7 days before; the project settings list what is due in the next 7 days; a board member can exempt a task ("Keep").
- **Export:** a board member downloads a task or chat as a zip archive: `manifest.json` (versioned format), the transcript as JSONL (the stored canonical JSON, one event per line), `conversation.md` (user and agent messages), the artifacts under their names and the transcript's binary blobs. One task per export, streamed, no import promised. Offered on the task and chat pages and in the delete confirmation ("Export first"). Audit entry `task.export`.
- **Storage metrics:** gauges `df.storage.bytes` (stored bytes per kind: transcript blobs, artifacts, session snapshots; per project) and `df.storage.table_bytes` (on-disk size of the content tables), computed by a periodic query on the leader, not per scrape.
- **`BlobStore` seam:** a small trait in `df-db` (`put`, `get`, `delete` by key) that artifacts and session snapshots use, with PostgreSQL as the only implementation. An S3-compatible store is a later follow-up; the rule that only the control plane talks to the blob store is written down now.
- **Audit:** `task.delete` per deleted task (board member or retention policy), `task.export` per export, `task.retention_hold` per Keep change. The audit log itself is kept.
- **UI:** deleted tasks are hidden from task and chat lists by default (a "Deleted" filter shows them); a deleted task's page shows its header, runs and usage with "Deleted on … by …; transcript, messages and artifacts were removed"; links from memories, parents, children and dependencies carry a "deleted" marker.
- **BREAKING (spec):** the `chats` requirement "Chats are never deleted" is removed. Pre-MVP, no migration path needed.

## Capabilities

### New Capabilities

- `task-retention`: deleting tasks by hand and by retention period, the tombstone, the purge, the preview and Keep, the deletion audit, and how deleted tasks behave towards agents and other tasks.
- `task-export`: the export archive of one task or chat (layout, manifest and format version, streaming, audit, no import guarantee).

### Modified Capabilities

- `chats`: "Chats are never deleted" is removed; archived chats follow `task-retention`.
- `task-ui`: Delete and Export actions, the deleted task page and list filter, the deletion preview, the project retention settings and the "deleted" marker on links.
- `chat-ui`: Delete and Export of chats and the deleted chat page.
- `model-usage`: "Usage per run and model" also counts the stored totals of purged runs.
- `transcript-storage`: blobs are deleted when no stored transcript event refers to them.
- `telemetry`: storage size instruments.

## Impact

- `df-db`: migration (tombstone and retention columns, `model_usage_totals`, `transcript_blobs`, `stored_blobs`); module `task_retention` (due query, tombstone, purge steps); module `blob_store` (trait and PostgreSQL implementation) used by `artifacts` and `task_session_states`; export queries; storage size queries.
- `df-orchestrator`: purge loop next to `Retention`; storage gauge refresh on the leader.
- `df-web`: delete, export and Keep endpoints and UI; deleted views; list filter; project retention setting; streaming zip response.
- `df-agent-channel`: artifact reads and history search reject or skip deleted tasks.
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
- Deleting or exporting a parent together with its subtree in one action: rejected (one task per action, design D7, D11).
- Undoing a deletion: rejected; the confirmation, "Export first" and the 7-day preview take its place.
- Hard delete of the `tasks` row: rejected; the title stays as the tombstone's identity.
- Retention of image build logs: DF-94.
