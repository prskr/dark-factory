# Tasks

Product decisions are listed in design.md "Open Questions". The tasks follow the recommendations; a different decision changes the named tasks only.

## 1. Schema and configuration

- [ ] 1.1 Migration: `tasks.deleted_at`, `deleted_by`, `purged_at`, `closed_at`, `retention_hold` with checks (D1, D3, D8); `projects.task_retention_days` (`NULL`, `0` or `> 0`); `model_usage_totals` (D4); `transcript_blobs` with FKs to `tasks` and `blobs` (D6); partial index on `tasks (closed_at) WHERE deleted_at IS NULL`. Backfill `closed_at` and `transcript_blobs`. Verify with a `df-db` migration test on a database seeded with closed tasks and image events (backfilled rows match), and regenerate `.sqlx/`.
- [ ] 1.2 `df-core` config: `task_retention.delete_after_days` (`u32`, default `0` = off) and the effective-period rule (project override `NULL` / `0` / days). Unit tests for the rule; config parse test with and without the key.
- [ ] 1.3 Helm: `taskRetention.deleteAfterDays` (default `0`) in `values.yaml`, the config map and `README.md`; helm unit test in `tests/instance_config_test.yaml`.

## 2. `BlobStore` seam (D13)

- [ ] 2.1 `df-db` module `blob_store`: trait `BlobStore` (`put`, `get`, `delete`), `BlobKey` (validated, built only by `df-db`), `PgBlobStore` on a new table `stored_blobs`; rename the content-addressed store to `TranscriptBlobs`. Tests: put/get/delete round trip, delete of a missing key is `Ok`, invalid keys are rejected.
- [ ] 2.2 Artifacts on the seam: migration moves `task_artifacts.content` into `stored_blobs` and adds `blob_key`; write order put → commit metadata → delete replaced key. Existing artifact tests pass unchanged; new test: a failure after `put` leaves no artifact row without content.
- [ ] 2.3 Session snapshots on the seam: if `task_session_states` exists on `main`, move `data` into `stored_blobs` (`blob_key`) with the same write order and a test; otherwise hand the step to `read-only-workspace-emptydir` (6.1).
- [ ] 2.4 Contributor docs: `docs/architecture.md` (the seam and the S3 rules of D13). No published docs change (no user-visible effect).

## 3. Closed time and tombstone (`df-db`)

- [ ] 3.1 Set and clear `closed_at` in every status update that enters or leaves `completed`, `cancelled`, `failed`, and in archive/unarchive. Tests: complete, cancel, fail, reopen, archive, unarchive.
- [ ] 3.2 `task_retention::delete_task(tx, key, principal, policy)`: lock the task row, check the preconditions of spec "Deletable tasks" (typed error naming the blocking run or subtask), write the tombstone (clear the fields of D1 on the task and its runs), audit `task.delete` (D10), publish the change notification. Tests for each precondition, the cleared and kept fields, and the audit details.
- [ ] 3.3 Reject on deleted tasks under the row lock: message queueing (board member, agent, child-ended — dropped with a log line), reopen, unarchive, rename, mark done, cancel, scheduler pick. One test per path that fails without the check.
- [ ] 3.4 `due_tasks(now)` query (effective period, `retention_hold`, deletable) and `set_retention_hold`, audited `task.retention_hold`. Tests: instance period, project override, project never, hold, open subtask, reopened task.

## 4. Purge (`df-db`, `df-orchestrator`)

- [ ] 4.1 `df-db` purge steps, each idempotent: transcript events in batches of 1,000; `transcript_messages`, messages, artifacts and their stored content, session snapshot, tool calls, MCP calls, agent requests, Git pushes, `run_skills`, `run_memory_context`, task-scoped egress rules; `model_usage` (run and minion rows) into `model_usage_totals` and delete (D4); transcript blob references and unreferenced blobs (D6); `purged_at`. Tests per step, including a second run that changes nothing.
- [ ] 4.2 Write `transcript_blobs` in the same transaction as the blob put in `externalize_blob`, retry the put once on an FK violation. Test with two concurrent transactions (purge and writer of the same hash) in both commit orders: no event refers to a missing blob.
- [ ] 4.3 Coverage test: list every table with a `task_id` or `run_id` column from `information_schema` and fail for a table not classified in design D2.
- [ ] 4.4 `df_orchestrator::TaskRetention`: hourly leader loop with `every_period_while_leader`, tombstones due tasks (system principal, reason `retention`), then purges deleted tasks oldest first, volume through the existing provider (`volume.destroyed`, reason `retention`), stop checked between batches. Tests with `testing::Env`: due task deleted and purged, stop in the middle resumes, task with a running subtask skipped, late usage record of a purged task summed in the next scan.
- [ ] 4.5 Wire `TaskRetention` into the control plane next to `Retention` (`crates/dark-factory`), with shutdown handling. Verify the existing startup test passes and one log line per purged task with counts.
- [ ] 4.6 Docs: new page `docs/content/operations/task-retention.md` (enable retention, preview and Keep, what stays and what is removed, space reuse by autovacuum, no undo; manual delete works without it), Helm values reference, retention section of `docs/content/architecture/agent-runs.md`. Verify with `just docs-build`.

