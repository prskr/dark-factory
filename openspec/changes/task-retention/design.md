# Design

## Context

- Every table with task or run content references `tasks` or `runs` with `ON DELETE CASCADE` (`runs`, `task_messages`, `transcript_items` (change `transcript-items`, which lands first and replaces `transcript_events` and `transcript_messages`), `tool_calls`, `mcp_calls`, `agent_requests`, `push_check_exceptions`, `git_pushes`, `model_usage` (run rows), `task_artifacts`, `run_skills`, `run_memory_context`, task-scoped `egress_allowlist` rows). `task_dependencies`, `tasks.parent_id`, `tasks.base_task_id` and `task_messages.delivered_run_id` reference `tasks` or `runs` without cascade, so a `DELETE FROM tasks` fails as soon as a task has a child or a dependant. `memories`, `memory_changes` and minion rows of `model_usage` reference tasks and runs with `ON DELETE SET NULL`, so a hard delete would erase their provenance.
- `blobs` is content-addressed and shared. Two writers put blobs there through `externalize_block`: the transcript item writer (`df-db/src/transcript/`, change `transcript-items`) and stored tool results (`df-agent-channel/src/tools.rs`, `externalize_images`; `rehydrate_images` fails if a blob is gone). Both refer to blobs by SHA-256 inside JSON. Nothing records which task uses which blob, and nothing deletes blobs.
- The control plane also writes control-plane transcript items after a run ended (runtime items of an ended run are frozen, `transcript-items` D8): pull request sync jobs from the outbox (`df-orchestrator/src/pr/sync.rs`), Git push records, forge webhook events, artifact writes and the memory-loaded event.
- Artifacts keep their content in `task_artifacts.content` (`BYTEA`, max. 3.75 MiB per image, 1 MiB per text, 50 per task). `read-only-workspace-emptydir` (design merged, implementation in progress) adds `task_session_states` (one opaque snapshot per task, max. 8 MiB, `BYTEA`, cascade); a `RunReport` can be resent until it is acknowledged.
- `transcript_items` holds every whole user and agent message (history search indexes its `text`), so no reader joins chunks.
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
| `transcript_items` | delete | in batches (D5); includes the history-search text |
| `blobs` | delete if no other task refers to it | via `blob_refs` (D6) |
| `blob_refs` (new) | delete | the task's references, then unreferenced blobs (D6) |
| `task_messages` | delete | includes `forge_event` bytes; `delivered_run_id` goes with the row |
| `task_artifacts` and their stored content | delete | content through the `BlobStore` (D13) |
| `task_session_states` and stored snapshot | delete | through the `BlobStore` (D13) |
| `stored_blobs` (new) | delete | by the keys of the task's metadata rows, plus a sweep of unreferenced keys older than 24 hours (D13) |
| `task_export_leases` (new) | delete | rows end with their export; expired ones are removed by the scan (D11) |
| `tool_calls` | delete | arguments and results |
| `mcp_calls` | delete | per-call records of upstream MCP servers |
| `agent_requests` | delete | decisions are in the audit log |
| `push_check_exceptions` | delete | cascade with `agent_requests` |
| `git_pushes` | delete | per-push details; pushes are in the forge |
| `run_skills` | delete | rendered skill files per run |
| `run_memory_context` | delete | per-run copy of memory text |
| `task_summaries` | delete | minion summary text of the transcript |
| `model_usage` | aggregate, then delete | run rows and minion rows into `model_usage_totals` (D4) |
| `model_usage_totals` (new) | keep | the sums |
| `egress_allowlist` (task scope) | delete | rules of a closed task are dead |
| `task_dependencies` | keep | status of the deleted task is kept, so satisfaction is unchanged |
| `routines.last_task_id` | keep | the routine links to the tombstone |
| `memories`, `memory_changes` | keep | provenance stays valid; UI marks the source deleted |
| `audit_log` | keep | no FK; resource id is the key |
| `lifecycle_events` | keep | own cleanup; payloads hold sandbox and volume events, no content |
| `outbox` | keep | own cleanup; jobs of deleted tasks finish without effect (D9) |
| task volume (PVC) | delete | if `volume_deleted_at` is null, via the existing provider; event `volume.destroyed` reason `retention` |
| egress log | nothing | in memory only, max. 1 hour |

