# Design

## Context

- Every table with task or run data references `tasks` or `runs` with `ON DELETE CASCADE` (`runs`, `task_messages`, `transcript_events`, `transcript_messages`, `tool_calls`, `mcp_calls`, `agent_requests`, `push_check_exceptions`, `git_pushes`, `model_usage` (run rows), `task_artifacts`, `run_skills`, `run_memory_context`, task-scoped `egress_allowlist` rows). `task_dependencies`, `tasks.parent_id` and `tasks.base_task_id` reference `tasks` without cascade, so a `DELETE FROM tasks` fails as soon as a task has a child or a dependant. `memories`, `memory_changes` and minion rows of `model_usage` reference tasks and runs with `ON DELETE SET NULL`, so a hard delete would erase their provenance.
- `blobs` is content-addressed and shared: transcript payloads refer to it by SHA-256 inside JSON (`transcript/runtime.rs`, `externalize_blob`). Nothing records which event uses which blob, and nothing deletes blobs.
- Artifacts keep their content in `task_artifacts.content` (`BYTEA`, max. 3.75 MiB per image, 1 MiB per text, 50 per task). `read-only-workspace-emptydir` (design merged, implementation in progress) adds `task_session_states` (one opaque snapshot per task, max. 8 MiB, `BYTEA`, cascade).
- `transcript_messages` (history search) already holds every whole user and agent message as text.
- `audit_log`, `lifecycle_events` and `outbox` carry task ids or keys as text or JSON, without a foreign key. `lifecycle_events` and `outbox` already have their own cleanup.
- The egress log is an in-memory ring buffer in the gateway (max. 1 hour); nothing is persisted per flow.
- `df_orchestrator::Retention` scans hourly on the leader and deletes task volumes, marking `tasks.volume_deleted_at`. Its loop helper `every_period_while_leader` and the stop handling are reusable.
- Metrics: `df-telemetry` sets up an OpenTelemetry meter provider with a Prometheus endpoint on port 9464 (`docs/content/observability/telemetry.md`). No instrument reports database sizes today.
- `zip` 9.x and `tar` are in `Cargo.lock` as transitive dependencies; `flate2` is a workspace dependency.

## Goals / Non-Goals

**Goals:**

- Board members delete closed tasks and archived chats by hand, on every instance.
- Optional retention by policy, predictable: off unless configured, visible a week ahead, exemptible, audited.
- Keep every reference to a task or a run valid without new cascade rules.
- A readable export of one task before or without deletion.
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

The tombstone step (one transaction) clears on `tasks`: `description`, `completion_summary`, `status_line`, `pr_body`, `harness_session_id`; on `runs`: `detail`, `completion_summary`, `harness_session_id`, `pod_ip`. It keeps key, kind, number, project, persona, status, title, title source, branch, base branch, PR number/URL/title, parent, base task, creator, archive record and all timestamps; on runs number, state, outcome, finalize reason, SHAs, commit identity and timestamps. `tasks.search` is generated, so it shrinks to the title by itself.

Alternative: delete `runs` and keep only `tasks`. Rejected: memory provenance and `memory_changes.run_id` are `ON DELETE SET NULL`, so "undo this run" and the author line would lose the run; usage totals would need a new key.

### D2 — Keep, delete or aggregate, per table

| Table / data | Action | Note |
| --- | --- | --- |
| `tasks` | keep (tombstone) | long texts cleared (D1) |
| `runs` | keep (tombstone) | detail texts cleared (D1) |
| `transcript_events` | delete | in batches (D5) |
| `blobs` | delete if unreferenced | via `transcript_blobs` (D6) |
| `transcript_messages` | delete | history-search text |
| `task_messages` | delete | includes `forge_event` bytes |
| `task_artifacts` and their stored content | delete | content through the `BlobStore` (D13) |
| `task_session_states` and stored snapshot | delete | through the `BlobStore` (D13) |
| `tool_calls` | delete | arguments and results |
| `mcp_calls` | delete | per-call records of upstream MCP servers |
| `agent_requests` | delete | decisions are in the audit log |
| `push_check_exceptions` | delete | cascade with `agent_requests` |
| `git_pushes` | delete | per-push details; pushes are in the forge |
| `run_skills` | delete | rendered skill files per run |
| `run_memory_context` | delete | per-run copy of memory text |
| `model_usage` | aggregate, then delete | run rows and minion rows into `model_usage_totals` (D4) |
| `egress_allowlist` (task scope) | delete | rules of a closed task are dead |
| `task_dependencies` | keep | status of the deleted task is kept, so satisfaction is unchanged |
| `memories`, `memory_changes` | keep | provenance stays valid; UI marks the source deleted |
| `audit_log` | keep | no FK; resource id is the key |
| `lifecycle_events`, `outbox` | keep | own cleanup; handlers already tolerate missing data |
| task volume (PVC) | delete | if `volume_deleted_at` is null, via the existing provider; event `volume.destroyed` reason `retention` |
| egress log | nothing | in memory only, max. 1 hour |

