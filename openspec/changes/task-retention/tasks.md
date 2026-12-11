# Tasks

Product decisions are listed in design.md "Open Questions". The tasks follow the recommendations; a different decision changes the named tasks only.

## 1. Schema and configuration

- [ ] 1.1 Migration: `tasks.deleted_at`, `deleted_by`, `purged_at`, `closed_at`, `retention_hold` with checks (D1, D3, D8); `BEFORE UPDATE` trigger maintaining `closed_at` (D3); `projects.task_retention_days` (`NULL`, `0` or `> 0`) and `task_retention_changed_at`; one-row table `instance_retention` (D3); `model_usage_totals` (D4); `blob_refs` with FKs to `tasks` and to `blobs` `ON DELETE NO ACTION` (D6); partial index on `tasks (closed_at) WHERE deleted_at IS NULL`. Backfill `closed_at` and `blob_refs` (transcript events and tool results, joined to existing blobs, D6). Verify with a `df-db` migration test on a seeded database (backfilled rows match, a payload hash without a blob row does not fail the migration), and regenerate `.sqlx/`.
- [ ] 1.2 Trigger tests: `closed_at` is set and cleared on complete, cancel, fail, reopen, archive and unarchive, whichever `df-db` module writes the status.
- [ ] 1.3 `df-core` config: `task_retention.delete_after_days` (`u32`, default `0` = off) and the effective-period and due-date rule including the 7-day grace after turning on or shortening (D3). Unit tests: instance period, project override, project never, period turned on, period shortened, period made longer.
- [ ] 1.4 Helm: `taskRetention.deleteAfterDays` (default `0`) in `values.yaml`, the config map and `README.md`; helm unit test in `tests/instance_config_test.yaml`.

## 2. `BlobStore` seam (D13)

- [ ] 2.1 `df-db` module `blob_store`: trait `BlobStore` (`put`, `get`, `delete`), `BlobKey` (validated, unique per write, built only by `df-db`), `PgBlobStore` on a new table `stored_blobs`; rename the content-addressed store to `TranscriptBlobs`. Tests: put/get/delete round trip, delete of a missing key is `Ok`, invalid keys are rejected, two keys for the same name and content differ.
- [ ] 2.2 Artifacts on the seam: migration moves `task_artifacts.content` into `stored_blobs` and adds `blob_key`; write order put → metadata transaction reading the old key `FOR UPDATE` → delete the old key if different. Existing artifact tests pass unchanged. New tests: writing identical content again keeps the artifact readable; a failure after `put` leaves no artifact row without content; two concurrent writers of one name leave one readable artifact and no orphan after the sweep.
- [ ] 2.3 Session snapshots on the seam: if `task_session_states` exists on `main`, move `data` into `stored_blobs` (`blob_key`) with the same write order and tests, including a resent `RunReport` of the same run that keeps the snapshot readable; otherwise hand the step to `read-only-workspace-emptydir` (9.1).
- [ ] 2.4 Contributor docs: `docs/architecture.md` (the seam, the S3 rules of D13). No published docs change (no user-visible effect).

## 3. Tombstone and guards (`df-db`)

- [ ] 3.1 `task_retention::delete_task(tx, key, principal, policy)`: lock the task row, then its subtask rows in id order; check the preconditions of spec "Deletable tasks" (typed error naming the blocking run or subtask); write the tombstone (clear the fields of D1 on the task and its runs); audit `task.delete` (D10); publish the change notification. Tests for each precondition, the cleared and kept fields, the audit details, and a concurrent subtask reopen in both commit orders.
- [ ] 3.2 Writer guard: `TranscriptWriter` checks `deleted_at` where it takes its lock and returns `DbError::TaskDeleted`; artifact writes, session snapshot writes and usage ingest check it in their own transaction (usage: ignore and log). Outbox handlers treat `TaskDeleted` as done. Tests: PR sync job of a deleted task stores nothing and finishes; Git push record, webhook event and artifact write on a deleted task are refused; a retried usage batch after deletion changes nothing.
- [ ] 3.3 Reject on deleted tasks under the row lock: message queueing by a board member or an agent, reopen, unarchive, rename, mark done, cancel, scheduler pick. Child-ended messages to a deleted parent are dropped with a log line; questions addressed to a deleted parent go to the board inbox. One test per path that fails without the check.
- [ ] 3.4 `due_tasks(now)` query (effective period, grace after a change, `retention_hold`, deletable) and `set_retention_hold`, audited `task.retention_hold`. Tests: the cases of 1.3 against the database, hold, open subtask, reopened task.
- [ ] 3.5 Instance period at leader start: compare `taskRetention.deleteAfterDays` with `instance_retention`, store it, set `changed_at` only when turned on or shortened, audit `instance.task_retention`. Tests for on, shorter, longer, off.

