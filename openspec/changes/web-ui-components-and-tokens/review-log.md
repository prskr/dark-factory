# Review log: web-ui-components-and-tokens

- BASE: b193c26f9f46aadcf927825a12fe8331a3a91334
- Store: none
- Status: done
- Rounds: 3 (2 fix rounds). Tech debt created: none (S8 was fixed). Tech debt deleted: TD-47, TD-126, TD-129, TD-133, TD-136.
- Container tests: all ran (`/var/run/docker.sock`); full e2e suite (105) ran in round 1, the e2e tests touched by the fix rounds re-ran on kind.
- Finish: no `Cargo.toml`/`Cargo.lock` change (Bazel `//crates/df-web/...` built and tested by the implementer in round 1); `just docs-build` ok.

## Round 1 (2026-11-30)

- Implementer: 6d5a27bc, tasks 32/34 (open: 5.3 browser check, 8.3 PenPot write for TD-129), checks fmt/clippy/machete/df-web 1260 tests/df-e2e full suite 105 ok/docs-build ok, container tests ran (none skipped)
- Follow-up (user decision): PenPot write allowed for 8.3, playwright retried for 5.3. Implementer: ca5d56b6, tasks 34/34. 8.3 needed no rebinding (panels already bind `color.panel`, dark exports attached); 5.3 checked on a static page built from the compiled CSS, not the running app.
- Reviewed range: b193c26f...ca5d56b6

Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-e2e/tests/contrast.rs:80` | Contrast check never visits the artifact view, the Artifacts tab or an agent bubble with table/inline code (spec lists artifact view; D12 scripts it) | | open |
| P2+P3 | Spec | Blocking | `tasks.md:46,64` | "Wide table: page does not scroll" has no test; 5.3 and 7.1 browser checks done on a static page, not the app; 390 light missing | | open |
| P7 | Spec | Blocking | `crates/df-e2e/tests/toast_over_dialog.rs:77` | Toast-in-dialog test does not assert "Dismiss" button or live region | | open |
| P8 | Spec | Blocking | `crates/df-e2e/src/contrast.rs:182` | Scenario "Large text between 3:1 and 4.5:1" has no test case | | open |
| S1+S3+P6 | Standards+Spec | P1 | `assets.rs:425`, `input.css:233`, `docs/design-system.md:161`, `docs/assets/css/custom.css:2` | Old token names (`accent-text`, `ink`, `line`) left in comments/docs; `accent-text` in a scanned comment generates a CSS rule | | open |
| S2 | Standards | P1 | `components/tabs.rs:255`, `assets.rs:116` | Test names use old token names | | open |
| S5 | Standards | P1 | `components/tabs.rs:520` | `tab_class` arms repeat the whole `TAB_CLASS` string | | open |
| S9 | Standards | P1 | `crates/df-e2e/tests/contrast.rs:141-196` | Preview test duplicates `check_both_themes`/`check` | | open |
| S10 | Standards | P1 | `scripts/htmxErrors.ts:20`, `crates/df-web/AGENTS.md:11` | Toast placement lives in the network-error script; AGENTS.md description stale | | open |
| S11 | Standards | P1 | `assets.rs:353` | No-op `.map` in `rules_containing` | | open |
| S13 | Standards | P1 | `docs/tech-debt/TD-71.md`, `TD-72.md` | Entries name code that moved to `components/request_card.rs` | | open |
| P4+P5+P9+P10 | Spec | P1 | proposal, design D2/D3/D9/D12, tasks 3.2/9.2 | Artifacts out of sync: avatar underline already fixed by question-kinds; docs/content pages did change; D3 `Segmented`, D9 `PersonaLabel`, `question.rs` move, cancel dialog 15 px on phones not recorded | | open |
| P11 | Spec | P1 | `exports/td-129-*.png` | Only 2 of the "Config - Projects" boards exported | | open |
| S8 | Standards | P2 | `artifacts/view.rs:196` | `details_tabs` bools + string match on tab id; matters when a third details tab is added | | open |
| S6 | Standards | P3 | `chat_pages/archive.rs:239` | Hand-built archive tablist (design D3 keeps the links; arrow keys backlog) | | open |
| S7 | Standards | P3 | `chat_pages/view.rs:60` | Chat row repeats task_row link classes | | open |
| S12 | Standards | P3 | `components/dialog.rs:393` | `ref_dialog` params clump | | open |
| S14 | Standards | P3 | various | TD-hit files touched mechanically | | open |
| S4 | Standards | Rejected | `openspec/specs/web-ui-shell/spec.md:120` | Archived spec names old tokens | | rejected (the change's delta spec already MODIFIES this requirement with `border`/`accent-strong`) |

User decision: fix Blocking + P1, plus S8 and S12 (moved to fix-now). S6, S7, S14 cosmetic.

## Round 2 (2026-12-01)

- Implementer: 95892caa (fix commits 66ccc6f8, 95892caa), tasks 34/34, checks fmt/clippy/machete/df-web 1260/docs-build/tech-debt/openspec validate ok; touched e2e tests ran on kind (pass); full e2e suite not re-run. Container tests: none skipped. P11 blocked: PenPot MCP unreachable (502); the file may be left in Dark mode.
- Reviewed range: ca5d56b6...95892caa
- User decision on P11: owner reconnects PenPot, exports retried in the next fix round.

Round 1 status updates (both reviewers): fixed (66ccc6f8/95892caa): P1, P2+P3, P7, P8, S2, S5, S9, S10, S11, S13, P4+P5+P9+P10 (rest in 2P2), S8, S12. Partly fixed, reopened as 2P1: S1+S3+P6. Open: P11 (PenPot unreachable).

Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| 2S1 | Standards | Blocking | `crates/df-e2e/tests/contrast.rs:89-103` | Opening the Artifacts tab is hand-written in a test file; e2e skill "Structure": browser actions live in `browser.rs`, don't copy helpers | | open |
| 2P1 | Spec+Standards | P1 | `docs/design-system.md:161`, `crates/df-web/editor/markdown-editor.ts:18` | Rest of S1+S3+P6: editor text still called `ink` (3 mentions); it uses `--text` | | open |
| 2S2 | Standards | P1 | `crates/df-e2e/tests/markdown_table.rs:346` | `goto` + `expect_text` repeats `Step::Open` of contrast.rs | | open |
| 2S3 | Standards | P1 | `markdown_table.rs:370`, `contrast.rs:192`, `delegation.rs:82` | Starting the research coordinator/researcher is copied 3 times | | open |
| 2S4 | Standards | P1 | `crates/df-e2e/tests/toast_over_dialog.rs:423` | Live-region attributes read with `evaluate` instead of retrying `to_have_attribute` (e2e skill "Browser") | | open |
| 2S5 | Standards | P1 | `components/tabs.rs:67` | Doc comment says full literals, function now `format!`s from `TAB_CLASS` | | open |
| 2P3+2S6 | Spec+Standards | P1 | `crates/df-e2e/src/contrast.rs:211` | Comment claims "whichever list"; test covers only `incomplete` (a 4:1 violation would fail) | | open |
| 2S7 | Standards | P1 | `artifacts/view.rs:484` | Comment restates the code | | open |
| 2P2+2S8 | Spec+Standards | P1 | `tasks.md:20`, `design.md:106,112` | Task 3.2 and D3 bullets still describe `Segmented` as planned | | open |

User decision: fix Blocking + P1 (all rows above, plus P11).

## Round 3 (2026-12-01)

- Implementer: 43736031, tasks 34/34, checks fmt/clippy/machete/df-web 1260/docs-build/tech-debt/openspec validate ok; e2e on kind: 4 contrast tests, wide table, both toast tests, delegation ok. Container tests: none skipped. P11: all 13 boards of "Config - Projects" and "Config - Project egress" exported in Dark, no white panel, theme back to Light.
- Reviewed range: 95892caa...43736031. Docs, design.md, tasks.md and the df-web hunks (comments only) checked by the orchestrator: 2P1, 2S5, 2P3+2S6, 2S7, 2P2+2S8 fixed. Remaining `ink` mentions in `docs/design-system.md` are the fill token (intended). `crates/df-e2e` diff: standards reviewer. Spec: not run (no spec-relevant change beyond the artifact sync checked above). Security: not run (production hunks are comments only).

Round 2 status updates: 2S1, 2S2, 2S3, 2S4, 2P1, 2S5, 2P3+2S6, 2S7, 2P2+2S8, P11 fixed (43736031). Round 1 S1+S3+P6 fixed (43736031).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| 3S1 | Standards | P3 | `crates/df-e2e/tests/delegation.rs:14` | Comment still names `research.yaml` markers that moved to `data.rs` | | cosmetic |
| 3S2 | Standards | P3 | `crates/df-e2e/src/fixture.rs:97` | `start_research` waits for the researcher's run to end; name says "start" | | cosmetic |
| 3S3 | Standards | P3 | `crates/df-e2e/tests/toast_over_dialog.rs:107` | `dialog[open] #toasts` locator written three times | | cosmetic |

User decision: Finish; nits stay cosmetic.