A test lists every table with a `task_id` or `run_id` column from `information_schema` and fails for a table not in this list, so a later table cannot escape the purge silently.

### D3 — Which tasks, and when

Deletable (spec "Deletable tasks"): status `completed`, `cancelled` or `failed` (chat: archived), no non-terminal run, every subtask closed or deleted, not deleted yet. The check runs inside the tombstone transaction with the task row locked `FOR UPDATE`, so a concurrent message, reopen or unarchive either commits first (and the check fails) or sees `deleted_at` and is rejected.

Manual deletion needs no retention setting: the endpoint, the button and the docs stand on their own. Retention only adds automatic deletion on top.

New column `tasks.closed_at`: set in the same update that puts a task into a closed status or archives a chat; cleared when it leaves. Migration backfills it from the later of `updated_at` and the last run's `ended_at` (chats: `archived_at`). Retention counts from `closed_at`, not from `updated_at`, which a rename changes.

Effective period: `projects.task_retention_days` (`NULL` = instance default, `0` = never, `> 0` = days), else `taskRetention.deleteAfterDays` (instance config, `0` = off, default `0`). Due: deletable, `retention_hold = false`, `closed_at <= now() - period`.

### D4 — Usage totals

New table `model_usage_totals (task_id FK tasks, run_id FK runs NULL, minion_job TEXT NULL, model TEXT NOT NULL DEFAULT '', wire_api, requests, unknown_requests, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens)`, unique `(task_id, run_id, minion_job, model, wire_api) NULLS NOT DISTINCT`. The purge sums the task's `model_usage` rows (run rows by run, minion rows by job) into it and deletes them in the same transaction. The usage queries (per run, task, persona, project, minion) read the union of both tables. Records that arrive for a purged task (late gateway report) go to `model_usage` and are summed by the next scan: an indexed check for purged tasks with new rows.

Alternative: keep `model_usage` (about 100 bytes per request). Rejected: busy tasks have thousands of requests, and the per-request time and status add nothing after deletion.

### D5 — Purge job and batches

One loop in `df-orchestrator`, `TaskRetention`, next to `Retention`, with the same `every_period_while_leader` helper and stop signal, hourly. Each scan:

1. If retention is on anywhere (instance or a project period), select due tasks (indexed on `closed_at` where `deleted_at IS NULL`) and tombstone each in its own transaction, with audit entry.
2. Select tasks with `deleted_at` set and `purged_at` null, oldest first, and purge each: transcript events in batches of 1,000 rows per transaction (`DELETE … WHERE id IN (SELECT id … LIMIT 1000)`), then the other tables of D2 (small, one transaction each), stored artifact and snapshot content through the `BlobStore`, the volume, the transcript blobs (D6), then `purged_at`.

Every step is idempotent, so a stop or leader change resumes at the next scan. The stop signal is checked between batches.

Manual delete runs step 1 for one task in the HTTP request. Content is hidden at once because every content query filters `deleted_at`; the bytes leave at the next scan (at most an hour). Alternative: purge in the request. Rejected: a large transcript would hold the request and a long transaction.

### D6 — Transcript blob references

New table `transcript_blobs (task_id FK tasks, sha256 FK blobs, PRIMARY KEY (task_id, sha256))`. `externalize_blob` stores the blob and the reference in one transaction. The purge, after all events of the task are gone, deletes the task's references, returns their hashes, and deletes each blob with no other reference (`DELETE FROM blobs WHERE sha256 = $1 AND NOT EXISTS (…)`).

Races: the foreign key from `transcript_blobs` to `blobs` makes both orders safe. If a writer adds a reference while the purge deletes the blob, either the writer's reference commits first and the delete fails the FK check (the purge skips that blob), or the delete commits first and the writer's insert fails the FK check (the writer retries the put once, which re-creates the blob). The migration backfills `transcript_blobs` with `jsonb_path_query(payload, 'strict $.**.sha256')` over existing events.

