# Review log: wake-parent-on-stopped-subtask

- BASE: ca8ad981d323b413374ed1535e6bd5cd01aecb93
- Store: none
- Implementer: vibe
- Status: done

## Implementation (2026-12-27)

Runs (vibe, one per part):

| Part | Tasks | Commit | Report |
|------|-------|--------|--------|
| A | 1.1, 2.1, 2.2 | a034d477 | DONE, df-core+df-db 1989 passed, container tests ran |
| B | 3.1, 3.2 | ff5183a0 | DONE, df-db+df-agent-channel 1859 passed, `.sqlx` regenerated, container tests ran |
| C | 3.3, 3.4 | 70c085e7 | DONE, 3013 passed / 1 skipped, TD-158 deleted, container tests ran |
| D | 4.1, 4.3 | 8b1c4638 | DONE, df-core+df-agent-channel 1317 passed; note: `openspec/specs/factory-tools/spec.md` pins the old `complete_task` sentence, no delta |
| E | 4.2, 5.1 | d64b9e76 | BLOCKED on 4.2 (e2e `runs.keepAliveSeconds: 0`, no same run); user chose "assert the chain"; then DONE, 2736 passed / 178 skipped; e2e test ran green in a filtered slice; full `just e2e-local` not run (300 s command cap) |

## Round 1 (2026-12-27)

- Implementer: d64b9e76, tasks 11/11, checks fmt/clippy/machete/nextest ok, container tests ran; full e2e suite open
- Reviewed range: ca8ad981...d64b9e76
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `openspec/specs/factory-tools/spec.md:65` | main spec pins old `complete_task` sentence; no delta for D5 | fix-now | open |
| P2 | Spec | Blocking | `crates/df-core/src/task_transition.rs:842,926` | count reset on Done/cancel untested | fix-now | open |
| P3 | Spec | Blocking | `crates/df-db/src/tasks/tests/stall.rs:239` | same-run continuation not asserted | fix-now | open |
| P6 | Spec | Blocking | `docs/content/using/tasks.md:87` | "Subtask stalled" missing from system author names | fix-now | open |
| P4 | Spec | P1 | `crates/df-db/src/task_events.rs:600` | mixed-author turn, `request.decided`, `webhook` untested against rows | fix-now | open |
| P5 | Spec | P1 | `crates/df-orchestrator/src/webhooks.rs:117` | webhook merge retry not in Impact, untested | fix-now | open |
| S5 | Standards | P1 | `tasks.rs:1337`, `tree.rs:316`, `merge.rs:153`, `webhooks.rs:120` | retry loop copied 4×, no limit | fix-now | open |
| S2 | Standards | P1 | `stall_tests.rs:102-209` | not table-driven | fix-now | open |
| S3 | Standards | P1 | `df-db stall.rs:577,790,857`; `session/stall_tests.rs:79,107` | rule re-tested across layers | fix-now | open |
| S7 | Standards | P1 | several | comments cite deleted TD-158 | fix-now | open |
| S9 | Standards | P1 | `session/tests.rs:1175` | TD-68 not named in proposal | fix-now | open |
| P7+S8 | Spec, Standards | P1 | `fake-acp-agent/scripts/delegation.yaml:12` | comment says "run that is still open" | fix-now | open |
| P8 | Spec | P1 | `proposal.md`, ADR-0043:3 | stale "not built" lines | fix-now | open |
| S4 | Standards | P3 | `stall_tests.rs:76` | `agent_just_stops` names scenario | fix-now (user) | open |
| S1 | Standards | P3 | tool descriptions, message text | "stops"/"child" glossary _Avoid_ words; texts follow design D4/D5 | none | cosmetic |
| S6 | Standards | P3 | `task_events.rs:415,588` | two newest-`turn_ended` lookups | none | cosmetic |
| P9 | Spec | P3 | skill/playbook | no test reads the sentences; they match | none | cosmetic |

User decision: fix Blocking + P1 + S4.

Full e2e (orchestrator, at d64b9e76): 2 failed, `sidecars::sidecar_direct_connection_blocked`, `sidecars::sidecar_port_closed_to_other_pods` (timed out waiting for `direct=blocked` / `peer=blocked`; tasks without a parent, no network code in the diff; suspected environment). New delegation e2e test passed.

## Round 2 (2026-12-27)

- Implementer (fix round 1): 1e968de5, all 14 items fixed (fa67152a … 1e968de5), 3138 passed / 179 skipped, container tests ran
- Reviewed range: d64b9e76...1e968de5
- Round 1 rows: P1, P2, P3, P6, P4, P5, S5, S2, S3, S4, S7, S9, P7+S8, P8 → fixed (fa67152a…1e968de5), confirmed by Spec and Standards; S3 with the gap R2-P1
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 | Spec | Blocking (regression) | `session/stall_tests.rs:77` | Done-parent metric case dropped by the S3 fold | fix-now | open |
| R2-P2 | Spec | Blocking | `design.md` D1 "Locks" | retry limit (3, `SubtreeRetriesExhausted`) not in design | fix-now | open |
| R2-S1 | Standards | Blocking (nit) | `docs/content/using/tasks.md:88` | line of 121 chars | fix-now | open |
| R2-S2 | Standards | Blocking (minor) | `merge.rs:62-80`, `tasks.rs:1354`, `webhooks.rs:117` | retry explanation copied 5× | fix-now | open |

User decision: fix all 4.

Full e2e (orchestrator, at 1e968de5): stopped at `flow::follow_up_resumes_the_session_and_completing_marks_the_pr_ready` (3 runs instead of 2: the review webhook arrived after run 2 completed and started run 3; task without a parent; suspected pre-existing race). Later test binaries did not run.

Round 2 rows: R2-P1 → fixed (3187aaa0), R2-P2 → fixed (7b516a08), R2-S1 → fixed (4876f4c6), R2-S2 → fixed (29dd91d1).

## Round 3 (2026-12-27)

- Implementer (fix round 2): 29dd91d1, all 4 items fixed, df-agent-channel+df-db+df-orchestrator 2275 passed / 1 skipped, container tests ran
- Reviewed range: 1e968de5...29dd91d1
- Standards: 0 findings, all R2 rows confirmed. Spec: 0 findings, all R2 rows confirmed, 31/31 scenarios mapped.
- Security: not run (production changes are comments only; rest is test, docs and design)

No finding open.

## Finish (2026-12-27)

- Container tests: all ran (implementer reports, DOCKER_HOST `unix:///var/run/docker.sock`).
- Full e2e at 29dd91d1 (orchestrator, `just e2e-local`): every test binary passes except `sidecars::sidecar_direct_connection_blocked` and `sidecars::sidecar_port_closed_to_other_pods`. Both fail the same way on BASE ca8ad981 (NetworkPolicy not enforced in this sandbox's kind cluster): pre-existing, environment, not caused by this change. One-off failures seen once each and passing on rerun: `flow::follow_up_resumes_the_session_and_completing_marks_the_pr_ready`, `questions::a_text_answer_previews_as_markdown_without_the_editor_bundle`.
- Bazel build: not needed (no `Cargo.toml` / `Cargo.lock` change).
- Docs: `just docs-build` ok. Pages changed: `docs/content/using/delegation.md`, `docs/content/using/tasks.md`, `docs/content/observability/telemetry.md`, `crates/df-agent-channel/docs/configuration.md`, `crates/df-core/docs/task-transitions.md`.
- Tech debt: none created (no P2 finding). TD-158 deleted by task 3.3.
- Deferred work: none new (DF-110 already tracks the tool to close subtasks).
