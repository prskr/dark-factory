# Review log: df-db-checked-queries

- BASE: 1d50774b6c32d1f1e2aa33e71ab1e7fe4c32261e
- Store: none
- Status: done

## Round 1 (2026-11-29)

- Implementer: b93057ed (HEAD_1), tasks 20/20, checks fmt/clippy workspace/machete/openspec validate/offline build/sqlx prepare --check/docs-build/Bazel lint+build all ok, df-db 531 tests passed, container tests ran (docker.sock)
- Reviewed range: BASE...b93057ed
- Security: 0 findings
- Implementer claim "insert_usage unknown-run untested" is wrong: `a_record_for_an_unknown_run_is_not_stored` covers it (spec reviewer)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `design.md:96` | Scenario "Stale opt-out": probe (b) proven for the lib build only, test build never reported (stopped on lib error) | fix: re-run with `--keep-going`/`--tests`, record test-target error | fixed (c735773c) |
| P2 | Spec | Blocking | `design.md:97` | Scenario "Hidden query function": probe (c) covers only `__query_with_result`, not `__query_scalar_with_result` | fix: add probe, record | fixed (c735773c) |
| S6 | Standards | P1 | `artifacts/tests.rs:372`, `tasks/delivery_tests.rs:36` | New characterization tests written after conversion, never ran on runtime queries | fix: run both against BASE code (temp worktree), record result | fixed (c735773c) |
| S5 | Standards | P1 | `requests/tests.rs:265` | `question_is_stored_and_identical_ones_merge` now also asserts listings; name no longer fits | fix: split into own behavior-named test | fixed (c735773c) |
| S3 | Standards | P1 | `task_events.rs:432,533-535` | Tuple rebindings only to keep old local names | fix: use `row.x` directly | fixed (c735773c) |
| P3 | Spec | P1 | `artifacts.rs:18` | Public `ArtifactMeta` lost `FromRow` derive; proposal says no public API change | fix: note in proposal Impact | fixed (c735773c) |
| P5 | Spec | P1 | `design.md:65`, `tasks.md:8,22,23` | Stale counts/lines (75, 12, 164) after inventory update | fix: 74, 11, 179 | fixed (c735773c) |
| S7 | Standards | P1 | `docs/architecture.md:70` | Rule 2 names only "dynamic SQL" form | fix: point to AGENTS.md "Database access" | fixed (c735773c) |
| S2 | Standards | P3 | `requests.rs:783-801` | 14-field hand copy into `RequestRecord`; compiler catches misses | none | cosmetic |
| S4+P4 | Standards+Spec | P3 | `tasks.rs:1042,1270`, `requests.rs:1018`, `migrate.rs:61` | Lock statements switched `.execute`→`.fetch_*`, inconsistent; locking unchanged (security verified) | none | cosmetic |
| S8 | Standards | P3 | `.agents/skills/rust/SKILL.md:129` | Inventory "(today: migrate DDL and pool::connect_pool)" will go stale | none | cosmetic |
| S1 | Standards | Rejected | `model_providers.rs:174` | Merge UPDATE/INSERT arms into upsert | rejected (design D2 prescribes one macro per arm; an upsert rewrites SQL semantics in a no-behavior-change conversion) | rejected |

User decision: first "Fix blocking only", then corrected to "Fix blocking + P1" (P1, P2, S6, S5, S3, P3, P5, S7).

## Round 2 (2026-11-29)

- Implementer: c735773c (HEAD_2), tasks 20/20, checks fmt/clippy workspace/openspec validate ok, df-db 532 tests passed, container tests ran (docker.sock); reports all 8 approved items fixed
- Reviewed range: b93057ed...c735773c
- Security: 0 findings. Standards: 0 findings. Spec: 1 finding.
- Ledger check: P1, P2, S6, S5, S3, P3, P5, S7 all fixed (c735773c); probe and BASE-test results rest on the implementer's record in design.md

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P6 | Spec | P1 | `tasks.md:35` | Task 4.1 still says "three probes" and names only `__query_with_result`; design.md records four incl. (c2) | fix: "four probes", add (c2) | fixed (3dfcfcb2) |

User decision: "Fix blocking + P1" (P6).

## Round 3 (2026-11-29)

- Implementer: 3dfcfcb2 (HEAD_3), tasks.md only, `openspec validate --strict` ok
- Reviewed range: c735773c...3dfcfcb2, checked by the orchestrator (one-line docs fix, does exactly what P6 asked)
- Security: not run (test and docs only)
- P6: fixed (3dfcfcb2)

## Finish

- Container tests: ran in every round (unix:///var/run/docker.sock), none skipped
- Bazel: no `Cargo.toml`/`Cargo.lock` change; implementer ran `build //crates/... //plugins/...` and `--config=lint //crates/df-db/...` in round 1 (pass)
- Docs: `just docs-build` passes; no published docs page changed (task 5.5, confirmed by spec review)
- Tech debt: none (no P2 findings)
- Deferred work: roadmap row "`sqlx-cli` in `bazel_env`" already exists
- Unverified implementer claims passed to reviewers: concat! rejected by sqlx 0.9.0; inventory 74 not 75; new tests written after conversion (TDD order not followed)