A coverage test lists every foreign key to `tasks`, `runs` and `blobs` from `pg_constraint` (`confrelid`), plus a fixed list of the text-reference tables (`audit_log`, `lifecycle_events`, `outbox`), and fails for any table not in this list. So a later table cannot escape the purge silently.

### D3 — Which tasks, and when

Deletable (spec "Deletable tasks"): the task and every task below it (its subtree, D7) that is not deleted yet is `completed`, `cancelled` or `failed` (chat: archived) and has no non-terminal run, and the task itself is not deleted yet. The tombstone transaction locks the task row, then the rows of its subtree (recursive query on `parent_id`, `ORDER BY id FOR UPDATE`), then runs the recursive query again. A child inserted under a descendant while the locks were taken is missing from the first result; if the second query finds rows that are not locked yet, it locks them and repeats until a query returns no new row. Only then it checks. A reopen of a subtask locks the subtask row, so either the reopen commits first and the check sees an open subtask, or the deletion commits first and the reopen sees `deleted_at` and is rejected. A message, reopen or unarchive of the task itself waits for the task row lock and then sees `deleted_at`.

Manual deletion needs no retention setting: the endpoint, the button and the docs stand on their own. Retention only adds automatic deletion on top.

`tasks.closed_at`: maintained by a `BEFORE UPDATE` trigger on `tasks` that sets it when `status` enters the closed set (or `archived_at` is set on a chat) and clears it when it leaves. One place instead of every status update path in `tasks`, `task_updates`, `chats` and `run_events`. Migration backfills it from the later of `updated_at` and the last run's `ended_at` (chats: `archived_at`). Retention counts from `closed_at`, not from `updated_at`, which a rename changes.

**Effective period:** `projects.task_retention_days` (`NULL` = instance default, `0` = never, `> 0` = days), else `taskRetention.deleteAfterDays` (instance config, `0` = off, default `0`).

**Grace after a change:** two "changed at" times: `projects.task_retention_changed_at`, and for the instance a one-row table `instance_retention (delete_after_days, changed_at)` that the leader updates at start when the configured value differs. A change sets its time to now when it turns retention on or shortens the **effective** period of the affected tasks; a change that only lengthens it (or turns it off) stores the value without touching the time. The project time is computed from the effective period before and after the change, so moving a project from its own period or "never" to the instance default (`NULL`) also starts the grace when the inherited period is shorter (`0 → NULL` with an instance period, `180 → NULL` with an instance period of 30). Due (a tree, by its task without a parent, D7): deletable, no `retention_hold` in the tree, and `max(closed_at + period, instance changed_at + 7 days, project changed_at + 7 days) <= now()`. Both times apply whichever source is effective, so a later switch of the source cannot skip a grace that already started. Turning retention on or shortening a period never deletes before the 7-day preview has shown the dates.

### D4 — Usage totals

New table `model_usage_totals (task_id FK tasks, run_id FK runs NULL, minion_job TEXT NULL, model TEXT NOT NULL DEFAULT '', wire_api, requests, unknown_requests, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens)`, unique `(task_id, run_id, minion_job, model, wire_api) NULLS NOT DISTINCT`. The purge takes the task's `model_usage` rows in batches of 1,000; per batch, in one transaction, it adds their sums to `model_usage_totals` (`INSERT … ON CONFLICT DO UPDATE SET … = … + EXCLUDED…`) and deletes exactly those rows. A retry after a crash finds only rows that were not summed yet, so totals are never counted twice. The usage queries that exist today (per run in `task_views`, minion per task in `model_usage`) read the union of both tables.

