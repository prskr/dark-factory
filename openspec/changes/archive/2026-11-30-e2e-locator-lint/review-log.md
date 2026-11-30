# Review log: e2e-locator-lint

- BASE: 90ea6f5ea24b5fc22c628bb4504e7c079499ec6e
- Store: none
- Status: done

## Round 1 (2026-11-30)

- Implementer: 45fd692c, tasks 14/14, checks fmt/clippy/machete/docs-build ok, full `just e2e-local` passed (before the last commit; `tests/ui/locators.rs` move not run in e2e since), container tests ran (docker.sock)
- Deviation: `disallowed_macros` opt-out stays at the crate root (`lib.rs`); only `disallowed_methods` moved per module
- Reviewed range: 90ea6f5e...45fd692c
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S2, P1 | Standards, Spec | Blocking | `crates/df-e2e/src/browser.rs:1144` | `first_occurrence_of` is a public, generic position helper (close to the banned `first_of`); its meaning is "the text shows anywhere" | rename after the meaning, make it private | fixed (704320d3) |
| S3, P2 | Standards, Spec | Blocking | `crates/df-e2e/tests/ui/locators.rs:14` | `first_count_link` names a position; the reason says any count link will do | rename to `any_count_link`, reason first states the meaning | fixed (704320d3) |
| P5 | Spec | Blocking | `crates/df-e2e/tests/ui.rs`, `tests/ui/locators.rs` | task 3.4 is ticked, but the `ui` e2e binary has not run since the helpers moved | run the `ui` e2e binary | fixed (704320d3: full `just e2e-local` passed after all edits) |
| S1, P6 | Standards, Spec | P1 | `clippy.toml:17` | the comment leaves out that `disallowed-macros` stays at crate level in `lib.rs` | add the caveat as in architecture.md rule 2 | fixed (704320d3) |
| P4 | Spec | P1 | proposal.md:10, design.md Decision 2, tasks.md 1.3 | the artifacts still describe the module-level macro opt-out | update the three to the crate-root macro opt-out and its reason | fixed (704320d3) |
| P3 | Spec | P1 | tasks.md 2.1 / design.md Decision 5 | the 2.1 results (which copies are visible per width, why the role locator failed on a phone) are not recorded | record them in design.md, Decision 5 | fixed (704320d3) |
| S4 | Standards | P3 → fix-now | `tests/ui/locators.rs:51` | `#[cfg(test)]` on `nth_probe` is redundant in an integration test | drop | fixed (704320d3) |
| S5 | Standards | P3 → fix-now | `tests/composer.rs:354` | fully qualified `playwright_rs::protocol::Locator` instead of an import | import | fixed (704320d3) |
| S6 | Standards | P3 → fix-now | `tests/{seed,demo_seed,unlanded_lookup}.rs` (untouched) | SQL opt-out reasons don't use the new "SQL: …; no Locator" form | align | fixed (704320d3) |

User decision: Fix blocking + P1, plus S4, S5, S6 (moved from P3 to fix-now)

## Round 2 (2026-11-30)

- Implementer: 704320d3, tasks 14/14, checks fmt/clippy (crate and workspace)/machete/`openspec validate --strict` ok, full `just e2e-local` passed after all edits, container tests ran (docker.sock); `seed`, `demo_seed`, `unlanded_lookup` not rerun after the reason-string edits (compile and clippy only)
- Reviewed range: 45fd692c...704320d3 (23 lines: test code, a `clippy.toml` comment, change artifacts)
- Checked by the orchestrator: each hunk does exactly what one fix-list item asked; no new finding
- Security: not run (test and docs only)

## Finish (2026-11-30)

- Container tests: ran in both rounds (docker.sock), none skipped
- Bazel build: not needed (no `Cargo.toml` / `Cargo.lock` change)
- Docs: `just docs-build` ok; no published-docs page changed (task 3.5)
- Tech debt: none (no P2)
- Backlog: DF-106 "Single responsive markup for list rows" already existed (`idea`); key written into proposal and design