## 4. Purge (`df-db`, `df-orchestrator`)

- [ ] 4.1 `df-db` purge steps, each idempotent: transcript events in batches of 1,000; `transcript_messages`, messages, artifacts and their stored content, session snapshot, tool calls, MCP calls, agent requests, Git pushes, `run_skills`, `run_memory_context`, task-scoped egress rules; `model_usage` (run and minion rows) into `model_usage_totals` and delete (D4); blob references and unreferenced blobs per hash with savepoint (D6); sweep of unreferenced `stored_blobs` keys under the task prefix; `purged_at`. Tests per step, including a second run that changes nothing.
- [ ] 4.2 `externalize_block` takes the task id and writes `blob_refs` in the same transaction as the blob, for transcript events and tool results; retry the put once on an FK violation. Tests: two concurrent transactions (purge and writer of the same hash) in both commit orders leave no reference to a missing blob; purging task A keeps a blob that running task B's stored tool result uses, and B's retried call still rehydrates it.
- [ ] 4.3 Coverage test: list every foreign key to `tasks`, `runs` and `blobs` from `pg_constraint`, plus the text-reference tables, and fail for a table not classified in design D2.
- [ ] 4.4 `df_orchestrator::TaskRetention`: hourly leader loop with `every_period_while_leader`; tombstones due tasks (system principal, reason `retention`); purges tasks deleted at least 15 minutes ago, oldest first; volume through the existing provider (`volume.destroyed`, reason `retention`); stop checked between batches; an error on one task is logged and the next task is purged. Tests with `testing::Env`: due task deleted and purged; task deleted 5 minutes ago not purged yet; stop in the middle resumes; task with a running subtask skipped; failing volume deletion does not block the next task.
- [ ] 4.5 Wire `TaskRetention` into the control plane next to `Retention` (`crates/dark-factory`), with shutdown handling. Verify the existing startup test passes and one log line per purged task with counts.
- [ ] 4.6 Docs: new page `docs/content/operations/task-retention.md` (manual delete works without retention; enabling retention, the 7-day grace and preview, Keep, admin-only project period, what stays and what is removed, purge delay, space reuse by autovacuum, no undo, the manual SQL for a rollback after the artifact move), Helm values reference, retention section of `docs/content/architecture/agent-runs.md`, upgrade notes. Verify with `just docs-build`.

## 5. Usage, search and agent reads

- [ ] 5.1 Usage queries that exist (per run in `task_views`, minion per task in `model_usage`) read `model_usage` and `model_usage_totals`. Test: values before and after a purge are equal.
- [ ] 5.2 History search excludes deleted tasks and chats (also before the purge). Test in `df-db` `history_search`.
- [ ] 5.3 Content endpoints of a deleted task answer `410 Gone` (transcript, live stream, messages, artifacts, artifact images, new exports). `df-web` tests per endpoint.
- [ ] 5.4 Factory tools: `read_artifact` and `list_artifacts` on a deleted task return "task <key> was deleted". `df-agent-channel` tests. Docs: the factory tools reference (the page that lists `read_artifact`). Verify with `just docs-build`.

## 6. Export (D11)

