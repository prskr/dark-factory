# Review log: transcript-items

- BASE: 77dea113
- Store: none
- Status: done

## Round 1 (2026-12-17)

- Implementer iteration 1: 1fb83547, out of budget. Partial: no tasks ticked; build/clippy broken, `.sqlx/` stale, df-web tests failing, 4.4/4.5 tests, 4.6, docs missing.
- Implementer iteration 2 (fresh agent): 4e3a76d4 = HEAD_1, tasks 26/28 (open: 4.6 e2e written not run, 5.4 at archive). Checks: fmt, clippy -D warnings (offline, re-verified by orchestrator for df-db/df-web), machete, Bazel build lockfile_mode=error, `just docs-build` ok; 3594 cargo tests passed. Container tests: ran (docker.sock); skipped: all df-e2e cluster tests.
- Reviewed range: 77dea113...4e3a76d4. Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| SP1 | Spec | Blocking | `df-agent-channel/src/session/drafts.rs:105` | `written()` drops pending, unpublished delta text; viewers miss it and get whole-item re-sends (D6). Verified. | fix-now | fixed |
| SP6 | Spec | Blocking | `df-agent-channel/src/session.rs:864-872, 785-787` | Chunks dropped at outside run end neither acked nor persisted; metric counts 1 per drop, not per chunk; frozen batch path doesn't count. Verified. | fix-now | fixed |
| SP2 | Spec | Blocking | `session.rs:276-327` | Draft timer in serve loop untested ("Agent pauses mid-message", "Draft visible on another replica"). | fix-now | fixed |
| SP8+S9 | Spec+Standards | Blocking | `session/draft_tests.rs:132,202,311,387-411` | "Tool call request after chunks", "Replica fails mid-message", "Other agent message after an outside run end", "Fast stream" not tested as specified; delta test wall-clock-based. | fix-now | fixed |
| SP7 | Spec | Blocking | `df-db/src/chat_views/tests.rs` | No tests for chat-ui "Reply still streaming", "Long reply moves the last activity", "Thought not shown as last message". | fix-now | fixed |
| SP9 | Spec | Blocking | `df-db/src/artifacts/tests.rs` | "NUL in a control-plane item" has no item-level test. | fix-now | fixed |
| SP3 | Spec | Blocking | `migrations/20261217000001_transcript_items.sql:147,209` | Migration leaves items open at cancelled/error `TurnEnded` complete/streaming; builder makes them interrupted; fixture lacks a cancelled turn. | fix-now | fixed |
| SP4 | Spec | Blocking | same migration | Migrated text > 1 MiB not cut; spec requires cap. | fix-now | fixed |
| SP10 | Spec | Blocking | `df-web/src/sse/tests.rs:295`, task 4.6 | e2e never run; two-replica fallback not justified (pod port-forward possible). | fix-now | fixed |
| SP11 | Spec | Blocking | migration:22-24, `contract/README.md:57`, `docs/architecture.md` | `created_revision` not in D1; contract README describes old stripping; architecture row misses `transcript::testing`. | fix-now | fixed |
| SP5 | Spec | P1 | `df-web/src/transcript/mod.rs:268` | Shown text wins even when state leaves `streaming`. | fix-now | fixed |
| SP12 | Spec | P1 | `df-web/src/transcript/tests/interrupted.rs` | Marker position and stop icon not asserted. | fix-now | fixed |
| S1 | Standards | P1 | `df-web/src/sse.rs:256`, `task_pages.rs:308` | Two-phase item read duplicated. | fix-now | fixed |
| S2 | Standards | P1 | `session.rs:838-872, 600-620` | Fence/terminal check and dropped-event handling duplicated. | fix-now | fixed |
| S4 | Standards | P1 | `transcript.rs:143`, `df-web/transcript/mod.rs:387`, `writer.rs:366` | `"run.ended"` / kind literals instead of constants. | fix-now | fixed |
| S5 | Standards | P1 | `transcript.rs:214`, `summary.rs:103` | Item state as `String`. | fix-now | fixed |
| S6 | Standards | P1 | `transcript/mod.rs:351`, `writer.rs:34`, `transcript.rs:211-217` | Dead `contains`, `StoredItem::revision`, unused `ContinuationRow` fields. | fix-now | fixed |
| S7 | Standards | P1 | `session.rs:877,981` et al. | Magic schema version `1`. | fix-now | fixed |
| S8 | Standards | P1 | `writer.rs:407` | Invalid seq silently 0. | fix-now | fixed |
| S10 | Standards | P1 | `.agents/skills/rust/SKILL.md:127` | Names `TranscriptWriter`. | fix-now | fixed |
| S11 | Standards | P1 | `product/GLOSSARY.md:206` | Notice definition misses control-plane notices. | fix-now | fixed |
| S12 | Standards | P1 | `docs/content/architecture/agent-runs.md:258` | Line > 100 chars. | fix-now | fixed |
| S14 | Standards | P1 | proposal / TD-68 | TD-68 files changed, entry not mentioned. | fix-now | fixed |
| S15 | Standards | P1 | `docs/tech-debt/TD-92.md` | Entry text names events. | fix-now | fixed |
| S3 | Standards | P2 | `df-db/src/transcript/testing.rs:16-75` | Test helper re-implements session chunk logic. Matters when the chunk rules change. | tech-debt | tech-debt (TD-149) |
| S13 | Standards | P3 | `df-e2e/src/seed/demo/write.rs:769` | `write_draft` used for complete items in the demo seed. | | cosmetic |

