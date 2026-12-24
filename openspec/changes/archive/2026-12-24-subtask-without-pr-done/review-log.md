# Review log: subtask-without-pr-done

- BASE: f9fe849bb9542a46f5667281bb9095b03a772fba
- Store: none
- Implementer: vibe
- Status: done

Preflight: `cargo clean` run (free disk 20 GB → 77 GB). DOCKER_HOST=unix:///var/run/docker.sock.

## Sections

- Section 2 (df-core, 2.1–2.4): done, iteration 1 (54bea59245, c767c0e997, 6186176ca9)
- Sections 3–5 (df-db, docs, checks): done, iteration 1 (cec17b4fd4, 13384435fe, e57a17f63b)

## Iteration 1 notes (section 2)

- The new `TaskSnapshot` fields are placeholders in `df_db::task_events::load_snapshot`
  (`top_level: true` keeps the previous rule: only read-only subtasks Done at once) until task
  3.2 loads the real values; without them df-db would not compile after task 2.2.
- TD-153: the `toml` serializer reproduces the rendered document byte for byte, so the
  testdata fixtures are unchanged; `crates/df-core/BUILD.bazel` needed no edit
  (`all_crate_deps` reads the regenerated `MODULE.bazel.lock`).

## Iteration 1 notes (sections 3–5)

- Tasks 3.1–3.4: new module `crates/df-db/src/runs/tests/no_pull_request.rs` (14 tests, one per
  scenario). Red/green verified by stashing the `load_snapshot` change with `.sqlx`: the five
  tests that expect `completed` fail without it, all 14 pass with it. `.sqlx/` was regenerated
  with `cargo sqlx prepare --workspace -- --all-targets` against a `sqlx_prepare` database in the
  shared `df-test-postgres` container (migrations applied with `cargo sqlx migrate run`).
- One existing test changed expectation: `a_completion_releases_the_dependent_and_wakes_the_parent_in_one_transaction`
  (crates/df-db/src/runs/tests.rs) — its fixture (writable child, no PR, no push) is the case this
  change reclassifies, so the child is now `completed`, not `in_review`.
- `load_snapshot` grew over `clippy::too_many_lines` with the new reads; the active-run read and
  the ever-pushed query moved into helpers (e57a17f63b), queries unchanged.
- Docs (4.2): new section "Subtasks without a pull request" in `docs/content/using/delegation.md`,
  the `completed` row and "What needs you" in `docs/content/using/tasks.md`, the run end table and
  `complete_task` row in `docs/content/architecture/agent-runs.md`, and the run outcome table of
  `crates/df-agent-channel/docs/configuration.md`; `just docs-build` passes, anchors verified in
  the built site.
- Checks (5.1): `cargo fmt --all --check`, `cargo clippy --all-targets --all-features -- -D
  warnings`, `cargo machete` clean; `cargo nextest run -p df-core -p df-db` (also with
  `--all-features`): 1845 passed, 0 skipped, all container-backed tests ran with
  `DOCKER_HOST=unix:///var/run/docker.sock`; `openspec validate subtask-without-pr-done --strict`
  valid. No Bazel input changed (test `srcs` are globbed), so no Bazel run.

## Round 1 (2026-12-24)

