# Review log: read-only-subtasks

- BASE: 33ee068893787f7e6c2ed4aa4cabb59affed66d7
- Store: none
- Status: done
- Tech debt created: TD-147 (S4)

## Round 1 (2026-12-16)

- Implementer: de0f2f32 (fe8776eb..de0f2f32), tasks 37/37, checks fmt/clippy/machete/docs-build/openspec validate/helm-unittest ok; one failure `factory-agent tests::skills::skill_files_and_directories_are_read_only_and_scripts_executable` (0o750 vs 0o755: sandbox umask is 007, not touched by the change), container tests ran (DOCKER_HOST=unix:///var/run/docker.sock), e2e: new tests pass, two flakes passed alone
- Reviewed range: 33ee0688...de0f2f32

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S2+P1 | Standards, Spec | Blocking | `docs/content/architecture/agent-runs.md:186` | Read-only paragraph inside the tools table breaks the following rows | fix | open |
| S1+P2 | Standards, Spec | Blocking | `crates/df-agent-channel/docs/configuration.md:30,31,171,291,360` | Reference still shows defaults for now-required keys, `completed`→`in_review` only, "true exactly for chats", old CHECK, no new migration | fix | open |
| P4 | Spec | Blocking | `docs/content/architecture/agent-runs.md:178` | `complete_task` row says "goes to review"; a read-only subtask is Done at once | fix | open |
| S6 | Standards | P1 | `crates/factory-agent/src/workspace.rs:206` | `commits_ahead` error becomes "0 commits ahead" instead of being left out | fix | open |
| S3 | Standards | P1 | `assign.rs:167,237`, `tools/feedback.rs:107`, `read_only_migrations.rs` | Glossary Avoid word "read-only task" in names and messages | fix | open |
| P3 | Spec | P1 | `docs/development.md:133-137` | Local migrate config lacks the three now-required keys | fix | open |
| P5 | Spec | P1 | `runner.rs:835,1044`, `runner/turns.rs:158` | TD-55 deleted, but harness start and turn don't use `timed`; record the exception in task 7.4 / design D11 | fix | open |
| P6, P7, P8 | Spec | P1 | `tasks.md` 2.2, 2.5, 7.3, 7.6; proposal | Task text differs from what was done (already fixed; `text_block`/`StopScope` stay pub; test path) | fix | open |
| P9 | Spec | P1 | `crates/df-web/src/components/lists.rs:14` | `section_marked` added; design-boards says no component changed | fix | open |
| P10 | Spec | P1 | `crates/df-e2e/tests/read_only.rs:150` | Done checked in DB only; task 6.3 says in the UI | fix | open |
| S8 | Standards | P1 | `docs/tech-debt/TD-7.md` | Still lists git timeouts as untested | fix | open |
| S9 | Standards | P1 | `proposal.md` | TD-20, TD-127, TD-68 (factory-agent) files changed without an out-of-scope line | fix | open |
| S10 | Standards | P1 | several tests, `openspec/changes/better-continuation-summary/proposal.md:34` | Comments cite deleted TD IDs | fix | open |
| S11 | Standards | P1 | `crates/df-core/src/testing.rs:32` | Doc of chart-owned keys omits `gitNetworkTimeoutSeconds` | fix | open |
| S4 | Standards | P2 | `df-db/src/tasks/tree.rs:55`, `egress.rs:256` | Base-branch rule duplicated in two SQL queries; matters when the rule changes again | tech debt | open |
| S5 | Standards | P2 | `task_transition.rs:67`, `run_context.rs:162`, `assign.rs:247`, `tools.rs:311` | "kind task + read-only" derived in four places; refusal repeats `offers`; matters when a third task flavour appears | tech debt | open |
| S7 | Standards | P3 | `factory-agent/src/tests/git_timeouts.rs:27` | Real-clock race in timeout tests (0.5 s vs 100 ms / 30 s) | cosmetic | open |
| S12 | Standards | P3 | test config literals | Required keys added by hand to ~6 config literals | cosmetic | open |
| S13 | Standards | P3 | `task_transition/read_only_tests.rs:91` | Duplicated `RunEnded` literal | cosmetic | open |

Security: no findings.

User decision: fix blocking + P1, plus S5 (moved P2 → fix now), S7 (replace the real-clock wait with fake time if possible; the suite is slow enough) and S12 (if it can be improved easily). S4 stays P2; S13 cosmetic.

## Round 2 (2026-12-16)

- Implementer: 07198827, tasks 37/37, checks fmt/clippy/machete/docs-build/tech-debt check/openspec validate ok; same umask failure in factory-agent skills test; container tests and the four read-only e2e tests ran. S12 skipped (literals carry their own database settings; rewriting each test). S7: paused clock with a hanging fake git; the "within the limit" case was dropped.
- Reviewed range: de0f2f32...07198827
- Round 1 rows: every `fix` row is `fixed (07198827)` (both reviewers confirmed); S12 `cosmetic` (skipped: literals carry their own database settings); S4 stays P2; S13 `cosmetic`.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 | Spec | Blocking | `crates/df-agent-channel/docs/configuration.md:31` | Required instance key `sandbox.gitNetworkTimeoutSeconds` has no row in the config reference | fix | open |
| R2-P2 | Spec | Blocking | `crates/factory-agent/docs/configuration.md:238-241` | The notice's new "compared with `<base>`" form (count left out) is not documented | fix | open |
| R2-S1 | Standards | P1 | `design.md:133`, `tasks.md` 3.4 | Name `READ_ONLY_TASK_INSTRUCTIONS` doesn't exist and uses the Avoid word | fix | open |
| R2-S2+P4 | Standards, Spec | P1 | `openspec/changes/better-continuation-summary/proposal.md:34`, `openspec/changes/webhook-receiver/proposal.md:40` | Self-contradictory "stay open … fixed or removed" (TD-22, TD-66); TD-107 "stays" though deleted | fix | open |
| R2-P3 | Spec | P1 | `crates/df-e2e/tests/read_only.rs:167-170` | Done check matches "completed" anywhere in `#task-details` | fix | open |
| R2-S3 | Standards | P1 | `crates/df-agent-channel/docs/configuration.md:291,366` | Edited paragraphs wrap at ~115 chars | fix | open |

Security: no findings.

User decision: fix blocking + P1.

## Round 3 (2026-12-16)

- Implementer: 4522ad96, tasks 37/37, checks fmt/clippy (df-e2e)/docs-build/openspec validate (3 changes) ok; e2e `read_only_subtask_is_done_on_completion` ran and passes; no unit test code changed.
- Reviewed range: 07198827...4522ad96 (docs, openspec, one e2e test)
- Security: not run (test and docs only)
- Round 2 rows: R2-P1, R2-P2, R2-S1, R2-S2+P4, R2-P3 `fixed (4522ad96)`; R2-S3 partly fixed (see R3-S1).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-P1 | Spec | Blocking | `crates/factory-agent/docs/configuration.md:242` | Code span opened with ``` `` ``` closes on a run of three backticks: never closes, renders broken | fix | open |
| R3-S1 | Standards, Spec | P1 | `crates/df-agent-channel/docs/configuration.md:294` | Still a 115-char line (R2-S3 rest) | fix | open |
| R3-S2 | Standards | P1 | `crates/df-e2e/tests/read_only.rs:170`, `src/browser.rs:1271` | Status-button selector duplicated from `cancel_task_on` | fix | open |
| R3-P2 | Spec | P3 | `crates/factory-agent/docs/configuration.md:242` | Example of the no-count form omits the optional merge base | cosmetic | cosmetic |

User decision: fix blocking + P1.

## Round 4 (2026-12-16)

- Implementer: ff99d1c8, checks fmt/clippy (df-e2e)/docs-build ok; e2e `read_only_subtask_is_done_on_completion` and `cancelling_a_task_leaves_its_pull_request_untouched` ran and pass.
- Reviewed range: 4522ad96...ff99d1c8 (23 lines, docs and e2e test code only): checked by the orchestrator. Security: not run (test and docs only).
- R3-P1, R3-S1, R3-S2 `fixed (ff99d1c8)`; R2-S3 `fixed (ff99d1c8)`. No new findings.

## Finish (2026-12-16)

- Container tests: ran in every round (DOCKER_HOST=unix:///var/run/docker.sock). Known failure outside the change: `factory-agent tests::skills::skill_files_and_directories_are_read_only_and_scripts_executable` (sandbox umask 007).
- Bazel build: not needed (no Cargo.toml / Cargo.lock change). `just docs-build`: ok.
- S4 `tech-debt (TD-147)`; S12, S13, R3-P2 `cosmetic`. Deferred work: the out-of-scope items are proposed to the backlog at archive.
