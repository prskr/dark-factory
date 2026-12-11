# Design

## Context

- Every table with task or run content references `tasks` or `runs` with `ON DELETE CASCADE` (`runs`, `task_messages`, `transcript_events`, `transcript_messages`, `tool_calls`, `mcp_calls`, `agent_requests`, `push_check_exceptions`, `git_pushes`, `model_usage` (run rows), `task_artifacts`, `run_skills`, `run_memory_context`, task-scoped `egress_allowlist` rows). `task_dependencies`, `tasks.parent_id`, `tasks.base_task_id` and `task_messages.delivered_run_id` reference `tasks` or `runs` without cascade, so a `DELETE FROM tasks` fails as soon as a task has a child or a dependant. `memories`, `memory_changes` and minion rows of `model_usage` reference tasks and runs with `ON DELETE SET NULL`, so a hard delete would erase their provenance.
- `blobs` is content-addressed and shared. Two writers put blobs there through `externalize_block`: transcript events (`df-db/src/transcript/runtime.rs`) and stored tool results (`df-agent-channel/src/tools.rs`, `externalize_images`; `rehydrate_images` fails if a blob is gone). Both refer to blobs by SHA-256 inside JSON. Nothing records which task uses which blob, and nothing deletes blobs.
- The control plane also writes transcript events after a run ended, through `TranscriptWriter::append_control`: pull request sync jobs from the outbox (`df-orchestrator/src/pr/sync.rs`), Git push records, forge webhook events, artifact writes and the memory-loaded event.
- Artifacts keep their content in `task_artifacts.content` (`BYTEA`, max. 3.75 MiB per image, 1 MiB per text, 50 per task). `read-only-workspace-emptydir` (design merged, implementation in progress) adds `task_session_states` (one opaque snapshot per task, max. 8 MiB, `BYTEA`, cascade); a `RunReport` can be resent until it is acknowledged.
- `transcript_messages` (history search) already holds every whole user and agent message as text.
- `audit_log`, `lifecycle_events` and `outbox` carry task ids or keys as text or JSON, without a foreign key. `lifecycle_events` and `outbox` already have their own cleanup.
- The egress log is an in-memory ring buffer in the gateway (max. 1 hour); nothing is persisted per flow.
- `df_orchestrator::Retention` scans hourly on the leader and deletes task volumes, marking `tasks.volume_deleted_at`. Its loop helper `every_period_while_leader` and the stop handling are reusable.
- Metrics: `df-telemetry` sets up an OpenTelemetry meter provider with a Prometheus endpoint on port 9464 (`docs/content/observability/telemetry.md`). No instrument reports database sizes today.
- `human-auth` requires `admin` for settings with instance-wide or security effect (subscriptions, MCP servers).
- `df-db` has only forward migrations.
- `zip` 9.x and `tar` are in `Cargo.lock` as transitive dependencies; `flate2` is a workspace dependency.

## Goals / Non-Goals

**Goals:**

- Board members delete closed tasks and archived chats by hand, on every instance.
- Optional retention by policy, predictable: off unless configured, never earlier than 7 days after a change, visible a week ahead, exemptible, audited.
- Keep every reference to a task or a run valid without new cascade rules.
- A complete, readable export of one task before or without deletion.
- Operators see how much content the database stores.
- A seam that lets artifacts and session snapshots move to object storage later without touching their callers.

**Non-Goals:**

- S3-compatible `BlobStore` implementation: DF-208 (D13).
- Import of an export: rejected for now (D11).
- Audit log retention: DF-209.
- A `task.deleted` lifecycle event: DF-210.
- Undo or restore of a deleted task: rejected.
- Hard delete of `tasks` rows: rejected (D1).
- Physical space reclaim (`VACUUM FULL`): rejected; autovacuum reuses the space, the docs say so.

## Decisions

### D1 — Tombstones for tasks and runs

`tasks` and `runs` rows stay. New columns on `tasks`: `deleted_at TIMESTAMPTZ`, `deleted_by JSONB` (a `Principal`: user, or system with reason `retention`), `purged_at TIMESTAMPTZ`. Check: `deleted_at` and `deleted_by` are both null or both set; `purged_at` only with `deleted_at`.

