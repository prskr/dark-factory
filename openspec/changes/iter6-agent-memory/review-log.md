# Review log: iter6-agent-memory

- BASE: 608a0a4a
- Store: none
- Status: done

## Round 1 (2026-12-11)

- Implementer: ef3c70af, tasks 23/25 (7.3 and 10.1 unchecked), checks: fmt, clippy, machete, file length, test names, openspec validate, docs-build, editor tsc ok; not done: clean `.sqlx/` regeneration, Bazel build/test, df-web rerun after last fix. Container tests ran (docker.sock); the user ran the full e2e suite green after cleaning disk.
- Reviewed range: 608a0a4a...ef3c70af
- Reviewers: standards (12), spec (10, coverage 48/48), security (0; nothing to verify)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| O1 | Orchestrator | Blocking | `tasks.md` 7.3, 10.1; `.sqlx/` | 7.3/10.1 unchecked; `.sqlx/` not regenerated cleanly (orphans unchecked); Bazel build (`--lockfile_mode=error`) and `bazel test //...` not run; df-web not rerun after last fix | fix-now | open |
| P1 | Spec | Blocking | `crates/df-web/editor/markdown-editor.ts:137-183` | 7.0 checked, but no editor/e2e test for source-only theme (comment muted, heading body size, no token colours, no link/image/diagram) | fix-now | open |
| P5 | Spec | Blocking | `crates/df-web/src/config_pages/memory_tab/undo.rs:51,223` | run filter view and undo do not check the run belongs to project `{key}`; undo via another project's URL reverts that run (verified) | fix-now | open |
| P2 | Spec | Blocking | `docs/content/using/chats.md:67-74` | "Chat instructions"/"Tools" bullets stale: no memory clause, no 4 new tools | fix-now | open |
| P3 | Spec | Blocking | `crates/df-core/src/memory/block.rs:76-90` | pinned 8 KiB cap checked per memory: an older smaller one is shown in full after a newer one fell back to a line (verified) | fix-now | open |
| P4 | Spec | Blocking | `crates/df-agent-channel/src/tools.rs:337-355` | rejected `remember` audit entry lacks the (masked) error text; test asserts only `is_error` | fix-now | open |
| P8 | Spec | Blocking | `crates/df-db/src/memories/undo.rs:293` | `restore` writes nothing when text already equals the old state, so the agent stays last changer and the memory stays unprotected (verified) | fix-now | open |
| P10 | Spec | Blocking | `memory_tab/undo.rs:91`, `df-db memories/undo.rs:143` | persona name in run panel and "scope full" skip reason not passed through `clean_display_name` | fix-now | open |
| S1 | Standards | P1 | tool descriptions, UI, block header/END_LINE, chat instructions, docs, e2e test name | glossary _Avoid_ "note" used for memories (also in design.md block example and the glossary definition) | fix-now | open |
| P6 | Spec | P1 | `docs/adr/0040-…md:17` | ADR amendment misses deviation 3 (no storage trait) and 4 | fix-now | open |
| P9 | Spec | P1 | `memory_tab.rs:432-439` | persona badge not in the persona's avatar colours (design decision) | fix-now | open |
| S2 | Standards | P1 | `fake-acp-agent/src/memory_script_tests.rs`, `df-db/src/memories.rs:813` | sibling test files instead of `tests/{mod.rs,…}` per CODING_STANDARDS | fix-now | open |
| S3 | Standards | P1 | `df-agent-channel/src/assign.rs:98,107` | instructions built by `.replace` on a duplicated sentence; silent no-op on rewording | fix-now | open |
| S4 | Standards | P1 | `memory_tab.rs:477`, `undo.rs:223`, `task_pages/view.rs:1043` | `ChangeLabel` → text match repeated 3× | fix-now | open |
| S5 | Standards | P1 | `df-db/src/memories/undo.rs:78,357` | re-implements `ProvenanceKind::as_str`; compares action strings instead of `ChangeAction` | fix-now | open |
| S6 | Standards | P1 | `df-db/src/memories.rs:73,155`, `memory_tab.rs:389`, `view.rs:1021` | `task_kind: Option<String>`, `scope: String`, `split('-')` instead of `TaskKind`/`MemoryScope`/`TaskKey` | fix-now | open |
| S7 | Standards | P1 | `factory-agent/src/tests/runner_idle.rs` | test name claims order it never asserts; "as before" names history | fix-now | open |
| S8 | Standards | P1 | `requests.rs:1010`, `tools.rs:397`, `transcript.rs:373`, `git/view.rs:137`, `git/checks.rs:156` | one-line wrappers/re-exports around `ContentBlock::text`, `secrets::escape`, `SecretMatch` | fix-now | open |
| S9 | Standards | P1 | `df-agent-channel/src/tools/memory.rs:20` | `MEMORY_OFF` duplicates `MemoryWriteError::MemoryOff` text | fix-now | open |
| S10 | Standards | P1 | `memory_tab.rs:157`, `undo.rs:178` | raw `run` query value echoed into `Location` without parsing to `RunId` | fix-now | open |
| S11 | Standards | P3 | `memory_tab.rs:448-459,509-517` | `row`/`change_row` repeat markup | | cosmetic |
| S12 | Standards | P3 | `runner.rs`, `tools.rs`, `assign.rs` | touched files carry TD-3/55/84/87/141 unrelated; `runner.rs` now at 1500 lines | | cosmetic |
| P7 | Spec | Rejected | `df-db/src/memories.rs:693` | pin/unpin doesn't set last changer | | rejected (pin is not a content change; spec's "protected" = pinned or human created/last changed, so an unpinned agent memory is unprotected by definition; undo skipping after a later board-member pin is the conservative side) |

