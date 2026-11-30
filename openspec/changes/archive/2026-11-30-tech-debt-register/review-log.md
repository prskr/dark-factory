# Review log: tech-debt-register

- BASE: 63e4d7c5ca686e7da4b9e0c81cbd7846bfff9c49
- Store: none
- Status: done

## Round 1 (2026-11-30)

- Implementer: 613632a7, cddbb199 (HEAD_1), tasks 14/14, checks: xtask fmt/clippy/test (130) ok, tech-debt check ok, docs-build ok, links_test ok, openspec validate 87/87, pre-commit hook ok; container tests: none needed
- User decisions during implementation: TD-7 gets the proposed **Fix:** marker; TD-8/TD-26 paths updated to df-orchestrator; TD-134..138 (DF-46 sweep) written
- Reviewed range: 63e4d7c5...cddbb199
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| B1 (P1) | Spec | Blocking | `tools/xtask/src/tech_debt.rs:250` | `for --change` treats bare top-level tokens (`crates/`, `plugins/`) as directories and matches nearly every entry; this change fails its own gate with 96 hits | fix-now | fixed (9d01444f) |
| B2 (P3, part of S9) | Spec, Standards | Blocking | `tools/xtask/src/tech_debt/tests.rs:199` | Scenario "Lookup for a changed file" has no test through `run(["for","--since",…])` with a directory entry | fix-now | fixed (9d01444f) |
| S1 | Standards | P1 | `tools/xtask/src/tech_debt.rs:328` | `pub(crate) fn run` after private helpers | fix-now | fixed (9d01444f) |
| S4 | Standards | P1 | `tools/xtask/src/tech_debt.rs:291,377` | `for` / `--change` drop load violations silently | fix-now | fixed (9d01444f) |
| S2 | Standards | P1 | `tools/xtask/src/tech_debt.rs:75` | Doc names nonexistent `has_leading_zero` | fix-now | fixed (9d01444f) |
| S5 | Standards | P1 | `tools/xtask/src/main.rs:508`, `tech_debt.rs:367` | Usage text duplicated | fix-now | fixed (9d01444f) |
| S11 | Standards | P1 | `tools/xtask/src/tech_debt.rs:120,166` | Read errors lack file context | fix-now | fixed (9d01444f) |
| S6, P7 | Standards, Spec | P1 | `docs/development.md:243` | "TD-27 in [TD-27](…)" | fix-now | fixed (9d01444f) |
| S9 | Standards | P1 | `tools/xtask/src/tech_debt/tests.rs:241,193,216` | Test names don't match asserted behavior | fix-now | fixed (9d01444f) |
| P4 | Spec | P1 | `tools/xtask/src/tech_debt/tests.rs:157` | `list` row format untested | fix-now | fixed (9d01444f) |
| P6 | Spec | P1 | `docs/tech-debt/TD-133.md:8`, `TD-119.md:7` | Dangling `[#404]`; PR #141 recorded as issue | fix-now | fixed (9d01444f) |
| P8 | Spec | P1 | `proposal.md`, `design.md` | Counts still 72 (48/24); recount gave 69 | fix-now | fixed (9d01444f) |
| S3 | Standards | P3 | `tools/xtask/src/tech_debt.rs:191,290,304` | `(u32, String, String)` hit tuple | fix-now (user) | fixed (9d01444f) |
| S10 | Standards | P3 | `docs/tech-debt/*.md` | Body's first line repeats `paths` (kept by task 3.1 for symbol notes) | none | cosmetic |
| P5 | Spec | P3 | task 3.1 | Converter was a Python script, not committed; comparison by spec reviewer found no prose loss | accepted | cosmetic |
| S8 | Standards | P3 | `tools/xtask/src/tech_debt/tests.rs` | Tests written after implementation (no red run); fix rounds must go test-first | recorded | cosmetic |
| P2 | Spec | Other | task 4.2 | Open changes failing `for --change` go into the PR description (final list: round 3) | PR body | open (PR description) |
| S7 | Standards | Rejected | `openspec/specs/docs-site/spec.md:31` | Stale `docs/tech_debt.md` | — | rejected (delta spec in this change updates it at archive) |

User decision: Fix blocking + P1 + S3.

## Round 2 (2026-11-30)