The tombstone step (one transaction) clears on `tasks`: `description`, `completion_summary`, `status_line`, `pr_body`, `harness_session_id`; on `runs`: `detail`, `completion_summary`, `harness_session_id`, `pod_ip`. It keeps key, kind, number, project, persona, status, title, title source, branch, base branch, PR number/URL/title, parent, base task, creator, archive record and all timestamps; on runs number, state, outcome, finalize reason, SHAs, commit identity and timestamps. `tasks.search` is generated, so it shrinks to the title by itself; history search filters deleted tasks anyway (D9).

Alternative: delete `runs` and keep only `tasks`. Rejected: memory provenance and `memory_changes.run_id` are `ON DELETE SET NULL`, so "undo this run" and the author line would lose the run; usage totals would need a new key.

### D2 — Keep, delete or aggregate, per table

| Table / data | Action | Note |
| --- | --- | --- |
| `tasks` | keep (tombstone) | long texts cleared (D1) |
| `tasks.parent_id`, `tasks.base_task_id` | keep | children and based tasks link to the tombstone |
| `runs` | keep (tombstone) | detail texts cleared (D1) |
| `transcript_events` | delete | in batches (D5) |
| `blobs` | delete if no other task refers to it | via `blob_refs` (D6) |
| `blob_refs` (new) | delete | the task's references, then unreferenced blobs (D6) |
| `transcript_messages` | delete | history-search text |
| `task_messages` | delete | includes `forge_event` bytes; `delivered_run_id` goes with the row |
| `task_artifacts` and their stored content | delete | content through the `BlobStore` (D13) |
| `task_session_states` and stored snapshot | delete | through the `BlobStore` (D13) |
| `stored_blobs` (new) | delete | by the keys of the task's metadata rows, plus a prefix sweep (D13) |
| `tool_calls` | delete | arguments and results |
| `mcp_calls` | delete | per-call records of upstream MCP servers |
| `agent_requests` | delete | decisions are in the audit log |
| `push_check_exceptions` | delete | cascade with `agent_requests` |
| `git_pushes` | delete | per-push details; pushes are in the forge |
| `run_skills` | delete | rendered skill files per run |
| `run_memory_context` | delete | per-run copy of memory text |
| `model_usage` | aggregate, then delete | run rows and minion rows into `model_usage_totals` (D4) |
| `model_usage_totals` (new) | keep | the sums |
| `egress_allowlist` (task scope) | delete | rules of a closed task are dead |
| `task_dependencies` | keep | status of the deleted task is kept, so satisfaction is unchanged |
| `memories`, `memory_changes` | keep | provenance stays valid; UI marks the source deleted |
| `audit_log` | keep | no FK; resource id is the key |
| `lifecycle_events` | keep | own cleanup; payloads hold sandbox and volume events, no content |
| `outbox` | keep | own cleanup; jobs of deleted tasks finish without effect (D9) |
| task volume (PVC) | delete | if `volume_deleted_at` is null, via the existing provider; event `volume.destroyed` reason `retention` |
| egress log | nothing | in memory only, max. 1 hour |

A coverage test lists every foreign key to `tasks`, `runs` and `blobs` from `pg_constraint` (`confrelid`), plus a fixed list of the text-reference tables (`audit_log`, `lifecycle_events`, `outbox`), and fails for any table not in this list. So a later table cannot escape the purge silently.

### D3 — Which tasks, and when

Deletable (spec "Deletable tasks"): status `completed`, `cancelled` or `failed` (chat: archived), no non-terminal run, every subtask closed or deleted, not deleted yet. The tombstone transaction locks the task row, then its subtask rows (`SELECT … WHERE parent_id = $1 ORDER BY id FOR UPDATE`), then checks. A reopen of a subtask locks the subtask row, so either the reopen commits first and the check sees an open subtask, or the deletion commits first and the reopen proceeds afterwards on a child of a deleted parent (allowed, D7). A message, reopen or unarchive of the task itself waits for the task row lock and then sees `deleted_at`.

Manual deletion needs no retention setting: the endpoint, the button and the docs stand on their own. Retention only adds automatic deletion on top.

