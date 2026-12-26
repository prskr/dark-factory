# Review log: subtask-closing-and-deadlocks

- BASE: 03cec8e6badfbae75165438d8a37368171221886
- Store: none
- Implementer: vibe
- Status: done

## Implementation

Runs (one vibe run per slice):

| Slice | Tasks | Run dir | Commit | Notes |
|---|---|---|---|---|
| A | 1.1, 2.1–2.5 | /tmp/vibe-subtask-closing-A-9FIB (session 5ef141eb-fc40-da2c-4416-c012f454a0e7) | 6c529238f7 | DONE, 6/27, checks green, container tests ran |
| B | 3.1–3.4 | /tmp/vibe-subtask-closing-B-5g4N (session a4d00e86-a96e-9352-c1cd-441f4a020c48) | 6ee85f41ce | DONE, 10/27, checks green, container tests ran; df-core Cargo.toml dev-dep (tokio test-util), MODULE.bazel.lock regenerated; one heredoc edit admitted |
| C | 3.5–3.6 | /tmp/vibe-subtask-closing-C-alZE (session af74d2e9-b1d2-95ae-ed20-7d2c9a3d801f) | cf7719dd69 | DONE, 12/27, checks green, container tests ran; mark_task_done passes no forge answers until 4.2 |
| D | 3.7–3.9 | /tmp/vibe-subtask-closing-D-94Lv (session ddd37135-6c0d-fd5f-ab5c-e2aa7d07c3ce) | e1e5aa8944 | DONE, 14/27; 3.8 open (project-links-delegation not merged); webhook deadline tests use real time instead of paused clock (pool timeouts) — claim to check |
| E | 4.1, 4.2, 4.4, 4.5 | /tmp/vibe-subtask-closing-E-jDpt (session 7fd94453-0cd0-7bb3-450d-49249afdbb07) | d4496fc1a3 | DONE, 18/27, checks green, container tests ran; no browser check; .sqlx: two stale entries kept on purpose — check |
| F | 4.3 (e2e) | /tmp/vibe-subtask-closing-F-zOqD (session cf711612-1320-3c10-ca0b-93948e4f3978) | a941aab06b | DONE, 19/27; orchestrator ran `cargo clean` before (18 GB → 77 GB free); e2e passed on kind; implementer ran docker rm -fv test-postgres, docker system prune -f, kind delete cluster |
| G | 5.1–5.4, 5.6 | /tmp/vibe-subtask-closing-G-Jb7L (session e5cfa605-b5c0-3648-1082-9cd16e96e775) | 79ce0ca56a | DONE, 24/27, checks + Bazel green, container tests ran; wake-parent-on-stopped-subtask not built; .sqlx stale entries dropped |
| H | 5.5 (e2e) | /tmp/vibe-subtask-closing-H-fqkH (session cd137c65-7399-16e9-cd6b-1861cacf6109) | db6cea2e54 | DONE, 25/27; e2e read_only 5/5, task_tree 4/4 passed |
| I | 6.1 | /tmp/vibe-subtask-closing-I-29Ww (session f1571e68-523c-0fc9-fc94-1c02336bae42) | 71e85ab741 | DONE, 26/27 (3.8 open: project-links-delegation not merged); clippy/machete/nextest 4748 pass; full e2e 171 pass with 2 sidecar NetworkPolicy tests failing (kindnetd nftables unsupported in sandbox, unrelated); implementer deleted stale /tmp dirs outside the repo to free disk |

HEAD_1: 71e85ab741

## Round 1 (2026-12-25)