`transcript_blobs` also gives the export (D11) the blob list of a task and the metric (D12) the transcript blob bytes per project.

Alternative: a periodic mark-and-sweep over all payloads. Rejected: a full scan of every transcript payload per run of the sweep.

### D7 — Subtasks: each on its own schedule

A parent can be deleted when its children are closed or deleted; it does not delete them. Each child is due on its own `closed_at`. The tombstone keeps `parent_id`, so the child shows the parent as deleted. A child that is reopened later and ends sends its child-ended message to a deleted parent: the message is dropped with a log line (spec "Deleted tasks are final").

Alternative: delete the subtree with the parent. Rejected: one action with many effects, extra confirmation logic, and children may be referenced from elsewhere.

### D8 — Preview and Keep

`tasks.retention_hold BOOLEAN NOT NULL DEFAULT false`. The task page computes the due date from `closed_at` and the effective period and shows it when at most 7 days away (constant). The project settings list tasks due in the next 7 days. Keep toggles `retention_hold`, audited as `task.retention_hold` with the new value. Manual delete ignores the hold.

### D9 — Endpoints and agent paths

- `POST /tasks/{key}/delete` (board members; chats use the same endpoint), `GET /tasks/{key}/export` (D11), `POST /tasks/{key}/retention-hold` (`on` / `off`), project setting in the existing project settings form (General tab).
- Every content endpoint of a deleted task (transcript, live stream, messages, artifacts, artifact images, export) answers `410 Gone`. Task page and chat page render the deleted view.
- Message queueing, reopen, unarchive, rename, mark done and run scheduling check `deleted_at` under the task row lock.
- Factory tools: `read_artifact` and `list_artifacts` on a deleted related task return the error "task <key> was deleted"; `search_history` filters `deleted_at IS NULL`; task listings for agents keep deleted tasks with a `deleted` flag.
- A change notification is published on delete, so lists update live.

### D10 — Audit

- `task.delete`: resource type `task`, resource id the key, details: kind, project key, `policy` (`manual` or `retention`) and, for retention, `period_days` and its source (`instance` or `project`). Actor: the board member or the system principal with reason `retention`. Written in the tombstone transaction.
- `task.export`: details kind, project key, format version, and the highest transcript event id included. Written when the export starts, before the first byte is sent; an export that breaks off is still audited (the data may have left).
- `task.retention_hold`: the new value.
- Changes of the project period: the existing project settings audit (before and after).

The purge writes no audit entry (one log line per task with counts).

### D11 — Export archive

**Format: zip.** It opens with a double click on Windows, macOS and Linux, which suits board members who want to read a transcript, not unpack a tarball. `zip` is already in `Cargo.lock`; it becomes a workspace dependency of `df-web` (deflate only, no other features). Its `ZipWriter::new_stream` writes to a non-seekable writer with data descriptors, so no temporary file is needed. Alternative tar.gz (`tar` + `flate2`, both in the lock file): equally streamable, but needs extra tools on Windows; kept as fallback if `zip` turns out awkward.

**Layout** (top-level directory `<KEY>/`):

| Entry | Content |
| --- | --- |
| `manifest.json` | `format: "dark-factory-task-export"`, `version: 1`, exported at and by, task fields (key, kind, title, description, persona, project, status, created, closed, parent key, PR link), runs (number, outcome, started, ended, usage per model) |
| `transcript.jsonl` | one line per event: `id`, `run_number`, `seq` or `source_key`, `occurred_at`, `kind`, `schema_version`, `payload` (stored canonical JSON, unchanged; blobs stay as `sha256` references) |
| `conversation.md` | user and agent messages from `transcript_messages`, grouped by run, with author and time; cheap because history search already stores whole messages |
| `artifacts/<name>` | each artifact's bytes, name unchanged (names are already restricted to `[A-Za-z0-9._-]`) |
| `blobs/<sha256>` | each transcript blob of the task (from `transcript_blobs`), no extension; `transcript.jsonl` carries the MIME type |

Not included: session snapshots (opaque harness state, may hold tokens the harness cached), tool call and MCP call records (their content is in the transcript), queued undelivered messages, subtasks.