Usage records for a deleted task are ignored at ingest (with a log line), from the moment of deletion. A retried gateway batch after the purge therefore cannot be counted twice, and there is no re-summing step. A real late record within the 15 minutes between deletion and purge is lost; accepted, the task is closed and has no active run.

Alternative: keep `model_usage` (about 100 bytes per request). Rejected: busy tasks have thousands of requests, and the per-request time and status add nothing after deletion.

### D5 — Purge job and batches

One loop in `df-orchestrator`, `TaskRetention`, next to `Retention`, with the same `every_period_while_leader` helper and stop signal, hourly. Each scan:

1. If retention is on anywhere (instance or a project period), select due tasks (indexed on `closed_at` where `deleted_at IS NULL`) and tombstone each in its own transaction, with audit entry. That transaction locks the task row (D3) and checks again that the task is due and has no `retention_hold`, so a Keep that commits after the selection wins. Manual delete ignores the hold.
2. Select tasks with `deleted_at <= now() - 15 minutes`, `purged_at` null and no live export lease (D11), oldest first, claim each (`purge_started_at`, under the task row lock, D11) and purge it: the tables whose rows grow with the task's history (`transcript_items`, `tool_calls`, `model_usage` as in D4) in batches of 1,000 rows per transaction (`DELETE … WHERE id IN (SELECT id … LIMIT 1000)`); stored artifact and snapshot content through the `BlobStore`, before the rows that hold their keys (a missing key counts as deleted, so a retry repeats it safely); then the other tables of D2, which hold a few rows per task or run (one transaction each); the volume; the blobs (D6); then `purged_at`.
3. Sweep `stored_blobs` keys of any task, live or deleted, that no row references and whose `created_at` is more than 24 hours old (D13).

The 15-minute minimum delay and the export lease let an export that started before the deletion ("Export first") finish (D11). Every step is idempotent, so a stop or leader change resumes at the next scan. The stop signal is checked between batches. An error while purging one task is logged and the scan goes on with the next task; that task is tried again at the next scan.

Manual delete runs step 1 for one task in the HTTP request. Content is hidden at once because every content endpoint filters `deleted_at`; the bytes leave 15 to 75 minutes later.

### D6 — Blob references

New table `blob_refs (task_id FK tasks, sha256 FK blobs ON DELETE NO ACTION, PRIMARY KEY (task_id, sha256))`. `externalize_block` takes the task id and writes the blob and the reference in one transaction, for every caller (the transcript item writer and stored tool results). The content-addressed store is renamed `TranscriptBlobs` (D13).

Purge, after all transcript items and tool calls of the task are gone, per hash in one transaction: delete the task's reference row; savepoint; `DELETE FROM blobs WHERE sha256 = $1 AND NOT EXISTS (SELECT 1 FROM blob_refs WHERE sha256 = $1)`; on an FK violation roll back to the savepoint (another writer just referenced it); commit. A stop between hashes leaves only references not yet processed, which the next scan handles: no blob can leak.

Races: the `NO ACTION` foreign key from `blob_refs` to `blobs` makes both commit orders safe under READ COMMITTED. Either the writer's reference commits first and the blob delete fails the FK check (rolled back to the savepoint), or the delete commits first and the writer's reference insert fails (the writer retries the put once, which re-creates the blob). With `CASCADE` the other task's reference would vanish silently, so the action is fixed as `NO ACTION`.

Backfill in the migration: hashes from `jsonb_path_query(payload, 'lax $.**.sha256 ? (@.type() == "string")')` over `transcript_items.payload` and over `tool_calls.result` (lax mode skips the many payloads without a `sha256` member instead of raising an error), joined to `blobs` so only existing hashes are inserted; the rest is counted in a migration notice.

Rolling update: replicas of the previous release write transcript items and tool results without `blob_refs`, so a blob they reference could look unreferenced. The purge therefore deletes only the task's `blob_refs` rows in this release and leaves `blobs` alone. The contract release (D13) backfills `blob_refs` again for transcript items with a revision above the highest revision of the first backfill and for tool calls with an id above the highest id of the first backfill, then turns on the blob deletion above and deletes, once, the blobs no reference covers. Until then transcript blobs of deleted tasks stay stored; accepted, they are small next to the transcripts.

