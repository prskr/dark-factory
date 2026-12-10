# Review log: iter4-skills

- BASE: 2f8f308a
- Store: none
- Status: done

## Round 1 (2026-12-09)

- Implementer: 136f183c (commits 28dd1b38, 44249602, 136f183c), tasks 24/24, checks fmt/clippy/machete/docs-build/openspec validate ok, 3722 tests passed, e2e 150 ok; Bazel build only for contract, df-core, df-db; container tests ran (/var/run/docker.sock)
- Implementer notes: red-first skipped for df-core `skill`, df-db `skills`, df-agent-channel `assign` (tests and code written together); phone/dark layout not checked against boards; task 6.3 ticked as not needed
- Reviewed range: 2f8f308a...136f183c

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-db/src/skills.rs:320`, `crates/df-web/src/config_pages/personas.rs:531` | skill assignment writes a separate `persona.update`/`project.update` entry in a second transaction (not atomic, not part of the entry) | fix-now | fixed (5acddc32) |
| P2 | Spec | Blocking | `crates/df-web/src/config_pages/skill_files.rs:126`, `scripts/skillFiles.ts` | browser-added `.md` file gets the code editor; hint stale until saved; docs claim otherwise | fix-now | partly fixed (5acddc32), regression R2-P1 |
| P3 | Spec | Blocking | `crates/df-web/src/config_pages/tests/skills.rs:423` | scenarios "Shell script" hint and "Markdown file content" not asserted | fix-now | fixed (5acddc32) |
| P7 | Spec | Blocking | `crates/factory-agent/docs/configuration.md:197`, `docs/content/using/skills.md` | docs claim session-state-dir overlap check; project tab "does the same" | fix-now | fixed (5acddc32) |
| P4 | Spec | P1 | `crates/df-web/src/config_pages/skill_page.rs` | phone footer Delete/Save not half width per board | fix-now | fixed (5acddc32) |
| P5+S15 | Spec/Standards | P1 | `crates/df-orchestrator/src/scheduler/teardown_tests.rs:24` | real 200 ms timeout, 60 s not asserted | fix-now | fixed (5acddc32) |
| P6 | Spec | P1 | `crates/df-web/src/config_pages/tests/skills.rs:328` | `../x.sh` row selection not asserted | fix-now | fixed (5acddc32) |
| P8 | Spec | P1 | `crates/df-agent-channel/src/assign/tests.rs:672` | prompt file for persona without prompt; no spec delta | fix-now | fixed (5acddc32) |
| S2 | Standards | P1 | `product/GLOSSARY.md` | `skill-description` job and skill terms missing | fix-now | fixed (5acddc32) |
| S3 | Standards | P1 | `docs/content/using/skills.md:114,120`, `using/opencode.md:43` | glossary Avoid word "warning" for notices | fix-now | fixed (5acddc32) |
| S4 | Standards | P1 | `crates/df-core/src/skill.rs:140-296` | private before public, statics mid-file | fix-now | fixed (5acddc32) |
| S5 | Standards | P1 | `crates/df-agent-channel/src/assign.rs` | `MIB` const mid-file | fix-now | fixed (5acddc32) |
| S6 | Standards | P1 | `crates/df-core/src/harness.rs:93` | second impl block; pub path checks only used by tests | fix-now | fixed (5acddc32) |
| S8 | Standards | P1 | `crates/df-db/src/skills.rs:53`, `assign.rs` | duplicate size fn and RunSkill construction | fix-now | fixed (5acddc32) |
| S13 | Standards | P1 | `crates/df-orchestrator/src/runs.rs:72` | `finish_overdue` without production caller | fix-now | fixed (5acddc32) |
| S14 | Standards | P1 | `crates/factory-agent/src/tests/skills.rs:153,170` | silent pass as root | fix-now | fixed (5acddc32) |
| S16 | Standards | P1 | `crates/df-e2e/src/data.rs:202` | `SKILL_NAME` splits doc comment | fix-now | not fixed → R2-S1 |
| S21 | Standards | P1 | `docs/tech-debt/TD-3.md`, `TD-6.md` | stale paths (pre-existing) | fix-now | fixed (5acddc32) |
| S7 | Standards | P2→fix (user) | `crates/factory-agent/src/skills.rs:120` | path rules duplicated from df-core | fix-now | fixed (5acddc32) |
| S10 | Standards | P2→fix (user) | `skill_files.rs`, `skillFiles.ts`, `markdown-editor.ts` | extension lists in 3 places | fix-now | fixed (5acddc32) |
| S11 | Standards | P2→fix (user) | `scripts/skillFiles.ts` | second editor loader | fix-now | fixed (5acddc32) |
| S9 | Standards | P3→fix if low effort (user) | `crates/df-web/src/config_pages/skill_choice.rs`, df-db skills | persona/project duplicate bodies | fix-if-cheap | partly fixed (5acddc32); rest R2-S4 |
| S12 | Standards | P3→fix if low effort (user) | `crates/df-web/src/config_pages/skill_page.rs` | built-in page repeats frame parts | fix-if-cheap | fixed (5acddc32) |
| S17 | Standards | P3→fix if low effort (user) | `crates/df-web/src/config_pages/persona_page.rs` | `page_form` 8 params | fix-if-cheap | fixed (5acddc32) |
| S18 | Standards | P3→fix if low effort (user) | factory-agent `harness.rs`, `skills.rs` | repeated `Kind::Acp` match | fix-if-cheap | fixed (5acddc32) |
| S1 | Standards | P3 | df-core skill, df-db skills, assign | red-first skipped (admitted) | noted; fixes red-first | cosmetic |
| S19 | Standards | Rejected | `crates/factory-agent/src/runner.rs` | TD-3/6/55/87 touched | — | rejected (nothing adds to them) |
| S20 | Standards | Rejected | factory-agent tests | TD-7/70/119 touched | — | rejected (nothing adds to them) |

Security: 0 findings.

User decision: Fix blocking + P1, plus S7, S10, S11, and the duplications of S9, S12, S17, S18 where low effort.

## Round 2 (2026-12-10)

- Implementer: 5acddc32 (fix round 1), tasks 24/24, checks fmt/clippy/machete/docs-build/openspec validate/tech-debt check ok, 3746 tests passed; container tests ran; e2e not rerun; red-first only for P1 and P5
- Reviewed range: 136f183c...5acddc32; ledger check: all round 1 items fixed except P2 (partly, regression R2-P1), S16 (R2-S1), S9 (partly, R2-S4)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 | Spec | Blocking (major, regression) | `crates/df-web/scripts/skillFiles.ts:152`, `editor/markdown-editor.ts:168` | rename `.sh`→`.md` after editing in the code field: mounted Markdown editor keeps the old text; next keystroke overwrites the edits (verified by orchestrator in code) | fix-now | fixed (256c755d), test missing → R3-S1 |
| R2-P2+R2-S9 | Spec/Standards | P1 | `crates/df-web/src/config_pages/tests/skills.rs:479` | Editor/Split/Preview assertion matches anywhere | fix-now | fixed (256c755d) |
| R2-P3 | Spec | P1 | `crates/df-orchestrator/src/scheduler/teardown_tests.rs:64` | `JoinSet::len()` counts finished tasks | fix-now | fixed (256c755d) |
| R2-P4+R2-S2 | Spec/Standards | P1 | `crates/df-db/src/skills.rs:324,407,598`, `catalog.rs:852` | `set_*_skills`, `audit_assignment`, `update_project_with_push_policy_checked` without production caller; separate audit entry path | fix-now | fixed (256c755d) |
| R2-S5 | Standards | P1 | `crates/df-db/src/catalog.rs:1281` | skill owner chosen by string; other resources silently drop skills | fix-now | fixed (256c755d) |
| R2-S1 | Standards | P1 | `crates/df-e2e/src/data.rs:205` | `SKILL_NAME` still splits persona doc group | fix-now | fixed (256c755d) |
| R2-S3 | Standards | P1 | `crates/df-db/src/skills.rs:345-405` | pub(crate) helpers between pub fns | fix-now | fixed (256c755d) |
| R2-S7 | Standards | P1 | `crates/df-web/src/config_pages/skill_files.rs:52` | private fn before pub(super) fns | fix-now | partly (256c755d), rest fixed (d6ee4ed0) |
| R2-S8 | Standards | P1 | `crates/df-core/src/skill.rs:97-111` | types between `Skill` and `impl Skill` | fix-now | fixed (256c755d) |
| R2-S11 | Standards | P1 | `docs/architecture.md:61`, `crates/df-sandbox-contract/src/lib.rs:2` | "checked by the control plane" is a test; long doc line | fix-now | fixed (256c755d) |
| R2-D1 | Spec | P1 | `docs/content/using/skills.md:55` | `.markdown` missing | fix-now | fixed (256c755d) |
| R2-S4 | Standards | P3 | `crates/df-db/src/skills.rs:352-405` | `replace_*` pair (checked SQL differs per table) | — | cosmetic |
| R2-S6 | Standards | P3 | `crates/df-web/src/config_pages.rs:534` | footer tuple with empty placeholder | — | cosmetic |
| R2-S10 | Standards | P3 | `crates/df-web/scripts/skillFiles.ts:41` | `sizeLabel` copy of server `size_label` | — | cosmetic |

Security: 0 findings.

User decision: Fix blocking + P1.

## Round 3 (2026-12-10)

- Implementer: 256c755d (fix round 2), checks fmt/clippy/machete/docs-build/openspec validate ok, 3453 tests passed, full e2e ok; container tests ran; R2-P1 verified in Playwright only (no automated test)
- Reviewed range: 5acddc32...256c755d; ledger check: all round 2 fix-now rows fixed (R2-P1 without regression test → R3-S1), except R2-S7 partly

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-S1+R3-P1 | Standards/Spec | Blocking | `crates/df-web/scripts/skillFiles.ts:151`, `editor/markdown-editor.ts:193` | R2-P1 bug fixed without a regression test (Playwright by hand only) | fix-now (e2e browser test) | fixed (d6ee4ed0) |
| R2-S7 rest | Standards | P1 | `crates/df-web/src/config_pages/skill_files.rs:89-98` | private `hides_executable`, `is_markdown`, `hint` before pub `files_tab` | fix-now | fixed (d6ee4ed0) |
| R3-S2 | Standards | P1 | `crates/df-db/src/catalog.rs:1003,1104` | owner kind passed twice (resource string and `SkillOwner`) | fix-now | fixed (d6ee4ed0) |
| R3-S3 | Standards | P3 | `docs/content/using/skills.md:56` | 110-char line | fix-now (cheap) | fixed (d6ee4ed0) |
| R3-N1 | Standards | Rejected | `crates/df-web/scripts/minionSuggest.ts:92` | suspected same stale-editor bug | — | rejected (target is a plain textarea, no editor attached) |

Security: 0 findings.

User decision: Fix blocking + P1 (and the rewrap).

## Round 4 (2026-12-10)

- Implementer: d6ee4ed0 (fix round 3), checks fmt/clippy/machete/docs-build ok, df-db/df-web/df-agent-channel 2504 passed; new e2e test shown red without the `df-editor-sync` dispatch and green with it; full e2e not rerun after this round
- Reviewed range: 256c755d...d6ee4ed0; ledger check: all round 3 rows fixed

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R4-S1 | Standards | P1 | `crates/df-e2e/tests/skill_files.rs:26-43` | own system actor + direct `create_skill`; e2e skill: shared helpers in `src/db.rs` (`admin()`) | fix-now | fixed (0dd98430) |
| R4-S2 | Standards | P1 | `crates/df-e2e/tests/skill_files.rs:53` | `input[type=text]` locator; prefer label "Path" within the row | fix-now | fixed (0dd98430) |
| R4-S3 | Standards | P3 | `crates/df-db/src/catalog.rs:1259-1287` | two neighbouring matches on `SkillOwner` | — | cosmetic |

Security: 0 findings. Spec: 0 findings.

User decision: Fix P1 then finish.

## Round 5 (2026-12-10)

- Implementer: 0dd98430 (R4-S1, R4-S2), fmt/clippy/machete ok, full `just e2e-local` ok on the committed state
- Reviewed range: d6ee4ed0...0dd98430, test code only (11+/12-), checked by the orchestrator: does what R4-S1/R4-S2 asked

## Finish

- Container tests: ran in every round (/var/run/docker.sock); none skipped
- Bazel: `bazel --bazelrc=.bazelrc.agents build --lockfile_mode=error //crates/... //plugins/...` ok (162 targets; `crates/df-core/BUILD.bazel` changed, no Cargo.toml)
- Docs: `just docs-build` ok. Pages changed: `docs/content/using/skills.md` (new), `using/_index.md`, `using/setup.md`, `using/factory-minion.md`, `using/opencode.md`, `architecture/agent-runs.md`, `observability/telemetry.md`, `operations/upgrades.md`, `security/sandbox.md`, `crates/factory-agent/docs/configuration.md`; also `product/GLOSSARY.md`, `product/agent-playbook.md`
- Tech debt: TD-141 (missing-model gap in `persona_model`, named in design D1; user approved). No P2 review finding left open (S7, S10, S11 fixed at the user's request)
- Backlog: DF-201 pattern skills, DF-202 skill import, DF-203 version pinning/rollback, DF-204 project exclusions, DF-205 hide repository skills (label `idea`); keys written into proposal.md and design.md
- Note: DF-103 lists "highlighting for non-Markdown text (skill supporting files)", which this change built
