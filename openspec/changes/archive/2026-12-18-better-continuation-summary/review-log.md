# Review log: better-continuation-summary

- BASE: 34e90e9242113b7d0aa26be11965399139bac573
- Store: none
- Status: done

## Implementation

| Section | Commit | Tasks |
|---------|--------|-------|
| 1 | 237750b1 | 1.0–1.4 (1.1: real Claude Code / OpenCode payloads not checked, "(unverified)" kept; to be confirmed in review) |
| 2 | 5b076c57 | 2.1–2.5 (claims to check in review: 2.5 assign tests use one earlier run, not two; empty-turn-id tool calls get no DB output though Rust counts them in the window; newest entry's output may be dropped) |
| 3 | 6b431707 | 3.1–3.2 (factory-agent skills mode test fails only under sandbox umask 007, passes with 022; unrelated) |
| 4 | d196485b | 4.1–4.3 (df-web full suite re-run by orchestrator: 1672 pass. Claim to check: "Default project" no-minion-request part asserted only by missing dependency; strategy result only logged until section 5. Browser check at 1440 px done, 390 px not) |
| 5a | 308feae2, 05410de3 | 5.1–5.3 (5.3 tests red only at compile) |
| 5b+6 | 7b95af07, 2281f7bc, 79be681f, bf66bc87, f469a5c5 | 5.4–5.6, 6.1, 6.2 (6.3 is archive-time). dark-factory: 2 secret_store tests fail without the wasm test plugin built (unrelated). Bazel build --lockfile_mode=error ok |

## Round 1 (2026-12-18)

- Implementer: HEAD_1 f469a5c5, tasks 23/24 (6.3 archive-time), checks: clippy, machete, file length, check-crates, docs-build, openspec validate, Bazel build ok; container tests ran (docker.sock)
- Reviewed range: 34e90e92...f469a5c5

Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1, S14, P7 | Spec, Standards | Blocking | `crates/df-db/src/transcript.rs:390`, `docs/tech-debt/TD-92.md:13` | `output_raw` (rawOutputJson, up to 64 KiB) is selected for every tool call, not only the window (task 2.1, D2); TD-92 text says "no tool output" and "planned minion strategy" | fix: guard `output_raw` like `output_content`; df-db test; update TD-92 | open |
| S1 | Standards | Blocking | `crates/df-db/src/minion.rs:38` | waiting-job query on `outbox` lives in `minion.rs` (AGENTS.md: query in the module of its table) | fix: move to `outbox.rs` | open |
| S2 | Standards | Blocking | `crates/df-db/src/minion.rs:69` | `projects.continuation_summary` read lives in `minion.rs` | fix: move to `catalog.rs` | open |
| P2 | Spec | Blocking | `crates/df-agent-channel/src/summary.rs:201` | stored form puts the dropped-entries line under "Recent activity"; spec says right after the task header | fix: right after the header in the stored form too; assign test | open |
| P3 | Spec | Blocking | `tasks.md:8` | 1.1 ticked, but real Claude Code/OpenCode payloads were not checked and "(unverified)" stays | user decides | open |
| P5 | Spec | Blocking | `crates/dark-factory/src/outbox.rs:285` | "Restart during a summary job": stored summary update after restart not asserted (stub handler) | fix: real handler with fake ModelCall, assert `task_summaries` | open |
| P6 | Spec | Blocking | `design/agent-run.md:265` | says "mechanical summary is the only one built so far", "transcript events"; stored form not described | fix docs | open |
| S3 | Standards | P1 | `assign.rs:703`, `summary/job.rs:130`, `df-db minion.rs:69` | effective-strategy rule written 3 times | one function, called from all three | open |
| S4 | Standards | P1 | `summary.rs:158`, `summary/window.rs:70` | head/tail cut with marker duplicated | one helper | open |
| S7 | Standards | P1 | `crates/df-db/src/transcript.rs:327` | `continuation_items` has no production caller | delete; tests use `continuation_range` | open |
| S9 | Standards | P1 | `summary.rs:218` | `source: &'static str` | enum with `as_str` | open |
| S10 | Standards | P1 | `crates/df-minion/src/outbox.rs:68` | generic `db`/`id_of` exported from df-minion, `db` unclear at call sites | move to `df_db::outbox` with telling names | open |
| S11 | Standards | P1 | `summary.rs:1` | stale module doc | describe both strategies and `job` | open |
| S12 | Standards | P1 | `crates/factory-agent/src/harness.rs:316` | str sliced twice, not `.get()` | bind once with `.get()` | open |
| S5 | Standards | P2 | `summary/job.rs:52`, `window.rs:24` | turn-grouping logic duplicated | matters when the turn rule changes | open |
| P4 | Spec | P2 | `crates/df-db/src/transcript.rs:359` | tool calls without turn id counted in the window in Rust but get no output from SQL | matters when a harness emits tool calls without turn ids | open |
| S6 | Standards | P3 | `transcript.rs:347` | summary kinds array repeated | — | cosmetic |
| S8 | Standards | P3 | `transcript.rs:339` | `continuation_range` bool flag plus range params | — | cosmetic |
| S13 | Standards | P3 | `crates/dark-factory/src/outbox.rs:161` | test fake `Instant` shadows std name; helper `three` | — | cosmetic |
| S16 | Standards | P3 | `crates/factory-agent/src/tests/harness.rs` | TD-7 not mentioned | unaffected by the change | cosmetic |
| S15 | Standards | Rejected | `crates/df-db/src/runs.rs:599` | TD-15 not mentioned | proposal "Out of scope" names TD-15 | rejected (named in proposal) |

User decision: fix Blocking + P1 + S5 + the mechanical P3 findings (S6, S8, S13; S16 needs no code). P3 (task 1.1): accepted, keep ticked, tracked as tech debt (P2). P4 stays P2 tech debt.

## Round 2 (2026-12-18)

- Implementer: de045b90 (fix round 1: items P1/S14/P7, S1, S2, P2, P5, P6, S3, S4, S5, S6, S7, S8, S9, S10, S11, S12, S13 reported fixed; item P1 guard has no test, reported not observable through public rows), tasks 23/24, checks ok; container tests ran
- Orchestrator check: `summary::input::tests::other_kinds_show_the_known_fields_as_compact_json` (added in 237750b1) fails when cargo unifies serde_json `preserve_order` (`cargo test -p df-agent-channel -p factory-agent`, so also `cargo test --workspace`); implementer called it unrelated, it is not.
- Reviewed range: f469a5c5...de045b90

Round 1 rows: P1/S14/P7, S1, S2, P2, P5, P6, S3–S13 → fixed (de045b90), confirmed by both reviewers; S9 only half done (see R2-S1). P1 guard without test accepted (not observable through public rows). Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P8, R2-S3 | Spec, Standards | Blocking | `crates/df-agent-channel/src/summary/input.rs:183` | Other-kind input JSON key order depends on serde_json `preserve_order`; test fails under `cargo test --workspace`, and the production tool line varies with the build's feature set | fix: emit keys in a fixed order in code; keep the test | open |
| R2-S1 | Standards | P1 | `crates/df-agent-channel/src/metrics.rs:181` | `record_continuation` still takes `&'static str` source (S9 half done) | take `SummarySource` | open |
| R2-S2 | Standards | P1 | `crates/df-db/src/transcript.rs:336` | `all_of_other_runs` used only by tests/as base; docs of it and `after_stored_summary` wrong (every `Assign` uses `after_stored_summary`) | make it private or remove; fix both docs | open |
| P9 | Spec | P1 | `crates/df-agent-channel/src/summary.rs:220` | `recent` condition `line.is_some() \|\| …` is leftover from the old line position | simplify to `!entries.is_empty()` | open |
| P10 | Spec | P3 | `design.md:73,157-166`, `tasks.md` | D7 layout lacks the dropped-entries line; D2/tasks still name `continuation_items` | update the design text | cosmetic |

User decision: fix Blocking + P1 (P8/R2-S3, R2-S1, R2-S2, P9); P10 stays cosmetic.

## Round 3 (2026-12-18)

- Implementer: eb28ec12 (fix round 2: P8/R2-S3 BTreeMap ordering, R2-S1, R2-S2, P9), checks: fmt, clippy, machete ok; df-agent-channel alone and with factory-agent pass; df-db, dark-factory pass (known unrelated failures only)
- Reviewed range: de045b90...eb28ec12 (26+/12-)

Round 2 rows P8/R2-S3, R2-S1, R2-S2, P9 → fixed (eb28ec12), confirmed by standards and spec reviewers. Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-S1 | Standards | P3 | `crates/df-agent-channel/src/metrics.rs:16`, `summary/input.rs:6` | inconsistent import grouping (no repo rule) | — | cosmetic |

User decision: finish; write TD-150 (P3) and TD-151 (P4).

## Finish (2026-12-18)

- Round 1 statuses: P3 → tech-debt (TD-150); P4 → tech-debt (TD-151); S16 cosmetic (TD-7 unaffected).
- Container tests: ran in every implementer round (docker.sock); none skipped. Known unrelated failures: factory-agent skills mode test under umask 007; dark-factory secret_store tests without the wasm test plugin.
- Bazel build `--lockfile_mode=error //crates/... //plugins/...`: ok. `just docs-build`: ok. `cargo xtask tech-debt check`: ok.
- Docs changed: `docs/content/architecture/agent-runs.md`, `docs/content/using/{chats,setup,factory-minion}.md`, `docs/content/observability/telemetry.md`, `docs/content/operations/upgrades.md`, `crates/factory-agent/docs/claude-acp.md`, `design/agent-run.md`, `docs/architecture.md`, `docs/tech-debt/TD-92.md`.
- Tasks 23/24: 6.3 (DF-211 reminder) is due at archive.
- Tech debt created: TD-150, TD-151.