`blob_refs` also gives the export (D11) the blob list of a task and the metric (D12) the transcript blob bytes per project.

Alternative: a periodic mark-and-sweep over all payloads. Rejected: a full scan of every transcript payload and tool result per run of the sweep.

### D7 — Subtasks: deleted with their parent

Deleting a task deletes its whole subtree (subtasks at every depth) in the same transaction: every task of the subtree that is not deleted yet gets a tombstone and its own `task.delete` audit entry, which names the task the deletion started from. Subtasks lose their context when the parent is gone (decided by Peter Kurfer). A subtask can still be deleted on its own; that deletes its subtree and leaves its parent.

Automatic retention looks at whole trees: only tasks without a parent (`parent_id IS NULL`) are candidates; a subtask of a chat belongs to the chat's tree, although the glossary counts it as a top-level task. A tree is due when its task without a parent is due (its `closed_at`, the effective period of its project, the grace times), every task in it is closed and none is kept. A tree with a task that is still open is skipped until the whole tree is closed. A subtask closed shortly before its tree becomes due is deleted with it, so subtasks can be deleted much sooner after their own close than the task without a parent. Accepted for the first iteration; to be revisited if it is a problem in practice.

Because a deleted task's subtasks are deleted too and deleted tasks are final, no live subtask under a deleted parent exists: no child-ended messages or questions to a deleted parent, and the task list needs no promotion of orphaned subtasks.

Alternative: each subtask on its own schedule, the parent deleted alone. Rejected by Peter Kurfer: subtasks without their parent lack context.

### D8 — Preview and Keep

`tasks.retention_hold BOOLEAN NOT NULL DEFAULT false`. The task page computes the due date of the task's tree (D3, D7, including the grace after a change) and shows it when at most 7 days away (constant); Keep is offered on every task that automatic retention applies to, whatever its due date. The project settings list the trees due in the next 7 days by their task without a parent. Keep toggles `retention_hold`, audited as `task.retention_hold` with the new value; a kept task anywhere in a tree keeps the whole tree from automatic deletion. Manual delete ignores the hold. The delete confirmation names the subtasks that are deleted with the task.

Changing the project period needs the role `admin` (`human-auth`): it can delete many tasks at once. The save confirmation of a shorter period names how many tasks become due and when.

### D9 — Endpoints, writers and agent paths