- Implementer: 9d01444f (HEAD_2), tasks 14/14, checks: xtask fmt/clippy/test (136) ok, tech-debt check ok, docs-build ok, openspec validate 87/87; red→green shown for B1 and S4, the other new tests passed on arrival (behavior already present)
- `for --change` after B1: this change 35 hits (its own example tokens `crates/df-db/src/`, `crates/df-web/`), 9 other open changes still fail (counts unchanged)
- Reviewed range: cddbb199...9d01444f
- Security: 0 findings
- Round 1 rows B1, B2, S1, S2, S3, S4, S5, S6/P7, S9, S11, P4, P6, P8: fixed (9d01444f), confirmed by both reviewers

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P9 | Spec | Blocking (regression of B1) | `tools/xtask/src/tech_debt.rs:349` | Top-level filter runs before `resolve`, so `df-web/` is dropped while `crates/df-web/` matches | fix-now | fixed (f5128dd3) |
| P10 | Spec | P1 | `design.md` Decision 3, Risks | B1 not reflected in the design text | fix-now | fixed (f5128dd3) |
| P11 | Spec | P1 | `proposal.md` | Change fails its own planning rule (35 hits from example paths and DF-46 sweep files); name them under Out of Scope. Gate skipped on resumed runs, so not blocking this run | fix-now | fixed (f5128dd3) |
| S15 | Standards | P1 | `tech_debt.rs:11`, `docs/tech-debt/README.md:49`, `proposal.md:23`, `specs/build-pipeline/spec.md:27` | "prints … and fails" while hits now go to the error (stderr) | fix-now | fixed (f5128dd3) |
| S13 | Standards | P1 | `tools/xtask/src/tech_debt/tests.rs:256,299` | Tests run `execute` twice | fix-now | fixed (f5128dd3) |
| S14 | Standards | P1 | `tools/xtask/src/tech_debt.rs:280` | `find` doc says "one entry" | fix-now | fixed (f5128dd3) |
| S12 | Standards | P3 | `tools/xtask/src/tech_debt.rs:74-86` | Private types above public `run` (types-first is the file's pattern) | none | cosmetic |

User decision: Fix blocking + P1.

## Round 3 (2026-11-30)

- Implementer: f5128dd3 (HEAD_3), tasks 14/14, checks: xtask fmt/clippy/test (137) ok, tech-debt check ok, docs-build ok, openspec validate 87/87; P9 red→green (`change_matches_a_crate_name_directory_like_the_full_form`)
- P11: Out of Scope names TD-15, 22, 46, 47, 49, 66, 70, 71, 72, 76, 85, 89, 92, 97, 98, 107, 115, 116, 117, 118, 120, 122, 126, 128, 131, 132, 136, 137; `for --change` on this change: 0 hits
- Open changes failing `for --change` (P2, for the PR description): egress-held-connections 2, factory-minion 2, iter3-parent-questions 6, iter3-routines 5, iter6-agent-memory 3, project-image-builds 1, read-only-workspace-emptydir 14, secret-store-opaque-ref 3, web-ui-components-and-tokens 3
- Reviewed range: 9d01444f...f5128dd3
- Security: 0 findings
- Round 2 rows P9, P10, P11, S13, S14, S15: fixed (f5128dd3), confirmed by both reviewers; spec reviewer verified the gate passes and lists exactly the 28 IDs without the Out of Scope line

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S16 | Standards | Blocking (convergence: nit in code changed last round) | `tools/xtask/src/tech_debt/tests.rs:267-279` | Fixture doc on `change` instead of `change_repo` | fix-now | fixed (2826904f) |
| S17 | Standards | P3 | `openspec/changes/tech-debt-register/tasks.md:25` | Task 2.2 still says "printed" | fix-now (user) | fixed (2826904f) |

User decision: Fix S16 + S17.

## Round 4 (2026-11-30)

- Implementer: 2826904f, doc-only (S16, S17); checks: xtask fmt/clippy/test (137) ok, openspec validate 87/87
- Reviewed range: f5128dd3...2826904f, checked by the orchestrator (doc comments and one task sentence, matches S16/S17)

## Finish

- Container tests: none skipped (no container-backed code touched)
- Bazel build: not needed (no `Cargo.toml` / `Cargo.lock` change; `tools/xtask` sources only)
- Docs: `just docs-build` ok; no published page changed (the register stays unpublished, `docs/links_test.sh` checks it)
- Tech debt: no P2 findings, no TD entries created by the review (TD-134..138 are the DF-46 sweep, task 5.1)
- Backlog: DF-171 "Tech-debt rule as OpenSpec update guidance" (state planned; label `idea` pending: attaching failed, label and task in different workspaces)