`tasks.closed_at`: maintained by a `BEFORE UPDATE` trigger on `tasks` that sets it when `status` enters the closed set (or `archived_at` is set on a chat) and clears it when it leaves. One place instead of every status update path in `tasks`, `task_updates`, `chats` and `run_events`. Migration backfills it from the later of `updated_at` and the last run's `ended_at` (chats: `archived_at`). Retention counts from `closed_at`, not from `updated_at`, which a rename changes.

**Effective period:** `projects.task_retention_days` (`NULL` = instance default, `0` = never, `> 0` = days), else `taskRetention.deleteAfterDays` (instance config, `0` = off, default `0`).

**Grace after a change:** each period source has a "changed at" time: `projects.task_retention_changed_at`, and for the instance a one-row table `instance_retention (delete_after_days, changed_at)` that the leader updates at start when the configured value differs. The "changed at" time is set to now only when retention turns on or the period gets shorter; a longer period or "never"/off only stores the value. Due: deletable, `retention_hold = false`, and `max(closed_at + period, changed_at + 7 days) <= now()`. So turning retention on or shortening a period never deletes before the 7-day preview has shown the dates.

### D4 — Usage totals

New table `model_usage_totals (task_id FK tasks, run_id FK runs NULL, minion_job TEXT NULL, model TEXT NOT NULL DEFAULT '', wire_api, requests, unknown_requests, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens)`, unique `(task_id, run_id, minion_job, model, wire_api) NULLS NOT DISTINCT`. The purge sums the task's `model_usage` rows (run rows by run, minion rows by job) into it and deletes them in the same transaction. The usage queries that exist today (per run in `task_views`, minion per task in `model_usage`) read the union of both tables.

Usage records for a deleted task are ignored at ingest (with a log line), from the moment of deletion. A retried gateway batch after the purge therefore cannot be counted twice, and there is no re-summing step. A real late record within the 15 minutes between deletion and purge is lost; accepted, the task is closed and has no active run.

Alternative: keep `model_usage` (about 100 bytes per request). Rejected: busy tasks have thousands of requests, and the per-request time and status add nothing after deletion.

### D5 — Purge job and batches

One loop in `df-orchestrator`, `TaskRetention`, next to `Retention`, with the same `every_period_while_leader` helper and stop signal, hourly. Each scan:

1. If retention is on anywhere (instance or a project period), select due tasks (indexed on `closed_at` where `deleted_at IS NULL`) and tombstone each in its own transaction, with audit entry.
2. Select tasks with `deleted_at <= now() - 15 minutes` and `purged_at` null, oldest first, and purge each: transcript events in batches of 1,000 rows per transaction (`DELETE … WHERE id IN (SELECT id … LIMIT 1000)`), then the other tables of D2 (small, one transaction each), stored artifact and snapshot content through the `BlobStore`, the volume, the blobs (D6), then `purged_at`.

The 15-minute minimum delay lets an export that started before the deletion ("Export first") finish (D11). Every step is idempotent, so a stop or leader change resumes at the next scan. The stop signal is checked between batches. An error while purging one task is logged and the scan goes on with the next task; that task is tried again at the next scan.

Manual delete runs step 1 for one task in the HTTP request. Content is hidden at once because every content endpoint filters `deleted_at`; the bytes leave 15 to 75 minutes later.

### D6 — Blob references

New table `blob_refs (task_id FK tasks, sha256 FK blobs ON DELETE NO ACTION, PRIMARY KEY (task_id, sha256))`. `externalize_block` takes the task id and writes the blob and the reference in one transaction, for every caller (transcript events and stored tool results). The content-addressed store is renamed `TranscriptBlobs` (D13).

Purge, after all events and tool calls of the task are gone, per hash in one transaction: delete the task's reference row; savepoint; `DELETE FROM blobs WHERE sha256 = $1 AND NOT EXISTS (SELECT 1 FROM blob_refs WHERE sha256 = $1)`; on an FK violation roll back to the savepoint (another writer just referenced it); commit. A stop between hashes leaves only references not yet processed, which the next scan handles: no blob can leak.

