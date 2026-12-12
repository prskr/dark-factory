# Review log: read-only-workspace-emptydir

- BASE: 7ed213d529694a7f494db6a0ec5c692b46c7fdcd
- Store: none
- Status: done

## Round 1 (2026-12-11)

- Implementer: b2a2621f, tasks 30/31 (1.1 open: no harness images or model credentials in the sandbox), checks all green (fmt, clippy, machete, file length, tech-debt, openspec validate, cargo deny, helm, docs-build, Bazel musl build), container tests ran (cargo per crate, full e2e-local; skipped `denied_host_is_requested…` (no pypi access); Bazel tests of container crates not run)
- 1.1 user decision: switch compression to the `zstd` crate now (developer sessions measured up to 35 % of 8 MiB). The manual `session/load` check stays open.
- Fix: ac38fda1 compress session state with zstd (factory-agent tests, deny, machete, clippy, Bazel musl build green; other crates and e2e not rerun)
- Reviewed range: 7ed213d5...ac38fda1
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| T1.1 | Spec | Blocking | `tasks.md` 1.1 | Manual `session/load` check against real Claude Code/OpenCode images open | user verifies | fixed (user, 2026-12-12: see Task 1.1 below) |
| P1 | Spec | Blocking | `crates/factory-agent/src/connection.rs:151` | Scenario "Reconnect in the same pod" (repeated `Assign` dropped, nothing unpacked) has no test | fix-now | fixed (12b7dcdf) |
| P2 | Spec | Blocking | `crates/df-orchestrator/src/retention/tests.rs:97` | Scenario "Archived chat": no lifecycle event not asserted; old test `a_chat_archived_recently_keeps_its_volume…` now vacuous | fix-now | fixed (12b7dcdf), see R2-P4 |
| P3 | Spec | Blocking | e2e / df-orchestrator | Scenarios "`/data` of the new pod is empty", "notes.md doesn't exist in the new run", "chat run torn down: no `volume.destroyed`" have no direct test | fix-now | fixed (12b7dcdf), see R2-P3 |
| S4 | Standards | P1 | `crates/factory-agent/src/runner/session_files.rs:76` | `JoinError` of pack silently becomes empty archive → stored state deleted without log/notice | fix-now | fixed (12b7dcdf), presence choice reopened as R2-P1 |
| S1 | Standards | P1 | `crates/factory-agent/src/tests/stop_harness.rs:27` | Unbounded sleep poll loop in test | fix-now | fixed (12b7dcdf) |
| S2 | Standards | P1 | `crates/df-e2e/src/kube.rs:13` | `kubectl` call without timeout (e2e skill) | fix-now | fixed (12b7dcdf) |
| S5 | Standards | P1 | `crates/factory-agent/src/connection.rs:96` | 16 MiB message limit duplicated; test doesn't assert session limit < message limit | fix-now | fixed (12b7dcdf) |
| S6 | Standards | P1 | `crates/df-db/src/requests/tests.rs:189` | New `seed_project_and_persona` duplicates existing helper | fix-now | fixed (12b7dcdf) |
| S7 | Standards | P1 | `persona_model.rs:2`, `command_filter.rs:1` | Test comments reference deleted TD-141/TD-6 | fix-now | fixed (12b7dcdf) |
| S8 | Standards | P1 | 4 docs pages | Lines over ~100 chars after insertions | fix-now | open (rewrap incomplete, see R2-S1) |
| S9 | Standards | P1 | `session.rs:383`, `chats.md:194` | Glossary _Avoid_ words "conversation", "session" for chat | fix-now | fixed (12b7dcdf) |
| S11 | Standards | P1 | `crates/df-core/src/config/tests.rs:1040` | Test name doesn't cover keep-alive assertion | fix-now | fixed (12b7dcdf) |
| S12 | Standards | P1 | `config.rs`, `values.yaml` | New duplicated defaults not added to TD-34 | fix-now | fixed (12b7dcdf) |
| S13 | Standards | P1 | `TD-55.md`, `TD-87.md` | Entries don't name moved `runner/turns.rs` | fix-now | fixed (12b7dcdf) |
| P4 | Spec | P1 | `specs/run-orchestration/spec.md`, design D7 | Stale-state wording should say "earlier than the asking run" | fix-now | fixed (12b7dcdf) |
| P5 | Spec | P1 | `proposal.md:78`, `tasks.md` 7.1/7.4 | Still name ruzstd for compression | fix-now | fixed (12b7dcdf), grammar slip in R2-P5 |
| S3 | Standards | P3 | `crates/df-e2e/src/kube.rs` | kubectl shape duplicated, namespace hard-coded | | cosmetic |
| S10 | Standards | P3 → P1 | `restore.rs:70` | `(Vec<OsString>, bool)` bool = is-dir | fix-now (user) | fixed (12b7dcdf) |
| S14 | Standards | P3 | various | TD-9/68/119/20/99/127/138 files touched mechanically | | cosmetic |
| P6 | Spec | Rejected | `assign.rs:475` | Missing-provider branch untested | | rejected (FK `ON DELETE RESTRICT` + NOT NULL makes it unreachable outside a race) |

User decision: fix blocking (P1–P3) + all P1 + S10 (moved from P3 to fix-now). T1.1 stays with the user.

## Round 2 (2026-12-11)