User decision (2026-12-18): Fix blocking + P1. S3 → tech debt at finish, S13 cosmetic. SP3: fix the migration SQL; SP4, SP11: amend design D1/D11/D12 and the spec in this round.

## Round 2 (2026-12-18)

- Implementer fix round 1: f467f7de, 78bb1217. All items except SP10 "Viewer on another replica" fixed (per-item tests named in report). e2e "Streaming answer" and "Late viewer" ran on kind and passed (full e2e suite not run). 3606 cargo tests passed; container tests ran.
- SP10 BLOCKED: e2e cannot pin a page to a replica. User decision: router test with two df-web apps on one DB, live text via the real df-db NOTIFY publish path; tick 4.6 with the reason. Pending.
- SP10 follow-up: 69568a84 = HEAD_2, test `a_viewer_on_another_replica_sees_the_live_text_grow` (could not be red). Tasks 27/28 (5.4 at archive).
- Reviewed range: 4e3a76d4...69568a84. Security: 0 findings. Standards and Spec: all round-1 fix-now rows confirmed fixed (S1, S2, S4–S12, S14, S15, SP1–SP12).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| SP13 | Spec | Blocking | `docs/content/operations/upgrades.md:63` | Upgrade note doesn't mention items cut by an interrupted or failed turn, which the SP3 fix now migrates as `interrupted` (stale docs). | fix-now | fixed |
| SP14 | Spec | P1 | `df-agent-channel/src/session/drafts.rs:128-134` | `held_chunks` counts a `SignRequest` between held chunks as a dropped chunk; comment claims otherwise. | fix-now | fixed |
| SP15 | Spec | P1 | `session/draft_tests.rs` (~395) | "Other agent message after an outside run end": no session test where a message that writes a control-plane item (artifact tool call) after an outside run end stores it once. | fix-now | fixed |
| S16 | Standards | P1 | `session.rs:229-238, 1026-1034` | "Publish live text, write draft, mark written" (D6 order) duplicated. | fix-now | fixed |
| S17 | Standards | P1 | `transcript.rs:236`, `writer.rs:403`, `task_views.rs:899` | `ItemState::parse(..).ok_or_else(InvalidData)` repeated 3×. | fix-now | fixed |
| S18 | Standards | P1 | `session.rs:965-995, 1076-1080, 1109` | `BatchApply` keeps redundant `config` field and `rc` parameter. | fix-now | fixed |

