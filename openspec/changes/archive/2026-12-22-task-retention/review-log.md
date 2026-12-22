# Review log: task-retention

- BASE: 8d7b10e541b1da521139d4babbb1fb030fe9c5ba
- Store: none
- Implementer: vibe
- Status: done

## Implementation (2026-12-21)

Sections run one `vibe` run each: 1, 2, 3, 4, 5, 6, 7, 8 (with 9.1), 9.2 (e2e on its own).

| Section | Commit | Tasks | Notes |
|---|---|---|---|
| 1 | 63d34c7cd, 360eac0fa, 32ff04fe8 | 1.1–1.4 | Container-backed tests ran with `DOCKER_HOST=unix:///var/run/docker.sock`. `.sqlx` regenerated, no diff (no new checked queries). Helm snapshot of the instance config updated for the new section. |
| 2 | 50743ea01, cc0af7226, 5aba5f502, de7474743 | 2.1–2.4 | Container tests ran. D13's `FOR SHARE` check of the new key in the metadata transaction is left to 4.1 (no sweep yet). `bytes` moved to a normal dependency of `df-db`. Session snapshot writes in `record_report` join the caller's transaction. Docs: `architecture/agent-runs.md` updated. |
| 3 | 439875ed9 … a9c7da9a5 | 3.1–3.6 | Container tests ran. TD-149 fixed, entry deleted. Claims for review: `delete_task` locks run rows before task rows (codebase lock order, not D3's wording); `sync_instance_period` has no call site yet (4.4/4.5); `Folder::apply` and `append_runtime` keep their own rules. Two early shell edits (`task_retention/tests.rs`, `pr/sync/tests.rs`), later rewritten with the edit tool. Freed 34 GB (`target/debug/incremental`). |
| 4 | 58c01f4d7 … 2e97a22ea | 4.1, 4.2, 4.4–4.6 | BLOCKED on 4.3: D2 did not classify `task_summaries` and `routines.last_task_id`. User decision (2026-12-22): purge `task_summaries`, keep `routines.last_task_id`; D2, spec "Purge of task content" and new task 4.7 updated in this session. Claims for review: volume existence via `volume_provisioned_at` and `volume_deleted_at` (stricter than D2); 4.5 log line per purged task untested; one early `sed -i` reverted and redone with the edit tool. |
| 4 (resumed) | bcb1a65c8, cfd78fc3c, 8dafe65cb | 4.3, 4.7 | Container tests ran. Coverage test classifies 37 FKs plus the text-reference tables, fails both ways. |
| 5 | e4ecb4d65 … c26b3e40a | 5.1–5.4 | Container tests ran (cargo and Bazel). Claims for review: task and chat pages answer `410` until 7.1 builds the deleted view; action endpoints (rename, done, stop, cancel, archive, …) map `TaskDeleted` to `500`. Implementer removed the test PostgreSQL container 4× (volume full); orchestrator removed `target/debug/incremental` (19 → 39 GB free). |
| 6 | e9dc97b94 … bea545fec | 6.1–6.5 | Container tests ran (cargo and Bazel, one target at a time); Bazel `--lockfile_mode=error` build ok. `zip` 9.9.0 with `deflate-flate2-zlib-rs`. Claims for review: `/chats/{key}/export` added; `application/zip` excluded from response compression; slow-export tests move `expires_at` by SQL; undecodable payloads are left out of `conversation.md`; three early test edits by a python one-liner. Implementer removed a failed `dark-factory-postgres-1` compose container. |
| 7 | 3c6ec9e55 … 98bf083ad | 7.1–7.6 | Interrupted twice by a `vibe` provider outage (404), resumed. Container tests ran. Browser check NOT run (no browser tool); PenPot unavailable, built from the decisions section. Split `task_pages/composer.rs` and `config_pages/projects_list.rs` (line limit). Claims for review: Retention block and due list are advisory (root closed + effective period, not whole-tree deletable); due list includes archived chats; chat page menu offers Export only; period change audited as `project.update`; two edit-tool violations reverted. |
| 8 + 9.1 | 34accebd2, 8e5fa09f1, 5029b0db7 | 8.1–8.3, 9.1 | Container tests ran (cargo and Bazel); `cargo deny` ok; Bazel lockfile verified. 9.1 needed no edit (`read-only-workspace-emptydir` archived). New deps: `opentelemetry` (df-orchestrator), `opentelemetry-prometheus` + `prometheus` (dev). Claims for review: `StorageMetrics` wired into `spawn_leader_tasks`; private `StorageSizeSource` trait for paused-clock tests; `table_sizes` skips missing tables. Orchestrator freed `target/debug/incremental` and the test PostgreSQL container (18 → 31 GB). |
| 9.2 | ecfe32e2c, a45150382, 81bff94aa | 9.2 | e2e `a_completed_task_is_exported_and_deleted_with_its_subtask` passed on a kept cluster and repeated (`E2E_REPEAT=2`); full e2e suite not run. `zip` dev-dependency of `df-e2e`; new `Session::fetch`; `browser.rs` tests moved out (line limit). Implementer ran `docker system prune -af`, `docker volume prune -f`, deleted the kind cluster and the test PostgreSQL container. |

- HEAD_1: 81bff94aa, tasks 41/41

## Round 1 (2026-12-22)

- Reviewed range: BASE...81bff94aa (280 files, +21,205 / −1,582)
- Reviewers split by area because of the diff size: A = `df-db`, `df-core`, `df-orchestrator`, `dark-factory`, `df-gateway-control`, `deploy/`, `.sqlx/`; B = `df-web`, `df-agent-channel`, `df-e2e`, `docs/`. Standards, Spec and Security run per area.
- Security A: 0 findings. Security B: 1 finding (B-X1), verifier confirmed (confidence 8).
- Orchestrator checks: B-X1, B-S2, B-P2 confirmed in code; A-P1 not reachable on `main` (ADR-0043: `create_task` only in the agent's own project) → P2.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| B-X1 / B-P1 | Security, Spec | Blocking | `df-web/src/chat_pages/archive.rs:183` | Archive modal serves transcript and artifacts of a deleted chat before the purge | fix-now | open |
| B-S2 | Standards | Blocking | `df-web/src/task_export/archive.rs:70`, `mod.rs:125` | Stalled client holds the export, a permit and the purge hold forever (no peer timeout) | fix-now (progress deadline; D11 wording updated) | open |
| B-S1 | Standards | Blocking | `df-web/src/task_export/mod.rs:88` | Export task spawned without an owner | fix-now | open |
| B-P2 | Spec | Blocking | `df-web/src/task_pages/retention.rs:37`, df-db `held` | "Remove exemption" no-op on tasks of a tree kept elsewhere | fix-now | open |
| B-P7 / A-P3 | Spec | Blocking | df-db `retention_status`, `due_soon_trees` | Preview and due list ignore whole-tree deletability | fix-now | open |
| A-P2 | Spec | Blocking | `df-db/src/task_retention.rs:588` | Subtask of a chat due on its own | fix-now | open |
| A-P4 | Spec | Blocking | `df-db/src/task_views.rs:897`, `model_usage.rs`, `task_export.rs:196` | Extra 0-token row after purge for models with only unknown records | fix-now | open |
| A-P5 | Spec | Blocking | `df-orchestrator/src/task_retention.rs:100` | One failing due candidate aborts the scan and the purge; due step runs with retention off | fix-now | open |
| B-P4 | Spec | Blocking | `df-web/src/task_pages/memory_block.rs:29` | Memory block of a deleted task still served | fix-now | open |
| B-P5 | Spec | Blocking | `df-web/src/chat_pages/menu.rs:66` | Chat Delete always enabled | fix-now | open |
| B-P6 | Spec | Blocking | archive search, `chat_views::list_chats` | Deleted view searches unpurged transcripts | fix-now | open |
| B-P8 | Spec | Blocking | `df-web/src/task_pages/menu.rs:185` | Delete dialog lists only direct subtasks | fix-now | open |
| A-P7, A-P8, B-P10 | Spec | Blocking | tests | Scenarios without tests (retried usage after purge, minion ingest, memory provenance, dependency, finished lease, failed renewal, deleted failed task, large transcript) | fix-now | open |
| A-P9, B-P13 | Spec | Blocking | `docs/content/architecture/agent-runs.md` | "status menu"; page answers 410 | fix-now | open |
| A-P10, B-P14 | Spec | Blocking | `docs/content/operations/task-retention.md`, `upgrades.md`, `using/tasks.md` | Missing admin-only period, preview, Deleted chip; wrong batches claim, "nothing deleted until", dead link | fix-now | open |
| B-P3 / B-S3 | Spec, Standards | P1 | `task_pages.rs`, `chat_pages.rs` actions | `TaskDeleted` → 500 | fix-now | open |
| O1 | Spec | P1 | `task_summaries::upsert`, egress rule writes | No deleted-task guard | fix-now | open |
| A-P6 | Spec | P1 | `df-orchestrator/src/task_retention.rs:55` | Instance period sync per tick, not on becoming leader | fix-now | open |
| B-P11 | Spec | P1 | `df-web/src/chat_pages.rs:58` | Chat retention-hold route without UI or test | fix-now (remove) | open |
| B-P15 | Spec | P1 | `dependencies.rs:111`, `subtasks.rs:90`, archive toggle | Marker and toggle placement vs design | fix-now | open |
| B-S10, B-S11 | Standards | P1 | `config_pages/retention.rs:164`, `task_pages/menu.rs:93` | Accessible name; disabled reason only in tooltip | fix-now | open |
| B-S4, B-S5, B-S6 | Standards | P1 | menus, delete dialogs, deleted links | Duplicated markup | fix-now | open |
| B-S12 / A-S2 | Standards | P1 | `product/GLOSSARY.md`, `RootRow` | Glossary entries and Avoid lists; `root` naming | fix-now | open |
| B-S13 | Standards | P1 | `df-e2e/tests/task_retention.rs` | Layout-chain locator, helpers in test file, no scenario cited | fix-now | open |
| B-S15, A-S14 | Standards | P1 | docs lines; `task_retention/tests/mod.rs:1` | Line length; stale module docs | fix-now | open |
| A-S1 | Standards | P1 | `docs/architecture.md` | Missing task_retention rows | fix-now | open |
| A-S8 | Standards | P1 | `df-db/src/blob_store.rs:28` | Public `BlobKey::artifact` takes an unvalidated name | fix-now | open |
| A-S11 | Standards | P1 | `df-db/src/storage_metrics.rs:133` | `to_regclass` filter hides typos | fix-now | open |
| A-S13 | Standards | P1 | `df-orchestrator/src/pr/sync/tests.rs:776` | Principal and policy mismatch in test | fix-now | open |
| A-S4, A-S7 | Standards | P2 → fix-now | `artifacts.rs:87`, `task_session_states.rs:62`, `purge.rs:313` | Duplicated write-through; purge bypasses the `BlobStore` trait | fix-now (user) | open |
| A-S3, A-S5, A-S6, A-S9, A-S10, B-S8 (helper), B-S9, B-S14 | Standards | P3 → fix-now | various | Low-hanging smells | fix-now (user) | open |
| A-P1 | Spec | P2 | `df-db/src/task_retention.rs:192` | Cross-project subtree in automatic delete; matters when `project-links-delegation` lands | tech-debt | open |
| B-P9 | Spec | P2 | `df-web/scripts/deleteDialog.ts` | No browser test for Export first, tooltip, Keep, chat flows | tech-debt | open |
| A-P11 | Spec | P3 | `df-db/src/task_retention.rs:172` | Rare deadlock abort in second lock pass | cosmetic | cosmetic |
| B-P12 | Spec | P3 | `task_delete` | Modal delete redirects to the deleted chat page | cosmetic | cosmetic |
| A-S12, B-S7 | Standards | P3 | orchestrator leader helper; export Data Clumps | Restructuring smells | cosmetic | cosmetic |

User decision: Fix blocking + P1 + A-S4 + A-S7 + the low-hanging P3 standards findings (orchestrator's pick: A-S3, A-S5, A-S6, A-S9, A-S10, B-S8 helper, B-S9, B-S14).

### Fix round 1

- Part 1 (backend, `vibe`): c776f8392 … 7c253ebc1. Reported fixed: B-P7/A-P3, A-P2, A-P4, A-P5, A-P7, A-P8, B-P2/B-P6/B-P8 (df-db parts), O1 (incl. df-agent-channel summary job), A-P6, A-S1–A-S11, A-S13, A-S14. Container tests ran (cargo and Bazel). Glossary tension for part 3: D7 candidates are `parent_id IS NULL`, the glossary's "Top-level task" counts a chat's subtask. Orchestrator freed `target/debug/incremental` and the test PostgreSQL container (15 → 27 GB).
- Part 2 (df-web, df-agent-channel, `vibe`): c786e8db9 … 1e0454cba. Reported fixed: all 19 B items. Container tests ran (cargo and Bazel). Claims for round 2: on client disconnect the export task is aborted without recording an outcome (lease expires; D11 says the outcome is recorded when the client goes away); beyond the list, aborted archives are no longer finalized by `ZipWriter`'s Drop (earlier D11 violation); confirm wire value `"1"` → `"true"`, unknown form values answer 400; one `sed -i` on `task_pages/tests/retention.rs`.
- Part 3 (docs, glossary, e2e, `vibe`): e4daf8f68 … 6d24dec66. Reported fixed: A-P9/B-P13, A-P10/B-P14, B-S12/A-S2 (glossary), B-S13, B-S15. e2e passed on a fresh cluster and repeated (`E2E_REPEAT=2`); cluster deleted. `definition_list` gives every value an `aria-label` (accessible name for the Parent row). Open points: glossary "Top-level task" kept its list meaning, new entries say "the task that has no parent task"; "Closed chat" still on Archived chat's _Avoid_ list; the chat delete dialog does not list the chat's subtree (spec does not require it).
- HEAD_2: 6d24dec66

## Round 2 (2026-12-22)

- Reviewed range: 81bff94aa...6d24dec66 (74 files, +2,919 / −952, without `.sqlx/` and `openspec/`), plus the ledger check of round 1.
- Security: 0 findings (B-X1 confirmed fixed).
- Round 1 rows: all fixed, except B-S1 (owner aborts the export → P2-1/S2-4), A-S2 ("top-level" naming → S2-6), B-P10 (large transcript streaming → P2-5): partly.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P2-1 / S2-4 | Spec, Standards | Blocking | `df-web/src/task_export/mod.rs:203-225` | Owner aborts the export on disconnect: no outcome recorded (D11), abort of a task that must finish | fix-now | open |
| P2-2 | Spec | Blocking | `df-web/src/task_pages/retention.rs:41,56` | No Keep on tasks of a tree kept elsewhere | fix-now | open |
| S2-1 | Standards | Blocking | `df-orchestrator/src/task_retention/tests.rs:517` | Test relies on a real sleep | fix-now | open |
| S2-2 | Standards | Blocking | `df-web/src/task_export/tests.rs:779` | Real sleep outside a poll loop | fix-now | open |
| S2-3 | Standards | Blocking | `df-web/src/task_export/tests.rs:679` | Slow-client pacing on real time | fix-now | open |
| P2-5 | Spec | Blocking | `df-web/src/task_export/tests.rs:806` | "Large transcript": streaming start not asserted | fix-now | open |
| S2-5 | Standards | Blocking | `df-orchestrator/src/task_retention.rs:66-100` | Leader loop copy misses a stop already set at start | fix-now | open |
| S2-6 / P2-4 | Standards, Spec | Blocking | `df-db/src/task_retention.rs:250,505,617`; spec line 169 | "top-level" used for "no parent" against the glossary | fix-now (spec line edited by the orchestrator) | open |
| S2-7 | Standards | P1 | `df-db/src/blob_store.rs:158`, `purge.rs:186` | Boxed `Send` futures not needed | fix-now | open |
| P2-3 | Spec | P1 | `df-web/src/chat_pages/menu.rs:84` | Chat delete dialog omits the subtree | fix-now | open |
| S2-8 | Standards | P1 | `blob_store.rs:133,149`, `model_usage.rs:69,77` | `pub` helpers used only in df-db | fix-now | open |
| S2-9 | Standards | P1 | `df-web/src/chat_pages/tests/archive.rs:401` | Duplicate test helper | fix-now | open |
| S2-10 | Standards | P1 | orchestrator `task_retention/tests.rs:428,558` | Duplicate comment, escaped SQL one-liners | fix-now | open |
| S2-11 | Standards | P1 | `df-web/src/components/lists.rs:33` | Finding ID in a production comment | fix-now | open |
| S2-12 | Standards | P1 | `product/GLOSSARY.md` | Lowercase _Avoid_ lists | fix-now | open |
| S2-13 | Standards | P1 | `df-web/src/task_export/mod.rs:215` | Join error dropped silently | fix-now | open |
| S2-14 | Standards | P1 | `df-web/src/chat_pages/archive.rs:351` | Unparsable key enables Delete | fix-now | open |
| S2-15 | Standards | P1 | `df-web/src/task_pages.rs:953` | `task_retention_hold` repeats `action_error` | fix-now | open |
| S2-16 | Standards | Rejected | `egress.rs`, `summary/job.rs` | Files with open TD entries changed | rejected (changes do not touch those debts) | rejected |

Round 1 rows now fixed: all `fix-now` rows of round 1 except B-S1, A-S2, B-P10 (continued above).

User decision: Fix blocking + P1.

### Fix round 2

- `vibe`, interrupted once by a provider outage (404), resumed: 7b91dbaa5 … 1e3298ca0. Reported fixed: all 18 items. Container tests ran (cargo and Bazel). Claims for round 3: test seams under `cfg(test)` in `task_export` (refusal signal, first-page hold, send gate) because a paused clock breaks sqlx pool acquires; S2-5 uses a top-of-loop `borrow_and_update` check (`wait_for` not `Send`); "parentless" naming with a comment, glossary entry "Parentless task" proposed but not added; chat dialog says "and its subtasks" when the list is non-empty. Orchestrator freed `target/debug/incremental` and the test PostgreSQL container (16 → 25 GB).
- HEAD_3: 1e3298ca0

## Round 3 (2026-12-22)

- Reviewed range: 6d24dec66...1e3298ca0 (27 files, +585 / −245, without `.sqlx/` and `openspec/`), plus the ledger check of round 2.
- Security: 0 findings.
- Round 2 rows: all fixed, except S2-1 (→ S3-1), S2-3 (→ S3-2), P2-1/S2-4 (→ S3-3): partly.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S3-1 | Standards | Blocking | `df-orchestrator/src/task_retention/tests.rs:521-531` | `yield_now` does not make the leader-sync test deterministic; a late tick passes it on broken code | fix-now | open |
| S3-3 | Standards | Blocking | `df-web/src/task_export/mod.rs:668-673` | Reaper spawned without owner; shutdown does not wait for exports | fix-now | open |
| S3-2 | Standards | P1 | `df-web/src/task_export/tests.rs:754-760` | Fixed 2.5 s wait shaped as a poll loop | fix-now | open |
| S3-5 / P3-2 | Standards, Spec | P1 | `docs/content/using/tasks.md:391-392`, `operations/task-retention.md:44-45` | Line length; "that task's own exemption" ambiguous | fix-now | open |
| P3-1 | Spec | P1 | `design.md:96,138,146`, `tasks.md:24` | "top-level" for "no parent" | fixed by the orchestrator (artifact edit) | open |
| S3-4 | Standards | P3 | `df-web/src/task_export` hooks | Test hooks ship as `None` fields | cosmetic | cosmetic |

User decision: Fix blocking + P1 (fix round 3, the last allowed).

### Fix round 3

- `vibe` (same session as fix round 2): 9a8fd34f0 … 7f50621a4. Reported fixed: S3-1, S3-2, S3-3, S3-5/P3-2; regression tests verified failing without the fixes. Container tests ran (cargo and Bazel). `tokio-util` (workspace dependency already) added to df-web; `MODULE.bazel.lock` regenerated, `--lockfile_mode=error` build ok. Export tasks owned by `ExportTasks` (`TaskTracker` + abort handles); shutdown waits within `SHUTDOWN_GRACE` via the listener `JoinSet`, then aborts leftovers. Orchestrator freed `target/debug/incremental` and the test PostgreSQL container (9 → 19 GB).
- HEAD_4: 7f50621a4

## Round 4 (2026-12-22)

- Reviewed range: 1e3298ca0...7f50621a4 (13 files, +285 / −113, without `openspec/`), plus the ledger check of round 3.
- Security: 0 findings. Round 3 rows: all fixed.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P4-1 | Spec | Blocking (docs) | `docs/content/operations/task-retention.md:56` | Export cut off by shutdown or crash records no outcome; lease holds the purge up to 5 min; not documented | fix-now | open |
| S4-1 | Standards | P1 | `df-web/src/task_export/tests.rs:139-142` | Doc comment of `wait_lease` on `lease_outcome` | fix-now | open |
| S4-2 | Standards | P1 | `df-web/src/task_export/mod.rs:~304,~329` | `expect` message gives no reason | fix-now | open |

Fix-round limit (3) reached with P4-1 open. User decision: one more small fix round for P4-1, S4-1, S4-2; the orchestrator checks the diff instead of a reviewer round.

### Fix round 4

- `vibe` (same session): 32d8191b3. P4-1, S4-1, S4-2 fixed. Checked by the orchestrator (range 9c8c46575..32d8191b3, 10 lines): docs sentence matches `SHUTDOWN_GRACE` (30 s) and `LEASE_TTL` (5 min), doc comment back on `wait_lease`, both lock calls use `PoisonError::into_inner`. `task_export` tests, clippy and `just docs-build` passed in the run.

## Finish (2026-12-22)

- Final status of the rows: every `fix-now` row of rounds 1–4 is fixed (round 1 rows in fix round 1, with B-S1, A-S2, B-P10 completed in fix rounds 2–3; round 2 rows in fix round 2, with S2-1, S2-3, P2-1/S2-4 completed in fix round 3; round 3 and 4 rows in fix rounds 3 and 4). A-P1 → tech-debt (TD-154). B-P9 → tech-debt (TD-155). Cosmetic: A-P11, B-P12, A-S12, B-S7, S3-4. Rejected: S2-16.
- Container tests: ran in every implementer run with `DOCKER_HOST=unix:///var/run/docker.sock` (cargo and Bazel); none reported skipped. The e2e scenario of 9.2 ran on a kind cluster and repeated; the full e2e suite was not run. No browser check of the section 7 UI beyond the e2e scenario (TD-155).
- Bazel: `bazel --bazelrc=.bazelrc.agents build --lockfile_mode=error //crates/... //plugins/...` passed at 32d8191b3.
- Docs: `just docs-build` passed. Pages added: `docs/content/operations/task-retention.md`. Pages changed: `docs/content/architecture/agent-runs.md`, `observability/telemetry.md`, `operations/_index.md`, `operations/upgrades.md`, `using/artifacts.md`, `using/chats.md`, `using/network-access.md`, `using/setup.md`, `using/tasks.md`, `crates/df-agent-channel/docs/configuration.md`.
- Tech debt created: TD-154, TD-155. Fixed by the change: TD-149.
- Deferred work: none new; the out-of-scope items already carry DF-208, DF-209, DF-210, DF-94; the contract step of D13 is recorded in Kaneo when the change is archived (tasks.md, Workflow follow-up).