User decision: Fix blocking + P1 (all 8 blocking, all 11 P1).

## Round 2 (2026-12-11)

- Implementer: cc023bd7 (fix round 1), checks: clippy, machete, file length, test names, fmt ok; cargo tests all crates pass (container-backed, docker.sock); `.sqlx/` regenerated from scratch, identical, no orphans; Bazel build `--lockfile_mode=error` ok (verified by orchestrator: EXIT 0); memory e2e tests pass; `bazel test //...` run by orchestrator.
- Reviewed range: ef3c70af...cc023bd7 (51 files, +757/-336)
- Reviewers: security 0; spec: P1–P6, P8–P10 fixed, O1 partial (P11), 2 findings; standards: S1–S10 fixed, 8 findings
- Round-1 rows P1, P2, P3, P4, P5, P6, P8, P9, P10, S1–S10: fixed (cc023bd7). O1: `.sqlx/`, Bazel build, df-web rerun fixed (cc023bd7); remainder tracked as P11.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P11 | Spec | Blocking | `tasks.md` 7.3, 10.1 | still unchecked. `bazel test //...` on cc023bd7: all 67 targets pass (59 in the full run; the 8 that failed with "No space left on device" in the shared test PG volume passed on rerun, df-web alone on a fresh container) | | open |
| S13 | Standards | Blocking | `crates/df-e2e/tests/memory_editor.rs:422` | reads editor styles once right after typing, without a waiting expectation (e2e skill "Waiting"); new code of the fix round | | open |
| P12 | Spec | P1 | `openspec/changes/iter6-agent-memory/proposal.md:18` | still says memories are "notes" (missed by S1) | | open |
| S17 | Standards | P1 | `crates/df-core/skills/dark-factory-memory/SKILL.md:17,27,47,50` (+ change `skill/` copy) | "fact" (glossary _Avoid_) for memories in the skill | | open |
| S14 | Standards | P1 | `memory_tab/form.rs:239`, `memory_tab.rs:208` | `load` returns `Option` for a bad run; dead arms with wrong "The memory" not-found text | | open |
| S15 | Standards | P1 | `memory_tab/undo.rs:257` | undo POST builds the full run view only for the project check; then built again | | open |
| S16 | Standards | P1 | `df-db/src/memories/undo.rs:37-46` | `ChangeLabel::as_str` holds UI wording in df-db | | open |
| S18 | Standards | P1 | `fake-acp-agent/src/tests/scripts.rs:170,198` | moved tests with topic names | | open |
| S19 | Standards | P1 | `df-agent-channel/src/assign/tests/memory.rs:112` | test repeats `OUTLIVE_MEMORY_CLAUSE` literally | | open |
| S20 | Standards | P3 | `memory_tab/tests.rs` (`OtherProjectRun` doc) | garbled doc comment | | cosmetic |