**Streaming:** the handler sends the body through a bounded channel from a `spawn_blocking` writer (the `zip` crate is synchronous). The producer reads events in pages of 1,000 by `id` up to the highest id at start (consistent end without a long transaction), then artifacts and blobs one at a time. Memory per export: one page of events plus one artifact (≤ 3.75 MiB) or blob. A limit of 2 concurrent exports per replica (semaphore) caps database load; more answer `429`.

**One task per export:** subtasks are tasks with their own page and their own Export; a tree export would mix lifecycles and multiply size. Rejected for now.

**No import guarantee:** the docs and the export dialog say so. `version` in the manifest lets a later import (or tool) know what it reads; a breaking layout change raises it.

**Secrets:** the export holds exactly what the transcript and artifacts hold, including secrets an agent printed or a human pasted. The dialog says so; nothing is masked (masking would make the export unreliable as a record and still miss unknown formats).

### D12 — Storage size metrics

Two gauges, reported only by the leader through an observable gauge callback that reads cached values:

- `df.storage.bytes{kind, project}`: sums of stored sizes from metadata: `artifact` = `sum(task_artifacts.size)`, `session_snapshot` = `sum(task_session_states.size_bytes)`, `transcript_blob` = `sum(blobs.size)` joined through `transcript_blobs` (a blob shared by two projects counts in both). Grouped by project key; deleted tasks contribute nothing after the purge.
- `df.storage.table_bytes{table}`: `pg_total_relation_size` (heap, TOAST, indexes) for `transcript_events`, `transcript_messages`, `blobs`, `task_artifacts`, `task_session_states`, `stored_blobs`, `model_usage`, `audit_log`. This shows the real disk use, including the transcript payloads (often larger than the blobs) and space not yet reused after a purge.

Refresh: every 15 minutes and when the replica becomes leader, in a small loop in `df-orchestrator` (`StorageMetrics`) with `every_period_while_leader`. The size sums read only small heap columns (sizes, keys), not the TOAST data; `pg_total_relation_size` reads catalog statistics. A scrape never queries the database. When the replica loses leadership, the cache is cleared and the callback reports nothing.

Alternative: sums kept up to date by triggers or counters on every write. Rejected: more code on every write path for a value nobody needs by the second.

### D13 — `BlobStore` seam

A trait in `df-db`, module `blob_store`, declared where it is consumed:

```rust
#[async_trait]
pub trait BlobStore: Send + Sync {
    async fn put(&self, key: &BlobKey, data: Bytes) -> Result<(), BlobStoreError>;
    async fn get(&self, key: &BlobKey) -> Result<Option<Bytes>, BlobStoreError>;
    async fn delete(&self, key: &BlobKey) -> Result<(), BlobStoreError>; // missing key is Ok
}
```

`BlobKey` is a validated relative path built only by `df-db`: `tasks/<task_id>/artifacts/<name>/<sha256>` and `tasks/<task_id>/session-state/<run_id>`. The PostgreSQL implementation `PgBlobStore` stores rows in a new table `stored_blobs (key TEXT PRIMARY KEY, size BIGINT, data BYTEA, created_at)`. The existing content-addressed store is renamed `TranscriptBlobs` to free the name.

Users: `artifacts` (column `task_artifacts.content` replaced by `blob_key`) and `task_session_states` (column `data` replaced by `blob_key`). Write order, the same for every future backend: put the content under a new key, commit the metadata row, then delete the replaced key. A crash between the steps leaves an unreferenced object, never a row without content; the purge deletes by the keys in the metadata, and a sweep for unreferenced `stored_blobs` keys under a deleted task's prefix covers crash leftovers (one query in PostgreSQL; with S3 a prefix listing).

The migration moves existing artifact content into `stored_blobs`; snapshots move if `task_session_states` exists by then, else that change creates the column as `blob_key` directly (task 6.1).

**Transcript blobs behind the seam: later.** The safety of D6 rests on the foreign key between `transcript_blobs` and `blobs` in one database; an object store has no such check, so moving them needs a different reference scheme (for example per-task keys without sharing). That belongs to the S3 follow-up, not here.

**Rules for the S3 follow-up (DF-208), fixed now:**

- Only the control plane talks to the blob store. Sandboxes, the runtime and the gateway never get blob store credentials or presigned URLs; artifacts and snapshots keep travelling over the agent channel.
- Browser downloads are streamed through the control plane (no redirect to presigned URLs), so access control and audit stay in one place.
- Credentials come from the instance's credential references, like other secrets; never from the database.
- The PostgreSQL implementation stays the default; the object store is opt-in per instance. Switching moves existing content with a one-off command.
- Keys stay the `BlobKey` paths above; the bucket is private and versioning is off, so a delete is final.

