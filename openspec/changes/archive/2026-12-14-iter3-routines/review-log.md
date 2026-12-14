# Review log: iter3-routines

- BASE: ca8eb44da5fdd434de9593c13636a3ab110bbbdf
- Store: none
- Status: done

Preflight (2026-12-14): tech-debt gate passes after `b3576973`; design record approved (10 boards); the design gate's "artifacts changed after the record" rule was waived by the user, because `b3576973` only names tech debt and doesn't change the UI scope. `DOCKER_HOST=unix:///var/run/docker.sock`.

## Round 1 (2026-12-14)

- Implementer: 5c0d2971, b330e52a, f47e58aa (HEAD_1 = f47e58aa), tasks 19/19 (6.3 ticked with an "open:" note: factory-agent Bazel test target fails on macOS, `cargo deny` reports RUSTSEC-2026-0675 on `ecdsa`; the implementer reports both as failing without this change, unverified). Checks per report: fmt, clippy (workspace without factory-agent), machete, typos, file length, tech-debt check, openspec validate, docs-build pass; df-core 390, df-db 825, df-orchestrator 283, df-web 1533, df-agent-channel 29 tests pass. Container tests: ran (`just e2e-local` 129 ok). Browser check by eye against `design-boards.md` (screenshots not kept).
- Reviewed range: ca8eb44d...f47e58aa
- Security: 0 findings. Verified by the orchestrator: P1 (switch in form), S1 (`exists` only called from a test), S3 (AGENTS.md toast rule), 6.3 failures pre-existing (no `ecdsa` change in `Cargo.lock`; factory-agent macOS limit).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P5 | Spec | Blocking | `df-orchestrator/src/scheduler/routine_tests.rs` | "Skip logged" untested | fix-now | open |
| P6 | Spec | Blocking | `df-web/src/config_pages/tests/routines.rs` | "Disabled routine that never fired" cells untested | fix-now | open |
| P8 | Spec | Blocking | `df-web` layout tests, e2e | "New routine on a phone", "Routines on a phone" untested | fix-now | open |
| S3 | Standards | Blocking | `config_pages/routines.rs:425` | hand-built toast against `crates/df-web/AGENTS.md` | fix-now | open |
| P1 | Spec | P1 | `routines/form.rs:111` | form Enabled is a switch, design says checkbox | fix-now | open |
| P2 | Spec | P1 | `routines/list.rs:123,208` | timezone/outcome text colours | fix-now | open |
| P3 | Spec | P1 | `routines/list.rs:160` | phone card action layout | fix-now | open |
| P4 | Spec | P1 | `routines/list.rs:225` | Run now icon | fix-now | open |
| P7 | Spec | P1 | preview test | full preview string not asserted | fix-now | open |
| P9 | Spec | P1 | `tests/routines.rs:211` | duplicate name: nothing-stored unasserted | fix-now | open |
| P10 | Spec | P1 | `df-e2e/tests/routines.rs:71,101` | title date and creator after delete | fix-now | open |
| P11/S9 | Spec+Standards | P1 | `tasks.md:84` | 6.3 text edited with "open:" note | fix-now | open |
| S1 | Standards | P1 | `df-db/src/routines.rs:177` | dead `exists` | fix-now | open |
| S2 | Standards | P1 | `routines/form.rs:131` | error texts duplicate `ScheduleError` | fix-now | open |
| S4 | Standards | P1 | `routines/list.rs:25,34` | `path` duplicates `with_filter` | fix-now | open |
| S7 | Standards | P1 | `docs/architecture.md:49` | broken sentence | fix-now | open |
| S8 | Standards | P1 | `docs/content/using/routines.md:100` | internal change names in docs | fix-now | open |
| S5 | Standards | P3 | `scheduler.rs:37` | `log_firing` above constants | — | cosmetic |
| S6 | Standards | P3 | `routines.rs:315`, `fire.rs:38` | two structs named `Locked` | — | cosmetic |
| P12 | Spec | P3 | `routines.rs:406` | toast on Run now; `Disabled` arm required by shared enum | — | cosmetic |

All 17 fix-now rows: fixed (c6b7c204), confirmed by the round 2 standards and spec reviews.

## Round 2 (2026-12-14)