- `POST /tasks/{key}/delete` (board members; chats use the same endpoint), `GET /tasks/{key}/export` (D11), `POST /tasks/{key}/retention-hold` (`on` / `off`), project period in the project settings form (General tab, admin only).
- Every content endpoint of a deleted task (transcript, live stream, messages, artifacts, artifact images, new exports) answers `410 Gone`. Task page and chat page render the deleted view.
- One guard for all content writers: the transcript item writer (`transcript-items`) checks `deleted_at` where it takes its per-task lock and returns `DbError::TaskDeleted`. That covers items built from runtime events (drafts included) and every control-plane item writer (PR sync, Git pushes, webhooks, artifacts, memory-loaded). Artifact writes, session snapshot writes and usage ingest check it in their own transactions. Outbox handlers treat `TaskDeleted` as done (no retry).
- Tool calls: the batch reads the run before it persists, so a check at batch admission is not enough. The tool-call claim, `store_result`, and the blob and `blob_refs` writes of a result each read `deleted_at` under the task row lock (`FOR SHARE`) in the same transaction as the write and fail with `DbError::TaskDeleted`. The claim-time check also stops the forge call when the deletion committed first. A call already claimed before the deletion may still store its result; the purge removes it with the other `tool_calls`.
- Task list: open rows and scoped lists leave out deleted subtasks (links on the task page stay).
- Message queueing, reopen, unarchive, rename, mark done and run scheduling check `deleted_at` under the task row lock.
- Subtask creation (`create_task` with a parent, also when the call was claimed before the parent's deletion) locks the parent row `FOR SHARE` in the insert transaction and fails with `TaskDeleted` when the parent is deleted. This serializes with the tombstone's `FOR UPDATE` on the parent; a child that commits first is seen by the subtree check (D3).
- Factory tools: `read_artifact` and `list_artifacts` on a deleted related task return the error "task <key> was deleted"; `search_history` filters `deleted_at IS NULL`.
- A change notification is published on delete, so lists update live; project counters exclude deleted tasks.

### D10 — Audit

- `task.delete`: resource type `task`, resource id the key, details: kind, project key, `policy` (`manual` or `retention`) and, for retention, `period_days` and its source (`instance` or `project`); for a subtask deleted with its parent, `deleted_with` (the key the deletion started from). Actor: the board member or the system principal with reason `retention`. Written in the tombstone transaction.
- `task.export`: details kind, project key, format version, and the highest transcript item id included. Written when the export starts, before the first byte is sent; an export that breaks off is still audited (the data may have left).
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
| `transcript.jsonl` | one line per transcript item in id order: `id`, `run_number`, `turn_id`, `revision`, `kind`, `state`, `occurred_at`, `schema_version`, `payload` (stored canonical JSON of `transcript.v1.Item`, unchanged; blobs stay as `sha256` references). Every item with an id up to the bound (see Admission), in its state when read |
| `conversation.md` | user message items (visible text) and agent message items, grouped by run, with author and time; interrupted items marked "(interrupted)". Thoughts, hidden user content (wake-up messages, instructions), tool calls and other items are left out, as in history search; they stay in `transcript.jsonl` |
| `artifacts/<name>` | each artifact's bytes, name unchanged (names are already restricted to `[A-Za-z0-9._-]`) |
| `blobs/<sha256>` | each blob the task refers to, no extension; `transcript.jsonl` carries the MIME type. The list is the union of `blob_refs` and the hashes found in the payloads of the items written to `transcript.jsonl` (same JSON path as the backfill), so a reference the backfill skipped is still checked |

Not included: session snapshots (opaque harness state, may hold tokens the harness cached), tool call and MCP call records (their content is in the transcript), queued undelivered messages, subtasks.

**Admission:** one transaction locks the task row `FOR SHARE`, refuses a deleted task, reads every manifest field (task, runs, usage), the item bound (highest transcript item id of the task) and the artifact list, writes the `task.export` audit entry and inserts an export lease. A deletion therefore commits either before admission (the export is refused) or after it (the manifest already holds the description and other fields the tombstone clears).

**Export lease:** table `task_export_leases (id UUID PRIMARY KEY, task_id FK tasks, expires_at, finished_at NULL, failed_at NULL)`. The handler renews `expires_at = now() + 5 minutes` every minute while it streams and records the outcome when the stream ends or the client goes away (see Outcome). The purge skips a task with an unexpired lease (D5), so a slow download (client backpressure, no limit on the total time) is never cut short; a crashed replica's lease expires after 5 minutes. A download that makes no progress (the client accepts no bytes) for 10 minutes is aborted like a failed renewal, so a stalled client holds neither an export slot nor the purge.

Purge claim and renewal take the task row lock: before it deletes anything, the purge locks the task row `FOR UPDATE`, checks that no unexpired lease exists and sets `tasks.purge_started_at`, in one transaction. A renewal locks the task row `FOR SHARE` and extends only a lease that has not expired, on a task without `purge_started_at`. A renewal that fails stops the export with the same error as a missing blob (no central directory). An export whose lease is live is never purged under it.

**Outcome:** when the handler has written the central directory it sets `finished_at` on its lease row instead of deleting it; a failure sets `failed_at`. The delete confirmation reads this to know that "Export first" succeeded (task-ui). The scan removes lease rows that ended more than an hour ago, and expired ones.

**Consistency:** after admission the export reads by task id without filtering `deleted_at`. Items are read by `id` in pages up to the bound (`id <= bound`), each in its current state. Items are updated in place, so the state at admission cannot be read later; filtering by revision would drop a message that was streaming or a tool call that finished during the download entirely. An item inserted after admission has a higher id and is left out of this export; items of ended runs are frozen (`transcript-items` D8), so a closed task exports exactly its state. If an artifact, a blob or a page it needs is missing, including a blob that a written item refers to, the writer stops without writing the zip's central directory and the HTTP body ends with an error: the download is visibly broken, never a valid but incomplete archive.

**Streaming:** the handler sends the body through a bounded channel from a `spawn_blocking` writer (the `zip` crate is synchronous). The producer reads transcript items in pages of 1,000 by `id` up to the bound, then artifacts and blobs one at a time. Memory per export: one page of items plus one artifact (≤ 3.75 MiB) or blob. A limit of 2 concurrent exports per replica (semaphore) caps database load; more answer `429`.

**Board members only:** no factory tool for agents. Agents already read artifacts of related tasks; an export by agents would be a new path for data to leave.

**One task per export:** subtasks are tasks with their own page and their own Export; a tree export would mix lifecycles and multiply size. Rejected for now (confirmed by Peter Kurfer). Since a deletion takes the subtree (D7), "Export first" in the delete confirmation exports the task itself; the confirmation lists the subtasks, and each links to its own page with its own Export.

**No import guarantee:** the docs and the export dialog say so. `version` in the manifest lets a later import (or tool) know what it reads; a breaking layout change raises it.

**Secrets:** the export holds exactly what the transcript and artifacts hold, including secrets an agent printed or a human pasted. The dialog says so; nothing is masked (masking would make the export unreliable as a record and still miss unknown formats).

### D12 — Storage size metrics

Two gauges, reported only by the leader through an observable gauge callback that reads cached values. Names end without a unit word, so the Prometheus exporter's unit suffix gives `df_storage_size_bytes` and `df_storage_table_size_bytes`:

- `df.storage.size{kind, project}` (By): sums of stored sizes from metadata: `artifact` = `sum(task_artifacts.size)`, `session_snapshot` = `sum(task_session_states.size_bytes)`, `transcript_blob` = `sum(blobs.size)` over the distinct (project, hash) pairs reached through `blob_refs` (a blob shared by two tasks of one project counts once; shared by two projects, it counts in both). Grouped by project key (projects are few and created by operators, so the cardinality is small, and the per-project view shows where a shorter period helps); deleted tasks contribute nothing after the purge.
- `df.storage.table_size{table}` (By): `pg_total_relation_size` (heap, TOAST, indexes) for `transcript_items`, `blobs`, `blob_refs`, `task_artifacts`, `task_session_states`, `stored_blobs`, `tool_calls`, `model_usage`, `audit_log`, and `image_build_logs` (change `image-build-retention`). This shows the real disk use, including the transcript payloads (often larger than the blobs) and space not yet reused after a purge.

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

Users: `artifacts` (column `task_artifacts.content` replaced by `blob_key`, in two releases, see below) and `task_session_states` (column `data` replaced by `blob_key`). Write order, the same for every future backend:

1. `put` the content under a new key.
2. In the metadata transaction: lock the new key's `stored_blobs` row `FOR SHARE` and fail if it is gone (the sweep took it; the writer puts again under a new key), read the current key with `SELECT … FOR UPDATE`, write the row with the new key, commit. The sweep deletes key by key: it locks the `stored_blobs` row `FOR UPDATE`, checks again that no row references it, then deletes. Writer and sweep therefore serialize on the key row, and no metadata row can point at swept content.
3. Delete the old key read in step 2, if there was one and it differs from the new key.

Two concurrent writers of the same name each delete the key they replaced. A crash between the steps leaves an unreferenced object, never a row without content.

Readers: a reader that read the old key from the metadata and then finds it missing (replaced in between) reads the metadata once more and gets the new key. An export reads the artifact list at admission (D11); if an artifact is replaced while the export runs, its old key is gone and the export aborts as "content gone during export". The board member exports again. Accepted: an agent replacing an artifact during an export is rare, and the result is visible, never an incomplete archive.

Writes for deleted tasks: before step 1 the writer checks `deleted_at` and refuses a deleted task; the metadata transaction (step 2) checks it again under the task row lock and fails with `TaskDeleted`, and the writer then deletes the key it put. Only a writer that passed the first check before the deletion and crashed after its `put` can leave bytes behind. The purge deletes by the keys in the metadata. The sweep of D5 step 3 removes every key that no `task_artifacts` or `task_session_states` row references and whose `created_at` is more than 24 hours old, on every scan, for live and deleted tasks alike: it covers a writer that crashed after its `put` (live task) and a `put` that landed after the purge (deleted task). In PostgreSQL it is one anti-join on `stored_blobs`. The 24 hours protect a writer between its `put` and its metadata commit, which are milliseconds apart; the threshold is a constant. With S3 (DF-208) the sweep lists keys, so it may run less often.

The move follows expand/contract (ADR 0012), so replicas of the previous release keep working during a rolling update:

1. **Expand (this change):** add `blob_key` (nullable) and keep `content`. The migration copies existing content into `stored_blobs` and sets `blob_key`, leaving `content` in place. New code reads `blob_key` when set, else `content`; it writes through the `BlobStore` and sets `content` to `NULL` on rows it writes. A row written by an old replica during the rollout has only `content` and stays readable.
2. **Contract (a later release, after the previous one is no longer deployed):** move the remaining rows with `content` and no `blob_key`, then drop `content`; backfill `blob_refs` for transcript items and tool calls written after the first backfill and turn on the deletion of unreferenced transcript blobs (D6). Recorded as a follow-up in the Workflow section of `tasks.md`.

Snapshots follow the same steps if `task_session_states` exists by then, else that change creates the column as `blob_key` directly (task 9.1).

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
- [An export is cut short by a deletion] → Manifest read at admission, export reads ignore `deleted_at`, purge waits 15 minutes and skips tasks with an export lease, a missing piece aborts the archive visibly (D11).
- [Sensitive text in a title stays] → Board members rename the task before deleting it. Hard delete is rejected (D1).
- [Large purges load the database] → Batches of 1,000 rows, one task at a time, hourly. Space is reused by autovacuum, not returned to the OS (docs; `df.storage.table_size` shows it).
- [A blob is lost while another task stores or uses it] → `blob_refs` covers transcripts and tool results; `NO ACTION` foreign key and per-hash savepoints (D6); test with two concurrent transactions in both orders and a cross-task tool-result test.
- [A background job or a tool call writes content after the deletion] → One guard in the transcript item writer, checks in artifact, snapshot, usage, tool-call claim and result writes (D9), and the sweep of unreferenced stored content (D13).
- [An export leaks secrets] → Board members only, warning in the dialog, audit entry per export.
- [Exports load the database] → Paged reads, 2 concurrent exports per replica.
- [Moving artifact content into `stored_blobs` touches every artifact read path] → The seam is the point of the change; artifact tests run against the trait; one migration step with a row count check.
- [`read-only-workspace-emptydir` lands its table in parallel] → Task 9.1 names the hand-off; the coverage test of D2 fails if `task_session_states` is not purged.
- [Backfill of `blob_refs` on large instances is slow] → Pre-MVP, small databases; the migration runs once.

## Migration Plan

One forward migration: new columns, tables and trigger, backfill of `closed_at` and `blob_refs`, artifact content moved into `stored_blobs`. No data is deleted until an operator sets `taskRetention.deleteAfterDays` (and 7 days pass) or a board member deletes a task. There is no down migration; a rollback before any deletion means deploying the previous release against a database with extra columns, which it ignores. Artifact content keeps its `content` column until the contract release (D13), but rows written by the new release have only `blob_key`; rolling back after such writes needs a manual SQL copy back from `stored_blobs` (given in the upgrade notes). After the contract release, rollback to a release before this change is not supported. After a deletion the content is gone; an export is the only copy.