- Implementer: 71e85ab741, tasks 26/27, checks green, container tests ran (2 sidecar e2e tests environment-broken)
- Reviewed range: 03cec8e6ba...71e85ab741

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-web/src/task_pages/view.rs:894` | "Mark done" item not disabled/busy during the forge read (D8, design-boards) | fix-now | open |
| P3 | Spec | Blocking | `crates/df-web/src/task_pages/view.rs:1013` | plural "Unknown state" line untested | fix-now | open |
| P4 | Spec | Blocking | `crates/df-db/src/tasks.rs` wait_edges/above_chain | "Through an unfinished subtask", "Dependency on a task above the parent" untested at df-db level | fix-now | open |
| P6 | Spec | Blocking | `docs/content/using/delegation.md` | docs miss that send_message to own-branch subtask waits for the turn | fix-now | open |
| P2 | Spec | P1 | `crates/df-orchestrator/src/webhooks.rs:94` | merge webhook asks the forge for redeliveries / final tasks, spending the shared budget | fix-now | open |
| S1 | Standards | P1 | `crates/df-orchestrator/src/webhooks/tests.rs:569` | real-time 2 s waits with a [2s,3s) window | fix-now | open |
| S2+S3 | Standards | P1 | merge.rs:144, webhooks.rs:98, task_pages.rs:845, tree.rs:251 | duplicated forge read, three deadline spellings, unused TaskId in pr_numbers_to_ask | fix-now | open |
| S6 | Standards | P1 | task_waits.rs tests, closing_tests.rs | not table-driven | fix-now | open |
| S7 | Standards | P1 | `crates/df-e2e/tests/task_tree.rs:279` | UI_TIMEOUT for a run wait | fix-now | open |
| S8 | Standards | P1 | `docs/content/using/tasks.md:322` | 401-char line | fix-now | open |
| S9 | Standards | P1 | `product/agent-playbook.md:138` | paragraph split across lines | fix-now | open |
| S12 | Standards | P1 | `contract/mcp/factory-tools.v2.json:493` | "child tasks" (glossary Avoid) | fix-now | open |
| S13 | Standards | P1 | proposal.md | TD-68 not named | fix-now | open |
| S14 | Standards | P1 | docs/architecture.md | new modules not listed | fix-now | open |
| P5 | Spec | P1 | df-db tests | "Failed target" failed half untested (pre-existing) | fix-now | open |
| S4 | Standards | P2 | runs.rs:499, tasks.rs:1004, migration | parent's-agent author check twice in SQL; hard-coded run states | fix-now (user) | open |
| S5 | Standards | P3 | `crates/df-db/src/tasks/tree.rs:172` | status: String parsed repeatedly | fix-now (user) | open |
| S10 | Standards | P3 | task_waits.rs:52, ClosingPr::None | naming | fix-now (user) | open |
| S15 | Standards | P3 | mark_task_done | bool `confirmed`, repeated test args | — | cosmetic |
| S11 | Standards | Rejected | `crates/df-db/src/task_events.rs:103` | expect on invariant by construction | — | rejected (one result per event by construction; CODING_STANDARDS allows) |
| — | Security | — | — | no findings | — | — |

User decision: Fix blocking + P1, plus S4, S5, S10.

## Round 2 (2026-12-25)

- Implementer: 0e2999df6e (fix commits bdf5baa9f2, daee4c2b1a, 0e2999df6e), tasks 26/27, checks green (4817 tests, Bazel 4 targets, docs, openspec), container tests ran, S7 e2e re-run
- Reviewed range: 71e85ab741...0e2999df6e
- Round 1 rows: P1, P2, P3, P4, P5, P6, S1, S2+S3 (partly; rest is R2-S1), S4, S5, S6, S7, S8, S9, S10, S12, S13, S14 confirmed fixed (0e2999df6e) by Standards and Spec reviewers. Security: no findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S1 | Standards | P1 | `crates/df-db/src/tasks/tree.rs:367` | `subtask_to_merge` keeps its own pr-number conversion (rest of S3) | fix-now | open |
| R2-S3 | Standards | P1 | `crates/df-db/src/tasks.rs:1293` | closed-status rule as literal `matches!` vs `TaskStatus::CLOSED` in the pre-check | fix-now | open |
| R2-S2 | Standards | P1 | `crates/df-db/src/tasks/tree.rs:929` | status parse maps to InvalidData instead of `DbError::Parse` via `?` | fix-now | open |
| R2-P2 | Spec | P1 | `crates/df-db/src/tasks/tests/dependency.rs:349` | "Through an unfinished subtask" target not `running` as the scenario says | fix-now | open |
| R2-S4 | Standards | P3 | `crates/df-core/src/task_waits.rs:299` | positional tuple test case | — | cosmetic |
| R2-P1 | Spec | P3 | `crates/df-web/src/task_pages/view.rs` | busy item keeps hover background | — | cosmetic |

User decision: Fix P1.

## Round 3 (2026-12-25)

- Implementer: 559b5d9eca, tasks 26/27, fmt/clippy ok, df-db + df-orchestrator 1661 tests pass, container tests ran
- Reviewed range: 0e2999df6e...559b5d9eca (production code, so reviewed by all three axes)
- R2-S1, R2-S2, R2-S3, R2-P2: fixed (559b5d9eca), confirmed by Standards and Spec. Security: no findings. No new findings.

## Finish (2026-12-26)

- Container tests: ran in every slice and fix round with `unix:///var/run/docker.sock`. Full e2e (6.1): 171 pass; `sidecar_direct_connection_blocked` and `sidecar_port_closed_to_other_pods` fail because kind's kindnetd cannot enforce NetworkPolicy in this sandbox (nftables unsupported); unrelated to this change, CI runs them.
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` passed at 559b5d9eca.
- Docs: `just docs-build` passed. Changed pages: `docs/content/using/delegation.md`, `docs/content/using/build-a-feature.md`, `docs/content/using/tasks.md`, `crates/df-core/docs/task-transitions.md`, `docs/architecture.md`, `design/agent-run.md`, `product/agent-playbook.md`.
- Tech debt: none created (the only P2, S4, was fixed on the user's request).
- Backlog: DF-240 (task 3.8: delegated tasks and closing/dependency waits, if `project-links-delegation` lands second). Task 3.8 left unticked as not applicable.
- Rounds: 3 reviews, 2 fix rounds. Fixed: 18 round-1 items, 4 round-2 items. Cosmetic: S15, R2-S4, R2-P1. Rejected: S11.