- Implementer: fork (the implementer agent's model was unavailable), c6b7c204 (HEAD_2). Checks per report: 3213 crate tests, full `just e2e-local`, clippy (without factory-agent), fmt, file length, tech-debt check, openspec validate, docs-build pass. `.sqlx`: only the `exists` query file removed; spec review confirmed no stale metadata.
- Reviewed range: 18b05f4f...c6b7c204. Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S1 | Standards | Blocking | `crates/df-web/AGENTS.md:26`, `components/toast.rs:62` | toast rule names only `toast_answer`/`error_toast`; new `with_toast` is a third way | fix-now | open |
| R2-S2 | Standards | P1 | `components/toast.rs:54,67` | toast partial built twice | fix-now | open |
| R2-P1 | Spec | P1 | `config_pages/tests/routines.rs:242` | never-fired test asserts only the phone card, not the table cells | fix-now | open |
| R2-S3 | Standards | P3 | `config_pages/routines.rs:196,228` | `"/routines"` literal in two redirects | — | cosmetic |

User decision: fix blocking + P1 (standing instruction).

## Round 3 (2026-12-14)

- Implementer: fork, 625dc840 (HEAD_3). `cargo nextest run -p df-web` 1537 pass, clippy pass.
- Reviewed range: c6b7c204...625dc840, 17 lines: checked by the orchestrator (one AGENTS.md sentence, a behaviour-neutral helper extraction, test assertions; each does exactly what its fix-list item asked).
- R2-S1, R2-S2, R2-P1: fixed (625dc840). No new findings.

## Finish

- Container tests: ran (full `just e2e-local` in rounds 1 and 2 with `/var/run/docker.sock`; crate tests with containers).
- Bazel: `--lockfile_mode=error` build passes except `//crates/factory-agent:factory_agent_test`, which does not build on macOS without this change (`rustix::fs::mknodat`); CI builds it on Linux.
- `cargo deny check`: RUSTSEC-2026-0675 on `ecdsa`, already on `main` (this change does not touch `ecdsa` in `Cargo.lock`).
- Docs: `docs/content/using/routines.md` (new), `docs/content/using/_index.md`, `docs/content/using/chats.md`, `docs/architecture.md`, `docs/design-system.md`, `docs/design-workflow.md`; `just docs-build` passes.
- Tech debt: none (no P2 findings). TD-117 fixed and deleted.
- Cosmetic: S5, S6, P12, R2-S3.

## PR #565, round 1 (2026-12-14)

CI: all green (bazel, build, check, e2e, validate, CodeRabbit). CodeRabbit: 11 inline comments.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| CR1 | Spec | Blocking | `df-db/src/routines/fire.rs:170` | Run now firings are not logged ("Skipped firings are logged": every firing) | fix-now | fixed |
| CR2 | Correctness | Blocking | `df-db/src/routines/fire.rs:197` | a long name loses the date suffix when the title is cut at 80 chars | fix-now | fixed |
| CR4 | Standards | Blocking | `df-e2e/tests/routines.rs:38` | Run now task not registered for fixture teardown (e2e: leave no running sandbox) | fix-now | fixed |
| CR6 | Correctness | Blocking | `df-web/src/config_pages/routines.rs:367` | toggle writes all fields read earlier, overwriting a concurrent edit (verified) | fix-now | fixed |
| CR3 | Test | P1 | `df-e2e/src/db.rs:302` | title date from a later clock read; flaky at midnight | fix-now | fixed |
| CR5 | Standards | P1 | `df-e2e/tests/routines.rs:91` | `RUN_TIMEOUT` for a DB deletion | fix-now | fixed |
| CR7 | Correctness | P1 | `routines/form.rs:85,101` | schedule and timezone previews race on the same target | fix-now | fixed |
| CR9 | Test | P1 | `config_pages/tests/routines.rs:501` | preview handler test uses the live clock; fails on DST days | fix-now | fixed |
| CR10 | Correctness | P1 | `df-web/src/layout.rs:373` | floating New routine drops `?project=` | fix-now | fixed |
| CR11 | Test | P1 | `df-core/src/schedule.rs:106` | spring-forward test asserts dates only | fix-now | fixed |
| CR8 | Correctness | P2 | `routines/list.rs:171,222,262` | overlapping row actions can leave the list stale (shared config-list pattern) | tech debt | TD-145 (first written as TD-143; `main` took that ID meanwhile, renumbered in the rebase onto `main`) |

User decision: fix blocking + P1 (standing instruction); CR8 to tech debt.

## PR #565, round 2 (2026-12-15)

CI: all green on `b03d0d7d`. CodeRabbit: 3 inline comments, 1 unverified additional comment.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| CR12 | Spec | P1 | `df-db/src/routines/fire.rs:136` | a later failing firing in `fire_due` drops the events of firings already committed | fix-now | fixed |
| CR13 | Standards | P1 | `df-e2e/tests/routines.rs:30` | a failing test leaves the enabled routine behind (E2E_KEEP: it keeps firing) | fix-now | fixed |
| CR14 | Correctness | P1 | `routines/form.rs:73,89,105` | prompt, schedule and timezone controls not described by their field error | fix-now | fixed |
| CR15 | Standards | P1 | `df-e2e/tests/routines.rs:42` | teardown boundary from the runner clock, the task's `created_at` from the DB clock | fix-now | fixed |

## PR #565, round 3 (2026-12-15)

CI: bazel `//crates/df-db:df_db_test` TIMEOUT at 300 s (all routines tests passed; job re-run). CodeRabbit: 5 inline comments.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| CR16 | Standards | P1 | `df-e2e/tests/routines.rs:42` | a scheduled firing before the teardown record leaves its task untracked | fix-now | fixed |
| CR17 | Spec | P1 | `specs/configuration-management` | "Configuration forms as modals" lost the persona settings-page flow | fix-now | fixed |
| CR18 | Spec | P1 | `specs/routines` | spring-forward gap behavior unstated | fix-now | fixed |
| CR19 | Spec | P1 | `specs/routines` | Run now audit described with before/after values; it records the outcome | fix-now | fixed |
| CR20 | Spec | P1 | `specs/task-ui` | "creator and parent follow the branch" dropped | fix-now | fixed |

Main specs and the archived deltas both corrected.

## Round 1 decision

User decision: fix blocking + P1, and from now on always fix blocking + P1 each round until done, then open the PR and iterate on its reviews and CI until green. Pre-existing 6.3 failures (factory-agent Bazel test on macOS, RUSTSEC-2026-0675 on `ecdsa` from `main`) are recorded here, not in the task text.