## Risks / Trade-offs

- [A wrong period deletes much at once] → Off by default; the project list shows what is due within 7 days; Keep; audit per task; "Export first"; tombstones keep the task's identity. The docs tell operators to check the preview before enabling.
- [Sensitive text in a title stays] → Board members rename the task before deleting it. Hard delete is rejected (D1).
- [Large purges load the database] → Batches of 1,000 events, one task at a time, hourly. Space is reused by autovacuum, not returned to the OS (docs; `df.storage.table_bytes` shows it).
- [A transcript blob is lost while another run stores it] → Foreign key on `transcript_blobs` (D6), test with two concurrent transactions in both orders.
- [An export leaks secrets] → Board members only, warning in the dialog, audit entry per export.
- [Exports load the database] → Paged reads, 2 concurrent exports per replica.
- [Moving artifact content into `stored_blobs` touches every artifact read path] → The seam is the point of the change; artifact tests run against the trait; one migration step with a row count check.
- [`read-only-workspace-emptydir` lands its table in parallel] → Task 6.1 names the hand-off; the coverage test of D2 fails if `task_session_states` is not purged.
- [Backfill of `transcript_blobs` on large instances is slow] → Pre-MVP, small databases; the migration runs once.

## Migration Plan

One migration: new columns and tables, backfill of `closed_at` and `transcript_blobs`, artifact content moved into `stored_blobs`. No data is deleted until an operator sets `taskRetention.deleteAfterDays` or a board member deletes a task. Rollback: before any deletion, a down step can move artifact content back; after a deletion the content is gone (no restore; the export is the only copy).

## Open Questions

Product decisions, each with the recommendation the specs follow:

1. **Description: keep or clear?** Clear it, together with completion summary, status line and PR body. They can be long and contain sensitive text; title and PR link identify the task.
2. **Automatic retention default: off or generous (for example 180 days)?** Off. Deletion cannot be undone, and an upgrade must not start deleting. Operators turn it on; the docs suggest 180 days.
3. **Audit log: own retention or kept?** Kept in this change. It is small, has no task content, and is the record of the deletions and exports. Own retention later (Kaneo backlog).
4. **Subtrees: delete together or each on its own schedule?** Each on its own (D7).
5. **Is `failed` deletable?** Yes. It is in the "Done" group, and a failed task with no new message for the period is abandoned.
6. **Grace: preview window and Keep?** Preview of 7 days on the task page and in project settings, plus Keep (D8). No soft-delete period with restore.
7. **Deleted tasks in lists?** Hidden by default, a "Deleted" filter shows them; the deleted chat drops out of the archive.
8. **Who may delete by hand?** Every board member, like cancel and archive. Alternative: admins only.
9. **Runs: tombstone or delete?** Tombstone (D1), needed by memory provenance and usage totals.
10. **`agent_requests` and `git_pushes`: delete or keep?** Delete; the decisions and pushes are in the audit log and the forge.
11. **Lifecycle event `task.deleted`?** Not in this change (Kaneo backlog); subscribers learn about the end of a task from the existing events.
12. **Purge delay after a manual delete?** Up to one hour (next scan); content is hidden at once. Alternative: wake the scan by notification for faster removal.
13. **Export format: zip or tar.gz?** Zip (D11): opens everywhere without tools; `zip` is already in the lock file.
14. **Export: include transcript blobs (images, files)?** Yes, under `blobs/<sha256>`. They are part of what was said; without them screenshots in the conversation are lost. Size is bounded by what the task stored.
15. **Export: subtasks included?** No, one task per export (D11).
16. **Export: also by agents (factory tool)?** No. Board members only; agents already read artifacts of related tasks, and an agent-side export would be a new path for data to leave.
17. **Export of running tasks?** Allowed; the archive ends at the last event stored when the export started.
18. **Export: mask secrets?** No; warn in the dialog and audit (D11).
19. **Metric: `project` attribute on `df.storage.bytes`?** Yes. Projects are few and operator-created, so the cardinality is small; the per-project view is what tells an operator where to set a shorter period.
20. **Metric: refresh interval?** 15 minutes. Sizes change slowly; a shorter interval adds load without new information.
21. **Transcript blobs behind the `BlobStore` seam now?** No, with the S3 follow-up (D13): their reference safety depends on a foreign key that an object store does not have.