- Implementer: 12b7dcdf, tasks 30/31, checks green (cargo tests of all touched crates 2813 + df-web 1505, full e2e-local 125 ok, clippy, machete, file length, tech-debt, openspec validate, docs-build); Bazel build not rerun; container tests ran, none skipped
- Reviewed range: ac38fda1...12b7dcdf
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 (+R2-P2, R2-S3) | Spec, Standards | Blocking | `crates/factory-agent/src/runner/session_files.rs:282`, `crates/factory-agent/docs/configuration.md:240-253`, `session_state.rs:25` | Packing panic leaves `RunReport.session_state` unset; acp-harness "Session state report without an archive" and D5 ("failed" → set, empty) require an empty archive. Unset gains nothing: D7 already stops delivering the kept row. Notice docs don't cover the case | | open |
| S8 / R2-S1 | Standards | Blocking | `crates/df-agent-channel/docs/configuration.md:256`, `docs/content/architecture/agent-runs.md:89` | Approved rewrap incomplete: 137 and 153 char lines | | open |
| R2-P3 | Spec | Blocking | `crates/fake-acp-agent/scripts/chat.yaml:43` | Run 1 writes `notes.md` with a `shell` step that ignores failures; nothing checks the file existed, so the run-2 absence check can pass vacuously | | open |
| R2-S4 | Standards | P1 | `crates/df-e2e/tests/chat_session.rs:60` | `expect_text("notes:no", RUN_TIMEOUT)` after the text already arrived; use `UI_TIMEOUT` | | open |
| R2-P4 | Spec | P1 | `crates/df-orchestrator/src/retention/tests.rs:167` | Assert `events.is_empty()` instead of only no `volume.destroyed` | | open |
| R2-S2 | Standards | P1 | `docs/content/using/chats.md:195` | 101 char line | | open |
| R2-S5 | Standards | P1 | `crates/df-agent-channel/src/server.rs:25` | `pub use` of `MAX_MESSAGE_BYTES` with a duplicated doc; make it a private `use` | | open |
| R2-S6 | Standards | P1 | `docs/tech-debt/TD-34.md:13` | "both values" no longer says which | | open |
| R2-P5 | Spec | P1 | `proposal.md:78` | Missing "and" between `tar` and the `zstd` crate | | open |

User decision: fix blocking + P1 (all 9 items).

All round 2 rows: fixed (3d7c85a6), confirmed in round 3. S8: fixed (3d7c85a6).

## Round 3 (2026-12-11)

- Implementer: 3d7c85a6, tasks 30/31, checks green (cargo tests factory-agent, df-orchestrator, df-agent-channel, fake-acp-agent 1152; full e2e-local 125 ok; clippy, machete, file length, tech-debt, openspec validate, docs-build); Bazel build not rerun; no container tests skipped
- Reviewed range: 12b7dcdf...3d7c85a6
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-P1 | Spec | P1 | `crates/factory-agent/docs/configuration.md:254`, `crates/factory-agent/src/session_state.rs:25` | Causes listed for `harness.session_state_skipped` omit a compression error (`pack.rs:104-107`) | | open |
| R3-S1 | Standards | P3 | `crates/factory-agent/src/runner/session_files.rs:120-121` | Redundant second assertion in the panic test | fix-now (user) | fixed (99651209) |

User decision: fix R3-P1 + R3-S1, then finish.

- Fix: 99651209 (factory-agent tests 371 ok, clippy, docs-build); checked by the orchestrator (range 3d7c85a6...99651209: two doc lines, one test assertion, as asked). R3-P1: fixed (99651209).

## Finish (2026-12-12)

- Container tests: ran in every round with `unix:///var/run/docker.sock` (cargo per crate, full `just e2e-local`). Skipped: e2e `denied_host_is_requested…` (no pypi access), Bazel tests of the container-backed crates (cargo covers them).
- Bazel build `--lockfile_mode=error //crates/... //plugins/...`: passed (at 3d7c85a6; round 3 changed only docs and a test assertion).
- `just docs-build`: passed. Pages changed: `crates/df-agent-channel/docs/configuration.md`, `crates/factory-agent/docs/{claude-acp,configuration}.md`, `deploy/helm/dark-factory/README.md`, `docs/content/architecture/{_index,agent-runs}.md`, `docs/content/integrations/lifecycle-events.md`, `docs/content/operations/{backup,sandbox-nodes-and-resources,troubleshooting,upgrades}.md`, `docs/content/security/{git-proxy,sandbox}.md`, `docs/content/using/{chats,opencode}.md`.
- Tech debt created: none (no P2 findings). TD-3, TD-6, TD-141 deleted by the change; TD-34, TD-55, TD-87 updated.
- Backlog: none now; the proposal proposes its follow-up task at archive. The user updates the read-only review subtask follow-up independently.
- Status: stopped. Open blocking: T1.1 (manual `session/load` check against the real Claude Code and OpenCode images; files read below `~/.claude`; auto-memory location). Cosmetic: S3, S14.

## Task 1.1 (2026-12-12)

- The user ran it on a dev cluster with the Kata sandbox runtime and `runs.chatKeepAliveSeconds: 60`. Claude Code and OpenCode chats resumed in new pods from the snapshot: the codeword from an earlier turn was recalled, there was no `context_compacted` or `harness.session_*` notice, and the sandbox pod logs showed no errors. `HarnessProfile.session_state` is unchanged.
- Not verified, because Kata allows no `kubectl exec`: the files written below `HOME`, the auto-memory location, and the adapters' `session/load` for an id whose files are missing. D7 never calls `session/load` without a snapshot, and the docs claim nothing about that case.
- Status: done. Tasks 31/31. Cosmetic: S3, S14.
