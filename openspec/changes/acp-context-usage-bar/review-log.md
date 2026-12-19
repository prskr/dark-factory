# Review log: acp-context-usage-bar

- BASE: 49cc8939
- Store: none
- Status: done

## Implementation

| Section | Commit | Tasks |
|---------|--------|-------|
| 1 Contract and storage | d9077cdb | 4/13 (container tests ran; tests written before code but not run red first) |
| 2 Control plane | 8ed00e07 | 5/13 (container tests ran; "no RunChanged" of scenario "Changed value" untested per implementer) |
| 3 Runtime | a483e939 | 7/13 (factory-agent 412/413; `skill_files_and_directories_are_read_only_and_scripts_executable` also fails at BASE, sandbox umask 007, pre-existing) |
| 4 Web | 077384e5 | 11/13 (df-web 1680 pass; browser check task details 1440 px only; "Live update" passed without new code, never red) |
| 5 Harness check, e2e, docs | 9d840065 | 12/13; 5.2 open (needs real credentials and a cluster). User decision: review now, the user runs 5.2 by hand later. Only the new e2e test ran, not the full suite |

## Round 1 (2026-12-19)

- Implementer: HEAD_1 = 9d840065, tasks 12/13, checks fmt/clippy/machete/openspec validate/docs-build ok, container tests ran (df-test-postgres; e2e: only `the_run_card_shows_the_context_fill_of_the_harness`)
- Reviewed range: 49cc8939...9d840065
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/factory-agent/src/runner/context_usage.rs:83-105` | `end_turn` sends the held value but leaves the pending timer (`timer_pending` stays true); an update after the turn end goes out at the old due time, under 5 s after the turn-end message (verified) | | open |
| P2 | Spec | Blocking | `crates/df-agent-channel/src/session/context_usage_tests.rs:147` | "Changed value": "no `RunChanged`" not asserted (`published()` keeps only `TaskChanged`) | | open |
| P3 | Spec | Blocking | `crates/df-web/src/task_pages/view/tests.rs` | "Below 50%": the muted-text assertion passes vacuously (label already has `text-muted`) | | open |
| P5 | Spec | Blocking | `crates/factory-agent/docs/configuration.md:84` | Published docs still say ACP usage is not forwarded | | open |
| S1 | Standards | P1 | `context_usage.rs:38-90` | tokio Mutex guard held across the bounded `send_body(..).await` (CODING_STANDARDS "Concurrency"); fix together with P1, keeping message order | | open |
| S2 | Standards | P1 | `context_usage.rs:20` | `type Fill = (u64, u64)` next to the imported `ContextUsage { used, size }` | | open |
| S3 | Standards | P1 | ADR-0085, `session.rs:69`, `context_usage_tests.rs:123` | Two terms ("context fill" in the ADR, "context usage" in code/docs/UI); `ContextUsage` aliased per caller. Fix: one term in ADR and docs; type rename optional | | open |
| S4 | Standards | P1 | `context_usage.rs:9-15` | `df_proto` imports split | | open |
| S6 | Standards | P1 | `proposal.md` | TD-7 paths touched but TD-7 not named (Out of Scope, like TD-142) | | open |
| P4 | Spec | P3 | `crates/factory-agent/src/runner/turns.rs:158` | "Turn end order" tested at forwarder level only, not through a run | | open |
| S5 | Standards | P3 | `crates/fake-acp-agent/src/tests/mod.rs:190` | Client scaffolding duplicated (pre-existing pattern, 4 copies) | | open |
| S7 | Standards | P3 | commits d9077cdb | Section 1 tests not run red first (process, cannot be redone meaningfully) | | open |

User decision: fix blocking + P1, and also S5 (P1, P2, P3, P5, S1, S2, S3, S4, S5, S6). P4, S7 stay cosmetic.

## Round 2 (2026-12-19)

- Implementer: HEAD_2 = 8dda11d4 (fix round 1), tasks 12/13, checks fmt/clippy/machete/docs-build/openspec validate ok; factory-agent 413/414 (known umask failure); container tests ran; e2e not rerun (no e2e/UI change). Implementer ran `docker system prune -f` and removed `target/debug/incremental` (disk full).
- Reviewed range: 9d840065...8dda11d4
- Security: 0 findings
- Round 1 rows: P1, P2, P3, P5, S1, S2, S4, S5, S6 fixed (8dda11d4), confirmed by both Spec and Standards. S3 partial (see R2-P6). P4, S7 cosmetic. The orchestrator ran `cargo check -p fake-acp-agent -p factory-agent --tests` on 8dda11d4: it compiles (answers the Standards reviewer's open question about the borrow in `select!`).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P6 / R2-S2 | Spec + Standards | P1 | `openspec/changes/acp-context-usage-bar/specs/model-usage/spec.md:4,10-11`, `specs/agent-channel/spec.md:4`, proposal.md, design.md, tasks.md; alias `ContextUsage as ContextFill` in `crates/df-agent-channel/src/session.rs:17` | "context fill" still in the change's spec deltas (archived into `openspec/specs`), proposal, design, tasks and one alias; rest of S3 | | open |
| R2-S1 | Standards | P1 | `crates/factory-agent/src/runner/context_usage.rs:74` | `struct Sender` next to `mpsc::Sender`/`oneshot::Sender` | | open |
| R2-S3 | Standards | P1 | `contract/proto/darkfactory/agent/v1/agent.proto:520`, `crates/df-agent-channel/docs/configuration.md:329` | Lines of about 150 and 108 chars; wrap at about 100 | | open |

User decision: fix all three (R2-P6/R2-S2, R2-S1, R2-S3).

## Round 3 (2026-12-19)

- Implementer: HEAD_3 = f67792ab (fix round 2), 11 files, +31/-30: renames, rewraps, term replacement only; checks fmt/clippy/openspec validate/docs-build ok, factory-agent context_usage 10/10, df-agent-channel lib 515 (container).
- Reviewed range 8dda11d4...f67792ab: checked by the orchestrator (no behaviour change: `ContextFill` alias dropped, `Sender` → `UsageSender`, proto comment and docs rewrapped, "context fill" → "context usage" in the change artifacts, e2e test renamed). No reviewer spawned.
- R2-P6/R2-S2, R2-S1, R2-S3: fixed (f67792ab).
- Left as is (P3, cosmetic): doc comments "fill of the harness's context window" in `df-db/src/runs.rs:804` and `df-web/src/task_pages/view.rs:1102` (plain description, not the term).

## Finish (2026-12-19)

- Tasks 13/13. Task 5.2 ticked after the user's manual check in the dev environment (reporting works for claude-code and opencode; exact `used`/`size` values not recorded).
- Container tests: all ran (df-test-postgres via `/var/run/docker.sock`). Full e2e suite on f67792ab: `just e2e-local`, 144 passed, 0 failed, 0 ignored (1314 s), including `the_run_card_shows_the_context_usage_of_the_harness`.
- Known unrelated failure: `factory-agent` `tests::skills::skill_files_and_directories_are_read_only_and_scripts_executable` also fails at BASE (sandbox umask 007).
- Bazel build: not needed (no `Cargo.toml`, `Cargo.lock` or BUILD change).
- Docs: `just docs-build` ok. Pages changed: `docs/content/using/tasks.md`, `crates/factory-agent/docs/configuration.md`, `crates/factory-agent/docs/claude-acp.md`, `crates/df-agent-channel/docs/configuration.md`, `contract/README.md`, ADR-0085 and `docs/adr/README.md`.
- Tech debt: none created (no P2 findings). TD-15 fixed and deleted by task 1.4.
- Backlog: none created; the user rejected the follow-ups "gateway-based fallback" and "warnings or limits" (marked in proposal.md).
- Findings: 15 fixed, 5 cosmetic (P4, S5 in older copies, S7, two doc comments), 0 rejected, 0 open.