Races: the `NO ACTION` foreign key from `blob_refs` to `blobs` makes both commit orders safe under READ COMMITTED. Either the writer's reference commits first and the blob delete fails the FK check (rolled back to the savepoint), or the delete commits first and the writer's reference insert fails (the writer retries the put once, which re-creates the blob). With `CASCADE` the other task's reference would vanish silently, so the action is fixed as `NO ACTION`.

Backfill in the migration: hashes from `jsonb_path_query(payload, 'strict $.**.sha256')` over `transcript_events` and over `tool_calls.result`, joined to `blobs` so only existing hashes are inserted; the rest is counted in a migration notice.

`blob_refs` also gives the export (D11) the blob list of a task and the metric (D12) the transcript blob bytes per project.

Alternative: a periodic mark-and-sweep over all payloads. Rejected: a full scan of every transcript payload and tool result per run of the sweep.

### D7 — Subtasks: each on its own schedule

A parent can be deleted when its children are closed or deleted; it does not delete them. Each child is due on its own `closed_at`. The tombstone keeps `parent_id`, so the child shows the parent as deleted. A child reopened later may run again; when it ends, no child-ended message is queued on the deleted parent (log line), and a question it addresses to the parent (`iter3-parent-questions`) goes to the board members' inbox.

Alternative: delete the subtree with the parent. Rejected: one action with many effects, extra confirmation logic, and children may be referenced from elsewhere.

### D8 — Preview and Keep

`tasks.retention_hold BOOLEAN NOT NULL DEFAULT false`. The task page computes the due date (D3, including the grace after a change) and shows it when at most 7 days away (constant). The project settings list tasks due in the next 7 days. Keep toggles `retention_hold`, audited as `task.retention_hold` with the new value. Manual delete ignores the hold.

Changing the project period needs the role `admin` (`human-auth`): it can delete many tasks at once. The save confirmation of a shorter period names how many tasks become due and when.

### D9 — Endpoints, writers and agent paths

- `POST /tasks/{key}/delete` (board members; chats use the same endpoint), `GET /tasks/{key}/export` (D11), `POST /tasks/{key}/retention-hold` (`on` / `off`), project period in the project settings form (General tab, admin only).
- Every content endpoint of a deleted task (transcript, live stream, messages, artifacts, artifact images, new exports) answers `410 Gone`. Task page and chat page render the deleted view.
- One guard for all content writers: `TranscriptWriter` checks `deleted_at` where it takes its per-task lock and returns `DbError::TaskDeleted`. That covers runtime events and every `append_control` caller (PR sync, Git pushes, webhooks, artifacts, memory-loaded). Artifact writes, session snapshot writes and usage ingest check it in their own transactions. Outbox handlers treat `TaskDeleted` as done (no retry).
- Message queueing, reopen, unarchive, rename, mark done and run scheduling check `deleted_at` under the task row lock.
- Factory tools: `read_artifact` and `list_artifacts` on a deleted related task return the error "task <key> was deleted"; `search_history` filters `deleted_at IS NULL`.
- A change notification is published on delete, so lists update live; project counters exclude deleted tasks.

### D10 — Audit

- `task.delete`: resource type `task`, resource id the key, details: kind, project key, `policy` (`manual` or `retention`) and, for retention, `period_days` and its source (`instance` or `project`). Actor: the board member or the system principal with reason `retention`. Written in the tombstone transaction.
- `task.export`: details kind, project key, format version, and the highest transcript event id included. Written when the export starts, before the first byte is sent; an export that breaks off is still audited (the data may have left).
- `task.retention_hold`: the new value.
- Changes of the project period: the existing project settings audit (before and after).
- A change of the instance period seen at leader start: `instance.task_retention` with before and after, system actor.

The purge writes no audit entry (one log line per task with counts).

### D11 — Export archive

**Format: zip.** It opens with a double click on Windows, macOS and Linux, which suits board members who want to read a transcript, not unpack a tarball. `zip` is already in `Cargo.lock`; it becomes a workspace dependency of `df-web` (deflate only, no other features). Its streaming writer (`ZipWriter::new_stream`) writes to a non-seekable writer with data descriptors, so no temporary file is needed; task 6.1 confirms the API before the handler is written. Alternative tar.gz (`tar` + `flate2`, both in the lock file): equally streamable, but needs extra tools on Windows; kept as fallback.