User decision: Fix blocking + P1 (P11, S13, P12, S14–S19).

## Round 3 (2026-12-11)

- Implementer: 8f3d0afd (fix round 2), tasks 25/25; clippy, machete, file length, test names, fmt ok; cargo df-web, df-db, df-agent-channel, df-core, fake-acp-agent pass (each alone, fresh test PG); e2e memory_editor test passes; Bazel not rerun (67/67 green on cc023bd7).
- Reviewed range: cc023bd7...8f3d0afd (13 files, +101/-93)
- Reviewers: security 0; standards 0 (S13–S19 fixed); spec 1 (P11, P12 fixed)
- Round-2 rows P11, S13, P12, S14, S15, S16, S17, S18, S19: fixed (8f3d0afd).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P13 | Spec | P3 | `openspec/changes/iter6-agent-memory/proposal.md:23` | "facts not in the repository" (glossary _Avoid_), missed by S17; untouched line, so at most P2 by convergence | fix-now | open |
| S21 | Standards | P3 | `memory_tab/undo.rs:55`, `memory_tab.rs:168` | `run_of_project` could be private; undo POST reads `run_info` twice; "run view or 404" match in three handlers (reviewer: below the bar) | | cosmetic |
| S22 | Orchestrator | P3 | `crates/df-web/src/config_pages/memory_tab.rs:80-84` | full-page tab passes the raw `run` query value into the region `hx-get` URL (maud-escaped, the region parses it; harmless) | | cosmetic |

User decision: Fix the cosmetic items too (P13, S21, S22).

## Round 4 (2026-12-11)

- Implementer: cb113e4c (fix round 3); clippy, file length, test names, fmt ok; `cargo test -p df-web` 1494 pass (fresh test PG).
- Reviewed range: 8f3d0afd...cb113e4c (4 files, +70/-41)
- Reviewers: security 0, standards 0, spec 0. Round-3 rows P13, S21, S22: fixed (cb113e4c). Standards noted below the bar: a third copy of `Uuid::parse_str(..).ok().map(RunId::from_uuid)` (`memory_tab.rs:81`, `:104`, `undo.rs:199`); not tracked.
- Orchestrator: final Bazel build `--lockfile_mode=error` and Bazel tests of df-web, df-db, df-agent-channel, df-core, fake-acp-agent on cb113e4c (one target at a time): all pass.

## Finish (2026-12-11)

- Status: done. Tasks 25/25, 4 review rounds, 3 fix rounds. No blocking finding open.
- Container-backed tests ran (unix:///var/run/docker.sock): cargo per crate, `bazel test //...` 67/67 on cc023bd7 (8 targets after a rerun on a fresh test PG; the shared volume filled the 20 GB Docker disk), touched targets on cb113e4c; full e2e suite green on ef3c70af (run by the user), memory e2e tests green on 8f3d0afd.
- Bazel build `--lockfile_mode=error` ok on cb113e4c. `just docs-build` ok.
- Docs changed: `docs/content/using/agent-memory.md` (new), `docs/content/using/chats.md`, `docs/content/using/setup.md`, `docs/content/using/skills.md`, `docs/content/architecture/agent-runs.md`, `crates/factory-agent/docs/configuration.md`; contributor docs `docs/architecture.md`, `docs/adr/0040-…`, `product/GLOSSARY.md`, `product/agent-playbook.md`; `docs/tech-debt/TD-70.md` deleted (fixed).
- Tech debt created: none (no P2 findings).
- Deferred work: backlog items "promote a memory into a project skill" and "text search configuration per instance" (Q7) are proposed at archive, as proposal.md states.
- Cosmetic, not fixed: S20 (test doc comment).

