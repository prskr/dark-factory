# Review log: test-waits-on-conditions

- BASE: 683fa04c49b3b74a53e518f3b82ee5474b9180e5
- Store: none
- Status: done (`policy_loop_live`, live cluster, `#[ignore]`, not run: compiles only)
- Tech debt created: none. Backlog: DF-107 (existing, referenced in proposal).

## Round 1 (2026-11-30)

- Implementer: 8d750ab1, tasks 14/14 (3.1 ticked but `policy_loop_live` not run: no dev cluster), checks fmt/clippy/machete ok, nextest 3046 passed over 8 crates, docs-build ok, 50x loops ok for 1.2, 1.3, 2.1, 2.2, 2.3, 2.4 (no CPU load: no `stress-ng`); not looped: 4.1, 4.2; negative checks of 2.1 and 4.2 not run. Container tests ran (DOCKER_HOST=unix:///var/run/docker.sock); skipped: `policy_loop_live` (live cluster).
- Reviewed range: 683fa04c...8d750ab1
- Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/factory-agent/src/tests/runner.rs:492` | Cancel sent after `PhaseChanged(Running)`, which `runner.rs:1052` sends before `pre_turn_end`; the run can end via the pre-turn cancel check without a turn, test still passes | fix-now: cancel after the first `TranscriptEvent` of the turn | fixed (496854ab) |
| S1, S2 | Standards | P1 | `crates/factory-agent/src/tests/connection.rs:782,1251` | refuse/baseline/drop/wait sequence duplicated; tests read `connection_count` directly | fix-now: one `MockControlPlane` method | fixed (496854ab) |
| S3 | Standards | P1 | `crates/df-k8s/src/reconcile/tests.rs:282` | clear-egress patch duplicated | fix-now: helper used twice | fixed (496854ab) |
| S4 | Standards | P1 | `crates/factory-agent/src/test_harness.rs:427` | redundant `yield_now` before `sleep` | fix-now | fixed (496854ab) |
| P2 | Spec | P1 | `crates/factory-agent/src/test_harness.rs:416` | `wait_for_connection_attempts` has a fixed 10 s timeout, task 1.1 names a parameter | fix-now: reword task 1.1 | fixed (496854ab) |
| P4 | Spec | P1 | `crates/fake-acp-agent/src/tests.rs:1109` | waits for any session update, not "Starting long task..." | fix-now: assert the text | fixed (496854ab) |
| P5 | Spec | P1 | `openspec/changes/test-waits-on-conditions/proposal.md:58` | backlog row "Shared accept loop with backoff" not referenced by key; exists as DF-107 | fix-now: write DF-107 into proposal | fixed (496854ab) |
| S5 | Standards | P3 | `crates/factory-agent/src/tests/runner.rs:576` | long `df_proto` paths | - | cosmetic |
| P3 | Spec | P3 | `crates/factory-agent/src/test_harness.rs:445` | unit test uses a raw client, not the runtime's reconnect loop; runtime path covered in `connection.rs` | - | cosmetic |

Note: task 3.1 ticked, `policy_loop_live` not run (no dev cluster).

User decision: Fix blocking + P1

## Round 2 (2026-11-30)

- Implementer: 496854ab (fix round 1), tasks 14/14, checks fmt/clippy/machete/openspec validate ok, nextest factory-agent, fake-acp-agent, df-k8s 506 passed; 50x loops ok for both outage tests, the cancel test and the hang-until-cancelled test. No container-backed code changed; `policy_loop_live` still not run. The run detail cannot distinguish pre-turn from in-turn cancel (same text in both paths); the turn-start event wait is the guard.
- Reviewed range: 8d750ab1...496854ab
- Security: 0 findings. Standards: 0 new; all round-1 items confirmed fixed. Spec: all round-1 items confirmed fixed; traced that `TurnStarted` is the first `TranscriptEvent` in the cancel scenario.

Round-1 rows P1, S1, S2, S3, S4, P2, P4, P5: fixed (496854ab).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 | Spec | P1 | `openspec/changes/test-waits-on-conditions/tasks.md:14` | task 2.2 still names `PhaseChanged(Running)` as a valid signal; contradicts the fix | fix-now: reword | fixed (5c3722bf) |
| R2-P2 | Spec, Standards | P1 | `crates/factory-agent/src/tests/runner.rs:498` | matches any `TranscriptEvent`; pre-turn notices are also transcript events, a future scenario default could silently fall back to a pre-turn cancel | fix-now: match `TurnStarted` | fixed (5c3722bf) |

User decision: Fix blocking + P1

## Round 3 (2026-11-30)

- Implementer: 5c3722bf (fix round 2), tasks 14/14, checks fmt/clippy/openspec validate ok, nextest factory-agent 326 passed, cancel test 50x ok.
- Reviewed range: 496854ab...5c3722bf, 11 lines, test code and `tasks.md`: checked by the orchestrator. Security: not run (test and docs only).

## Finish (2026-11-30)

- Container tests: ran in round 1 (DOCKER_HOST=unix:///var/run/docker.sock). Not run: `policy_loop_live` (needs a dev cluster).
- Bazel build: skipped, no `Cargo.toml`/`Cargo.lock` change.
- `just docs-build`: ok. Docs pages changed: none.
- Tech debt: no P2 findings; TD-5, TD-50, TD-101 removed by the change.