Round-1 rows S1, S2, S4–S12, S14, S15, SP1–SP12: fixed (f467f7de, 78bb1217, 69568a84).

User decision (2026-12-18): Fix blocking + P1 (SP13, SP14, SP15, S16, S17, S18).

## Round 3 (2026-12-18)

- Implementer fix round 2: ecbc0a72 = HEAD_3. 3609 cargo tests passed (container socket); fmt, clippy (re-verified by orchestrator for df-db/df-agent-channel), machete, docs-build ok. SP14 test never red (old count already exact per implementer); SP15: factory tool call after outside run end is refused, so the test asserts refusal + single ack.
- Reviewed range: 69568a84...ecbc0a72. Security: 0 findings. S16, S17, S18, SP13, SP14, SP15: fixed (ecbc0a72). SP14 claim verified by the spec reviewer (sign requests are filtered before `apply`; the new counter also fixes an unknown-body miscount). SP15: refusal of tool calls after run end predates the change (85fa76cc).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| SP16 | Spec | Blocking | `specs/transcript-storage/spec.md:126-128`, `tasks.md` 3.3 | Scenario "Other agent message after an outside run end" requires a message that writes a notice after run end; none exists in this build (tool calls refused, `PushReport` writes no item; `JobEnded` is `run-job-tool`). Fix the spec, not the code. | fix-now | fixed |
| SP17 | Spec | P1 | `docs/content/operations/upgrades.md:64-66` | Note says "messages and tool calls"; the migration also interrupts open thoughts. | fix-now | fixed |
| S19 | Standards | P3 | `df-agent-channel/src/session.rs:43` | `#[cfg(test)]` import only test children use. | | cosmetic |
| S20 | Standards | P3 | `df-db/src/transcript/items.rs:42-50` | `ItemState::parse` only used by `from_column`. | | cosmetic |
| S21 | Standards | P3 | `session/draft_tests.rs:482` | `SignRequest` fully qualified. | | cosmetic |

User decision (2026-12-18): Fix blocking + P1 (SP16 spec/tasks rewording, notice variant moved to `run-job-tool`; SP17). Fix round 3 (last allowed).

## Round 4 (2026-12-18)

- Implementer fix round 3: cbd5c0dd (text only: transcript-storage spec scenario reworded plus new scenario "Control-plane item after an outside run end", tasks.md 3.3, design D3, `run-job-tool` jobs spec gets "Job end after an outside run end", upgrades.md). `openspec validate` ok for both changes, `just docs-build` ok.
- Checked by the orchestrator (cbd5c0dd, docs and openspec only): SP16 fixed, SP17 fixed. One upgrades.md line over 100 chars rewrapped by the orchestrator (491d281e).
- No blocking finding open.

## Finish

- Tech debt: S3 → TD-149 (user approved).
- Docs: `just docs-build` ok. Pages changed: operations/upgrades.md, observability/telemetry.md, architecture/agent-runs.md, using/tasks.md, demo.md, docs/architecture.md, ADR-0012, ADR-0079, adr/README.md, contract/README.md.
- Bazel build `--lockfile_mode=error`: ran in iteration 2 (Cargo/BUILD files unchanged since).
- Container tests: disk freed (`cargo clean`, user approved). Full e2e suite (`just e2e-local`, kind): 143 passed, 0 failed. `bazel test //crates/... //plugins/...` with the socket: 60/60 passed. No change needed.
- Deferred work for the backlog: none new (the notice-after-run-end scenario moved into the open change `run-job-tool`).
- Result: tasks 27/28 (5.4 at archive), 4 review rounds, 3 fix rounds. Fixed: 33 findings. Tech debt: TD-149. Cosmetic: S13, S19, S20, S21. Rejected: none.