## 5. Usage and agent reads

- [ ] 5.1 Usage queries per run, task, persona, project and minion read `model_usage` and `model_usage_totals`. Test: values before and after a purge are equal.
- [ ] 5.2 Content endpoints of a deleted task answer `410 Gone` (transcript, live stream, messages, artifacts, artifact images, export). `df-web` tests per endpoint.
- [ ] 5.3 Factory tools: `read_artifact` and `list_artifacts` on a deleted task return "task <key> was deleted"; `search_history` filters deleted tasks; agent task listings carry a `deleted` flag. `df-agent-channel` tests. Docs: the factory tools reference (the page that lists `read_artifact`). Verify with `just docs-build`.

## 6. Export (D11)

- [ ] 6.1 Add `zip` to `[workspace.dependencies]` (deflate only) and to `df-web`; `cargo deny check` and `cargo machete` pass; `docs/architecture.md` updated if it lists dependencies.
- [ ] 6.2 `df-db` export reads: manifest data (task, runs, usage per model), events by `id` in pages up to a bound, `transcript_messages` by run, artifact keys, transcript blob hashes. Tests per query.
- [ ] 6.3 `df-web` `GET /tasks/{key}/export` (board members): audit `task.export` before the first byte, `spawn_blocking` zip writer over a bounded channel, `Content-Disposition: attachment; filename="<KEY>.zip"`, 2 exports per replica (`429` beyond). Tests: archive entries and manifest of a seeded task, JSONL lines equal the stored payloads, events stored after the start are absent, deleted task `410`, audit entry, concurrency limit.
- [ ] 6.4 `conversation.md` rendering (runs, authors, times, message text) with a unit test on a fixed transcript.
- [ ] 6.5 Docs: `docs/content/using/tasks.md` and `docs/content/using/chats.md` section "Export" (layout, format version, secrets warning, no import). Verify with `just docs-build`.

## 7. UI

- [ ] 7.1 Task page: Delete (shown on every instance, disabled with the reason when not deletable) with confirmation and "Export first"; Export with the warning dialog; deleted task view with banner, runs and usage. Tests in `df-web` (`task_pages/tests`), including Delete without a retention period.
- [ ] 7.2 Task list: deleted tasks hidden from every filter, `?status=deleted` chip "Deleted" with deletion date. Tests for the default list, the filter and the live update on delete.
- [ ] 7.3 "deleted" marker on links to deleted tasks: parent, subtasks, dependencies, related tasks, memory provenance. Tests per place.
- [ ] 7.4 Preview and Keep: due date on the task page within 7 days, Keep / remove exemption; project settings (General tab): retention period field (instance default / days / never) and the list of tasks due in the next 7 days. Tests for the due date computation and the form.
- [ ] 7.5 Chats: Export on the chat page and in the archive modal; Delete with "Export first" in the archive modal; deleted chat page; deleted chats left out of the chat list and archive. Remove the "no delete action" test of `chats`. Tests in `df-web`.
- [ ] 7.6 Docs: `docs/content/using/tasks.md` section "Delete a task" (manual delete on its own, independent of retention; what stays; deleted tasks in lists), `docs/content/using/chats.md` (delete an archived chat; remove "never deleted"), `docs/content/using/setup.md` (project retention setting). Verify with `just docs-build`.

## 8. Storage metrics (D12)

- [ ] 8.1 `df-db` storage size queries (sums per kind and project, `pg_total_relation_size` per table). Tests on a seeded database: sums equal the inserted sizes.
- [ ] 8.2 `df_orchestrator::StorageMetrics`: refresh every 15 minutes and on leader start, cache cleared on leadership loss; observable gauges `df.storage.bytes` and `df.storage.table_bytes` read the cache. Tests with `df-telemetry` `test-util` metric probe: values after a refresh, nothing on a non-leader, no query on collect.
- [ ] 8.3 Docs: `docs/content/observability/telemetry.md` (both instruments, attributes, refresh interval, leader only). Verify with `just docs-build`.

## 9. Related changes and integration

- [ ] 9.1 `read-only-workspace-emptydir`: if its `task_session_states` is not on `main` when this change starts, add to that change's tasks: column `blob_key` through `BlobStore`, purge step, metric sum. The coverage test (4.3) guards it.
- [ ] 9.2 Integration check: an e2e scenario (`crates/df-e2e`) that exports a seeded completed task (archive has manifest, transcript and artifacts), deletes it, and checks the deleted page, the hidden list entry and the parent link marker of its subtask.

## Workflow follow-up

- Follow-ups are in Kaneo: DF-208 (S3 `BlobStore`), DF-209 (audit log retention), DF-210 (`task.deleted` event).
