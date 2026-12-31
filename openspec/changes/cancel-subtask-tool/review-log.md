# Review log: cancel-subtask-tool

- BASE: 011b2e679dab21063605ca5acc8b5228ac942fe3
- Store: none
- Implementer: subagent
- Status: done
- Container socket: DOCKER_HOST=unix:///run/podman/podman.sock
- Tech debt created: none

## Implementation

| Section | Commit | Tasks | Container tests |
|---------|--------|-------|-----------------|
| 1+2 | d7f62d13 | 4/11 | ran (podman) |
| 3 | c181f1af | 7/11 | ran (podman) |
| 4+5 | 5938d134 | 11/11 | ran (podman) |

## Round 1 (2026-12-31)

- Implementer: HEAD_1 = 5938d134, tasks 11/11, checks fmt/clippy/machete/nextest (4569 passed)/docs-build/openspec validate ok, container tests ran
- Reviewed range: 011b2e67...5938d134
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | P1 | `crates/df-core/src/run_transition.rs:81`, `crates/df-agent-channel/docs/configuration.md:269` | A cancel by the parent's agent sends `Cancel("run stopped by a board member")` to the subtask's runtime; docs repeat the false text | neutral text ("run stopped"), docs follow | fixed (4b7acb4e) |
| P2 | Spec | P1 | `docs/adr/0034-…md:3`, `docs/adr/0043-…md:3` | ADR markers still say `cancel-subtask-tool` "not built yet" | mark "(built)" | fixed (4b7acb4e) |
| P3 | Spec | P1 | `openspec/changes/cancel-subtask-tool/specs/task-delegation/spec.md` | Main spec "Parent wakes when a child ends" says every cancel wakes the parent; contradicts the ADDED requirement after archive | MODIFIED "Parent wakes when a child ends" with the exception | fixed (4b7acb4e, 9f40fc23) |
| P6 | Spec | P1 | `docs/content/using/tasks.md:343` | "woken as for any cancel" no longer true | "the task's parent is woken" | fixed (4b7acb4e) |
| S2 | Standards | P1 | `crates/df-db/src/tasks/cancel.rs:65`, `crates/df-core/src/task_transition.rs:928` | "parent woken?" decided twice from the variant; dead `InvalidData("cancel without result")` path | one `CancelledBy` method used by both; remove the dead path | fixed (4b7acb4e) |
| S3 | Standards | P1 | `cancel_tree.rs:354`, `cancel_tests.rs:156`, `docs/content/using/delegation.md:206` | Glossary _Avoid_ word "ended task" in test names and docs | "closed" | fixed (4b7acb4e, 9f40fc23) |
| S4 | Standards | P1 | `configuration.md:294`, `delegation.md:281,:326` | Edited prose not wrapped at ~100 chars | rewrap | fixed (4b7acb4e, 9f40fc23) |
| S1 | Standards | P3 | `crates/df-agent-channel/src/tools/delegation/cancel_tests.rs` | Handler tests repeat df-db rule cases (masking, not-own, closed) | tasks.md 3.2 asked for these through the tool call | cosmetic |
| P4 | Spec | P3 | `crates/df-agent-channel/src/assign/tests.rs:143` | "Offered to every kind of run" checked via `ToolSet.offers`, not `Assign.tools` | accept: same `refusal` rule builds both | cosmetic |
| P5 | Spec | P3 | `docs/content/using/tasks.md:229` | Row also mentions closing with a Done parent (from another change) | keep, correct | cosmetic |

User decision: Fix blocking + P1 (P1, P2, P3, P6, S2, S3, S4). Out of scope, not tracked here: stale "not built yet" markers of `subtask-closing-and-deadlocks` in ADR-0034/0041/0052. Standing instruction from the user from here on: take the recommended option at every gate, continue until ready and open the PR.

## Round 2 (2026-12-31)

- Implementer: HEAD_2 = 4b7acb4e (fix round 1), checks fmt/clippy/machete/nextest (4569 passed)/docs-build/openspec validate ok, container tests ran
- Reviewed range: 5938d134...4b7acb4e
- Security: 0 findings
- Round 1 rows: P1, P2, P6, S2, S3 fixed (4b7acb4e); P3 and S4 partial, see R2 rows

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S2 / R2-P1 | Standards, Spec | Blocking | `openspec/changes/cancel-subtask-tool/specs/task-delegation/spec.md:6` | MODIFIED "Parent wakes when a child ends" drops "authored by the system principal", "(a read-only subtask)" and "for a stall see" from the main text | keep every clause; text verified at 492 chars | fixed (9f40fc23) |
| R2-S1 / R2-P2 | Standards, Spec | P1 | `docs/content/using/delegation.md:282,327` | Rewrap moved the overflow (124 and 107 chars) | reflow both paragraphs | fixed (9f40fc23) |
| R2-S3 | Standards | P1 | `crates/df-agent-channel/src/tools/delegation/cancel_tests.rs:154` | Comment still says "an ended one" | "a closed one" | fixed (9f40fc23) |
| R2-S4 | Standards | P1 | `crates/df-db/src/tasks/cancel.rs:19-21` | `.map(drop)` hides that the board path discards the result | `?; Ok(())` | fixed (9f40fc23) |
| R2-P3 | Spec | Rejected | `crates/df-db/src/tasks/cancel.rs:18` | Ledger said "one extra SELECT"; it is four reads of locked rows, behavior unchanged | ledger corrected, no code change | rejected (no defect) |

User decision: Fix blocking + P1 (standing instruction).

## Round 3 (2026-12-31)

- Implementer: HEAD_3 = 9f40fc23 (fix round 2), checks fmt/clippy ok, `cancel` tests of df-db and df-agent-channel 99 passed (podman), openspec validate --strict ok, docs-build ok
- Reviewed range: 4b7acb4e...9f40fc23, checked by the orchestrator: 17 changed lines, each matching one fix-list item (spec text as specified, a test comment, a two-line `?; Ok(())`, a docs reflow; remaining lines over 100 characters in the edited paragraphs are an example message in a code block). No new findings.

## Finish

- Container tests: all ran (podman), none skipped.
- Bazel build: not needed, no `Cargo.toml` or `Cargo.lock` changed.
- Docs: `just docs-build` ok. Pages changed: `docs/content/using/delegation.md`, `docs/content/using/tasks.md`, `docs/content/using/chats.md`, `docs/content/architecture/agent-runs.md`, `crates/df-agent-channel/docs/configuration.md`, `crates/df-core/docs/task-transitions.md`, `crates/df-core/docs/run-transitions.md`.
- Deferred work: none new. DF-110 stays open (proposal, "Out of Scope"; the workflow follow-up in `tasks.md` handles it at archive); DF-29 decides a permission.