**Layout** (top-level directory `<KEY>/`):

| Entry | Content |
| --- | --- |
| `manifest.json` | `format: "dark-factory-task-export"`, `version: 1`, exported at and by, task fields (key, kind, title, description, persona, project, status, created, closed, parent key, PR link), runs (number, outcome, started, ended, usage per model) |
| `transcript.jsonl` | one line per event in id order: `id`, `run_number`, `seq` or `source_key`, `occurred_at`, `kind`, `schema_version`, `payload` (stored canonical JSON, unchanged; blobs stay as `sha256` references) |
| `conversation.md` | user and agent messages from `transcript_messages`, grouped by run, with author and time; cheap because history search already stores whole messages |
| `artifacts/<name>` | each artifact's bytes, name unchanged (names are already restricted to `[A-Za-z0-9._-]`) |
| `blobs/<sha256>` | each blob the task refers to (from `blob_refs`), no extension; `transcript.jsonl` carries the MIME type |

Not included: session snapshots (opaque harness state, may hold tokens the harness cached), tool call and MCP call records (their content is in the transcript), queued undelivered messages, subtasks.

**Consistency and deletion:** the handler refuses a task that is already deleted. It then reads the bound (highest event id at start) and the artifact and blob lists, and reads by task id without filtering `deleted_at`, so a deletion during the download ("Export first", then Delete) does not cut it short; the 15-minute purge delay (D5) keeps the content in place. Event ids are assigned before commit, so an event committed during the export with a lower id may be missing; the spec says so. If an artifact, blob or page it needs is missing, the writer stops without writing the zip's central directory and the HTTP body ends with an error: the download is visibly broken, never a valid but incomplete archive.

**Streaming:** the handler sends the body through a bounded channel from a `spawn_blocking` writer (the `zip` crate is synchronous). The producer reads events in pages of 1,000 by `id` up to the bound, then artifacts and blobs one at a time. Memory per export: one page of events plus one artifact (≤ 3.75 MiB) or blob. A limit of 2 concurrent exports per replica (semaphore) caps database load; more answer `429`.

**One task per export:** subtasks are tasks with their own page and their own Export; a tree export would mix lifecycles and multiply size. Rejected for now.

**No import guarantee:** the docs and the export dialog say so. `version` in the manifest lets a later import (or tool) know what it reads; a breaking layout change raises it.

**Secrets:** the export holds exactly what the transcript and artifacts hold, including secrets an agent printed or a human pasted. The dialog says so; nothing is masked (masking would make the export unreliable as a record and still miss unknown formats).

### D12 — Storage size metrics

Two gauges, reported only by the leader through an observable gauge callback that reads cached values. Names end without a unit word, so the Prometheus exporter's unit suffix gives `df_storage_size_bytes` and `df_storage_table_size_bytes`:

- `df.storage.size{kind, project}` (By): sums of stored sizes from metadata: `artifact` = `sum(task_artifacts.size)`, `session_snapshot` = `sum(task_session_states.size_bytes)`, `transcript_blob` = `sum(blobs.size)` joined through `blob_refs` (a blob shared by two projects counts in both). Grouped by project key; deleted tasks contribute nothing after the purge.
- `df.storage.table_size{table}` (By): `pg_total_relation_size` (heap, TOAST, indexes) for `transcript_events`, `transcript_messages`, `blobs`, `blob_refs`, `task_artifacts`, `task_session_states`, `stored_blobs`, `tool_calls`, `model_usage`, `audit_log`. This shows the real disk use, including the transcript payloads (often larger than the blobs) and space not yet reused after a purge.

Refresh: every 15 minutes and when the replica becomes leader, in a small loop in `df-orchestrator` (`StorageMetrics`) with `every_period_while_leader`. The size sums read only small heap columns (sizes, keys), not the TOAST data; `pg_total_relation_size` reads the relation's file sizes. A scrape never queries the database. When the replica loses leadership, the cache is cleared and the callback reports nothing.

Alternative: sums kept up to date by triggers or counters on every write. Rejected: more code on every write path for a value nobody needs by the second.

### D13 — `BlobStore` seam