- Implementer: f1a1455037 (HEAD_1), tasks 13/13, checks fmt/clippy/machete/nextest/docs-build ok, container tests ran
- Reviewed range: f9fe849...f1a1455037
- Security: no findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| SP1 | Spec | P1 | `crates/df-core/src/task_transition.rs:573` | `has_no_pull_request` also skips `EnqueuePrSync` for non-`completed` outcomes (design D2, correct: a push in the ending run sets `task_branch_ever_pushed`); untested | add test | open |
| S1 | Standards | P1 | `crates/df-db/src/runs/tests/no_pull_request.rs:682-791` | five push-verdict tests differ only in input and expected status; CODING_STANDARDS asks for one table-driven test | merge into table | open |
| S2 | Standards | P1 | `crates/df-core/src/task_transition/no_pull_request_tests.rs:458-513` | three exclusion tests differ only in snapshot fields | merge into table | open |
| S3 | Standards | P1 | `crates/df-db/src/task_events.rs:396-398` | existing-branch derivation copied from `tasks.rs:136` | extract one function | open |
| S6 | Standards | P1 | `crates/df-db/src/runs/tests/no_pull_request.rs:908` | test name uses glossary _Avoid_ word "child" | rename to "subtask" | open |
| SP2 | Spec | P1 | `docs/content/architecture/agent-runs.md:159` | run-end row omits "with no pull request" for the writable subtask | add it | open |
| S7 | Standards | P1 | `docs/content/using/delegation.md:123-127` | paragraph reflow leaves a short line | reflow | open |
| S4 | Standards | P3 | `crates/df-core/src/task_transition/no_pull_request_tests.rs:20-50` | test helpers copied from `read_only_tests.rs` / `tests.rs` | — | cosmetic |
| S5 | Standards | Rejected | `crates/df-db/src/runs/tests/no_pull_request.rs:886-925` | df-db tests repeat df-core effects | — | rejected (tasks 3.3/3.4 ask for them; they test the DB applying the effects: dependency release, message row) |
| — | Standards | Rejected | `mistral_vibe.rs` (verified) | doubt that `toml` output is byte-identical | — | rejected (fixture test `the_document_for_mistral_large_4_equals_the_design_example` compares the full document with unchanged testdata) |

User decision: Fix blocking + P1 (SP1, S1, S2, S3, S6, SP2, S7).

## Round 2 (2026-12-24)

- Implementer: 2f7883b3c6 (HEAD_2; commits 367ab74285, f93862e4d2, 11e02c3c58, 2f7883b3c6), tasks 13/13, checks fmt/clippy/machete/nextest (1840 passed)/docs-build ok, container tests ran
- Reviewed range: f1a1455037...2f7883b3c6
- Security: no findings
- Round 1 rows SP1, S1, S2, S3, S6, SP2, S7: fixed (367ab74285..2f7883b3c6), confirmed by Standards and Spec

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S1 | Standards | P1 | `crates/df-db/src/tasks.rs:142` | new `on_existing_branch(key, branch)` is `pub`; only caller is in the crate | make it `pub(crate)` | open |
| R2-S2 | Standards | P3 | `crates/df-db/src/runs/tests/no_pull_request.rs:121-176` | 6-field positional tuple in the table test; a named `Case` struct would read better | — | cosmetic |

User decision: Fix blocking + P1 (R2-S1).

## Round 3 (2026-12-24)

- Implementer: 3d3edf7bb5 (HEAD_3), df-db nextest 1184 passed, clippy ok, container tests ran
- Reviewed range: e5e54b2afd...3d3edf7bb5, checked by the orchestrator (one-word visibility change, `pub` → `pub(crate)`, exactly R2-S1)
- R2-S1: fixed (3d3edf7bb5)

## Finish

- Container tests: ran in every implementer run (`DOCKER_HOST=unix:///var/run/docker.sock`), none skipped
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` ok (165 targets)
- Docs: `just docs-build` ok; changed pages: `docs/content/using/delegation.md`, `docs/content/using/tasks.md`,
  `docs/content/architecture/agent-runs.md`, `crates/df-agent-channel/docs/configuration.md`,
  `crates/df-core/docs/task-transitions.md`, `docs/architecture.md`
- Tech debt: TD-153 fixed and deleted; no new entries (no P2 findings)
- Deferred work: the failing `pr.sync` bug is DF-237 (created at archive); DF-110 lost its "special case" note, which this change built
- Totals: fixed 8 (SP1, S1, S2, S3, S6, SP2, S7, R2-S1), cosmetic 2 (S4, R2-S2), rejected 2 (S5, toml byte-identity doubt)