- [ ] 6.1 Add `zip` to `[workspace.dependencies]` (deflate only) and to `df-web`; confirm the streaming writer API (`ZipWriter::new_stream` or its current name) with a small test that writes to a non-seekable writer; update `docs/architecture.md`; `cargo deny check` and `cargo machete` pass.
- [ ] 6.2 `df-db` export reads (by task id, not filtering `deleted_at`): manifest data (task, runs, usage per model), events by `id` in pages up to a bound, `transcript_messages` by run, artifact keys, blob hashes from `blob_refs`. Tests per query.
- [ ] 6.3 `df-web` `GET /tasks/{key}/export` (board members): refuse a deleted task; audit `task.export` before the first byte; `spawn_blocking` zip writer over a bounded channel; `Content-Disposition: attachment; filename="<KEY>.zip"`; 2 exports per replica (`429` beyond); a missing artifact, blob or page aborts without the central directory. Tests: archive entries and manifest of a seeded task; JSONL lines equal the stored payloads; no event above the bound; deletion during the export still gives a complete archive; a content row removed during the export gives an archive that does not open; deleted task `410`; audit entry; concurrency limit.
- [ ] 6.4 `conversation.md` rendering (runs, authors, times, message text) with a unit test on a fixed transcript.
- [ ] 6.5 Docs: `docs/content/using/tasks.md` and `docs/content/using/chats.md` section "Export" (layout, format version, secrets warning, no import). Verify with `just docs-build`.

## 7. UI

- [ ] 7.1 Task page: Delete (shown on every instance, disabled with the reason when not deletable) with confirmation and "Export first"; Export with the warning dialog; deleted task view with banner, runs and usage. Tests in `df-web` (`task_pages/tests`), including Delete without a retention period and "Export first" keeping the dialog open.
- [ ] 7.2 Task list: chips Active, Done, All, Deleted; deleted tasks only under Deleted; project counters exclude deleted tasks. Tests for each filter, the counters and the live update on delete.
- [ ] 7.3 "deleted" marker on links to deleted tasks: parent, subtasks, dependencies, related tasks, memory provenance. Memory section of a deleted task's run without counts and "Show block". Tests per place.
- [ ] 7.4 Preview and Keep: due date on the task page within 7 days (including the grace after a change), Keep / remove exemption; project settings (General tab): retention period field editable by admins only (`403` for others), the save confirmation with the number of tasks that become due, the list of tasks due in the next 7 days. Tests for the due date, the role check and the form.
- [ ] 7.5 Chats: Export on the chat page and in the archive modal; Delete with "Export first" in the archive modal; "Deleted" toggle in the archive modal; deleted chat page; deleted chats left out of the chat list and archive list. Remove the "no delete action" test of `chats`. Tests in `df-web`.
- [ ] 7.6 Docs: `docs/content/using/tasks.md` section "Delete a task" (manual delete on its own, independent of retention; what stays; deleted tasks in lists), `docs/content/using/chats.md` (delete an archived chat; the Deleted toggle; remove "never deleted"), `docs/content/using/setup.md` (project retention setting, admin only). Verify with `just docs-build`.

## 8. Storage metrics (D12)

- [ ] 8.1 `df-db` storage size queries (sums per kind and project, `pg_total_relation_size` per table). Tests on a seeded database: sums equal the inserted sizes.
- [ ] 8.2 `df_orchestrator::StorageMetrics`: refresh every 15 minutes and on leader start, cache cleared on leadership loss; observable gauges `df.storage.size` and `df.storage.table_size` read the cache. Tests with the `df-telemetry` `test-util` metric probe: values after a refresh, nothing on a non-leader, no query on collect, Prometheus names `df_storage_size_bytes` and `df_storage_table_size_bytes` (unit suffix once).
- [ ] 8.3 Docs: `docs/content/observability/telemetry.md` (both instruments, attributes, refresh interval, leader only). Verify with `just docs-build`.

## 9. Related changes and integration

- [ ] 9.1 `read-only-workspace-emptydir`: if its `task_session_states` is not on `main` when this change starts, add to that change's tasks: column `blob_key` through `BlobStore` with unique keys per write, writer guard, purge step, metric sum. The coverage test (4.3) guards it.
- [ ] 9.2 Integration check: an e2e scenario (`crates/df-e2e`) that exports a seeded completed task (archive has manifest, transcript and artifacts), deletes it, and checks the deleted page, the hidden list entry and the parent link marker of its subtask.

## Workflow follow-up

- Follow-ups are in Kaneo: DF-208 (S3 `BlobStore`), DF-209 (audit log retention), DF-210 (`task.deleted` event).