A trait in `df-db`, module `blob_store`, declared where it is consumed (shape; exact async style per the codebase):

```rust
pub trait BlobStore: Send + Sync {
    async fn put(&self, key: &BlobKey, data: Bytes) -> Result<(), BlobStoreError>;
    async fn get(&self, key: &BlobKey) -> Result<Option<Bytes>, BlobStoreError>;
    async fn delete(&self, key: &BlobKey) -> Result<(), BlobStoreError>; // missing key is Ok
}
```

`BlobKey` is a validated relative path built only by `df-db`, **unique per write**: `tasks/<task_id>/artifacts/<name>/<write uuid>` and `tasks/<task_id>/session-state/<write uuid>`. A `put` therefore never overwrites an object that a committed row references, also when an agent writes identical content again or a `RunReport` is resent. The PostgreSQL implementation `PgBlobStore` stores rows in a new table `stored_blobs (key TEXT PRIMARY KEY, size BIGINT, data BYTEA, created_at)`. The existing content-addressed store is renamed `TranscriptBlobs` to free the name.

Users: `artifacts` (column `task_artifacts.content` replaced by `blob_key`) and `task_session_states` (column `data` replaced by `blob_key`). Write order, the same for every future backend:

1. `put` the content under a new key.
2. In the metadata transaction: read the current key with `SELECT … FOR UPDATE`, write the row with the new key, commit.
3. Delete the old key read in step 2, if there was one and it differs from the new key.

Two concurrent writers of the same name each delete the key they replaced. A crash between the steps leaves an unreferenced object, never a row without content. The purge deletes by the keys in the metadata, and a sweep removes `stored_blobs` keys under a purged task's prefix (`tasks/<task_id>/`) that no row references: one query in PostgreSQL, a prefix listing with S3.

The migration moves existing artifact content into `stored_blobs`; snapshots move if `task_session_states` exists by then, else that change creates the column as `blob_key` directly (task 9.1).

**Transcript blobs behind the seam: later.** The safety of D6 rests on the foreign key between `blob_refs` and `blobs` in one database; an object store has no such check, so moving them needs a different reference scheme (for example per-task keys without sharing). That belongs to DF-208, not here.

**Rules for the S3 follow-up (DF-208), fixed now:**

- Only the control plane talks to the blob store. Sandboxes, the runtime and the gateway never get blob store credentials or presigned URLs; artifacts and snapshots keep travelling over the agent channel.
- Browser downloads are streamed through the control plane (no redirect to presigned URLs), so access control and audit stay in one place.
- Credentials come from the instance's credential references, like other secrets; never from the database.
- The bucket is private, encrypted at rest (server-side encryption required), versioning off, so a delete is final.
- The PostgreSQL implementation stays the default; the object store is opt-in per instance. Switching moves existing content with a one-off command, which is audited.
- Keys stay the `BlobKey` paths above.

## Risks / Trade-offs

- [A wrong period deletes much at once] → Off by default; no deletion earlier than 7 days after turning on or shortening (D3); the project list shows what is due; admin-only project period with a count in the confirmation; Keep; audit per task; "Export first"; tombstones keep the task's identity.
- [An export is cut short by a deletion] → Export reads ignore `deleted_at`, purge waits 15 minutes, a missing piece aborts the archive visibly (D11).
- [Sensitive text in a title stays] → Board members rename the task before deleting it. Hard delete is rejected (D1).
- [Large purges load the database] → Batches of 1,000 events, one task at a time, hourly. Space is reused by autovacuum, not returned to the OS (docs; `df.storage.table_size` shows it).
- [A blob is lost while another task stores or uses it] → `blob_refs` covers transcripts and tool results; `NO ACTION` foreign key and per-hash savepoints (D6); test with two concurrent transactions in both orders and a cross-task tool-result test.
- [A background job writes content after the purge] → One guard in `TranscriptWriter` plus checks in artifact, snapshot and usage writes (D9).
- [An export leaks secrets] → Board members only, warning in the dialog, audit entry per export.
- [Exports load the database] → Paged reads, 2 concurrent exports per replica.
- [Moving artifact content into `stored_blobs` touches every artifact read path] → The seam is the point of the change; artifact tests run against the trait; one migration step with a row count check.
- [`read-only-workspace-emptydir` lands its table in parallel] → Task 9.1 names the hand-off; the coverage test of D2 fails if `task_session_states` is not purged.
- [Backfill of `blob_refs` on large instances is slow] → Pre-MVP, small databases; the migration runs once.

## Migration Plan

One forward migration: new columns, tables and trigger, backfill of `closed_at` and `blob_refs`, artifact content moved into `stored_blobs`. No data is deleted until an operator sets `taskRetention.deleteAfterDays` (and 7 days pass) or a board member deletes a task. There is no down migration; a rollback before any deletion means deploying the previous release against a database with extra columns, which it ignores, except artifact content: that previous release reads `task_artifacts.content`, so rolling back after this migration needs a manual SQL copy back from `stored_blobs` (given in the upgrade notes). After a deletion the content is gone; an export is the only copy.

## Open Questions

Product decisions, each with the recommendation the specs follow. Review DF-64 (Grace Hopper) agreed with all except 6, 7, 8, 12 and 17; those are amended below.

1. **Description: keep or clear?** Clear it, together with completion summary, status line and PR body. They can be long and contain sensitive text; title and PR link identify the task.
2. **Automatic retention default: off or generous (for example 180 days)?** Off. Deletion cannot be undone, and an upgrade must not start deleting. Operators turn it on; the docs suggest 180 days.
3. **Audit log: own retention or kept?** Kept in this change. It is small, has no task content, and is the record of the deletions and exports. Own retention later (DF-209).
4. **Subtrees: delete together or each on its own schedule?** Each on its own (D7).
5. **Is `failed` deletable?** Yes. It is in the "Done" group, and a failed task with no new message for the period is abandoned.
6. **Grace: preview window and Keep?** Preview of 7 days on the task page and in project settings, plus Keep (D8), plus no deletion earlier than 7 days after retention is turned on or a period is shortened (D3). No soft-delete period with restore.
7. **Deleted tasks in lists?** Hidden by default; a "Deleted" chip in the task list and a "Deleted" toggle in the chat archive modal show them.
8. **Who may delete by hand, who sets the project period?** Every board member deletes single tasks, like cancel and archive. Changing the project period needs `admin`, because it deletes in bulk.
9. **Runs: tombstone or delete?** Tombstone (D1), needed by memory provenance and usage totals.
10. **`agent_requests` and `git_pushes`: delete or keep?** Delete; the decisions and pushes are in the audit log and the forge.
11. **Lifecycle event `task.deleted`?** Not in this change (DF-210); subscribers learn about the end of a task from the existing events.
12. **Purge delay after a deletion?** At least 15 minutes, then the next hourly scan (15–75 minutes). The minimum lets a running "Export first" complete; content is hidden at once anyway.
13. **Export format: zip or tar.gz?** Zip (D11): opens everywhere without tools; `zip` is already in the lock file.
14. **Export: include blobs (images, files)?** Yes, under `blobs/<sha256>`. They are part of what was said; without them screenshots in the conversation are lost. Size is bounded by what the task stored.
15. **Export: subtasks included?** No, one task per export (D11).
16. **Export: also by agents (factory tool)?** No. Board members only; agents already read artifacts of related tasks, and an agent-side export would be a new path for data to leave.
17. **Export of running tasks?** Allowed; the transcript ends at the highest event id stored when the export started, and events committed meanwhile may be missing.
18. **Export: mask secrets?** No; warn in the dialog and audit (D11).
19. **Metric: `project` attribute on `df.storage.size`?** Yes. Projects are few and operator-created, so the cardinality is small; the per-project view is what tells an operator where to set a shorter period.
20. **Metric: refresh interval?** 15 minutes. Sizes change slowly; a shorter interval adds load without new information.
21. **Transcript blobs behind the `BlobStore` seam now?** No, with DF-208 (D13): their reference safety depends on a foreign key that an object store does not have.
22. **Grace after a period change: how long?** 7 days, the same as the preview window, so every task shows its date before it goes.
23. **Late usage records after a deletion: store or drop?** Drop and log (D4). Re-summing after the purge would count retried batches twice.
