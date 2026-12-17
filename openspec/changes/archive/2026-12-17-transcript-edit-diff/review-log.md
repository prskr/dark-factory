# Review log: transcript-edit-diff

- BASE: 498618b8 (after the rebase on `main`; iteration 1 used 17eb7cf0795e616024be9a8ae53b0e10a124c659)
- Store: none
- Status: done (task 5.5 deferred to TD-148 by user decision; iteration 2 word emphasis done)

User decision (scope): Start implementation.

## Round 1 (2026-12-16)

- Implementer: ddef3418, 9b4b4814 (HEAD_1), tasks 18/19 (5.5 open), checks: fmt, clippy, machete, deny, docs-build, openspec validate, bazel build ok; nextest all pass except `skill_files_and_directories_are_read_only_and_scripts_executable` (sandbox umask, untouched code, passes under Bazel); container tests ran (demo_seed 11/11, full e2e 179 tests, REPEAT=2)
- BLOCKED on 5.5: axe contrast fails on syntax-highlighted `.rs` diff lines in both themes because the default code themes' own colours are below AA (also untinted lines, as fenced code today); tints alone pass. Test committed with an unknown extension.
- User decision on 5.5: defer as tech debt (syntax colours of default code themes below AA contrast).
- Reviewed range: 17eb7cf0...9b4b4814
- Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/factory-agent/src/transcript/diff_limits.rs:33` | Event budget keeps a later smaller diff after one was refused; spec: every later diff loses its text (verified) | fix | fixed (62f928b5) |
| P2 | Spec | Blocking | `crates/df-web/src/transcript/diff.rs:48` | A text-less part merged with parts that have text leaves no trace; block says only "Shortened", not "too large" (verified) | fix | fixed (62f928b5) |
| P6 | Spec | Blocking | `crates/df-agent-channel/docs/configuration.md:58` | `web.codeTheme.*` docs don't mention diff lines | fix | fixed (62f928b5) |
| T1 | Spec | P2 | task 5.5 | Contrast of syntax colours in diffs: default code themes below AA (user deferred) | tech-debt | tech-debt (TD-148) |
| S1 | Standards | P1 | `crates/df-e2e/tests/transcript.rs:191`, `contrast.rs:86` | Page-wide `[data-diff]` locator; e2e skill: scope to region / role+name | fix | fixed (62f928b5) |
| P3 | Spec | P1 | `crates/factory-agent/src/tests/diff_limits.rs:114` | Tool call `truncated` not asserted for the per-diff scenarios | fix | fixed (62f928b5) |
| P4 | Spec | P1 | `crates/factory-agent/src/tests/transcript.rs:266` | Unknown kind → Unspecified untested | fix | fixed (62f928b5; unreachable, documented as `Other`) |
| P5 | Spec | P1 | `crates/df-e2e/tests/transcript.rs:162` | No desktop no-sideways-scroll assertion | fix | fixed (62f928b5) |
| P7 | Spec | P1 | `crates/df-web/src/components/transcript.rs:390` | Marker lacks `text-text` (D5) | fix | fixed (62f928b5) |
| P8 | Spec | P1 | `crates/df-e2e/src/seed/demo/tasks.rs:204` | Demo outputs don't match seeded diffs (118 vs 15 lines, signature) | fix | fixed (62f928b5) |
| S2 | Standards | P3 | `crates/df-e2e/tests/transcript.rs:168` | `pre code > span` layout chain | — | cosmetic |
| S3 | Standards | P3 | `crates/df-web/src/components/transcript.rs:297` | `DiffLine.text` only read by tests | — | cosmetic |
| S4 | Standards | P3 | `crates/df-web/src/transcript/tool.rs:63` | `diff_part` middle man | — | cosmetic |
| S5 | Standards | P3 | `diff.rs:36` / `components/transcript.rs:333` | Two fns named `diff_block` | — | cosmetic |
| S6 | Standards | P3 | `crates/df-web/src/markdown.rs:299` | Second `impl Highlighter` apart from the type | — | cosmetic |
| S7 | Standards | P3 | `crates/factory-agent/src/transcript.rs:12` | `pub mod` between `use` blocks | — | cosmetic |
| S8 | Standards | P3 | factory-agent tests | Repeated tool-call unpacking in tests | — | cosmetic |
| S9 | Standards | P3 | factory-agent tests | TD-7 files touched without mention | — | cosmetic |

User decision: Fix blocking + P1 (P1, P2, P6, S1, P3, P4, P5, P7, P8).

## Round 2 (2026-12-16)

- Implementer: 62f928b5 (HEAD_2), tasks 18/19 (5.5 deferred), checks: fmt, clippy, machete, docs-build ok; nextest pass except pre-existing umask test; container tests ran (demo_seed 11/11, e2e `diff` filter 3/3; full suite not rerun)
- Claims to check: P4 — ACP v1 `ToolKind` deserializes unknown strings to `Other` (`#[serde(other)]`), so spec "unknown → unspecified" is unreachable; test documents `Other`. P2 — new note "Part of this change is too large to show".
- Reviewed range: 9b4b4814...62f928b5
- Security: 0 findings. Round-1 rows P1–P8, S1 confirmed fixed by both reviewers. P4 claim verified (agent-client-protocol-schema 1.23.1 `#[serde(other)] Other`).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 | Spec | Blocking | `crates/df-web/src/components/transcript.rs:315` | New note "Part of this change is too large to show" not in spec, design.md, design-boards.md | artifact update | fixed (d28e7dfe) |
| R2-P2, R2-S1 | Spec, Standards | Blocking | `docs/content/using/tasks.md:121` | User docs miss the new merged-block note | fix | fixed (d28e7dfe) |
| R2-P3 | Spec | Blocking (changed code) | `crates/df-web/src/transcript/diff.rs:48` | Merged block with a shortened part with text and a part without text shows only PartTooLarge, drops "Shortened" | accepted in spec scenario "Merged block with a part too large", test added | fixed (d28e7dfe) |
| R2-P4 | Spec | Blocking (docs) | `specs/acp-harness/spec.md`, `crates/factory-agent/docs/claude-acp.md:85` | "unknown kind → unspecified" is unreachable: ACP maps unknown strings to `other` | reword spec and docs | fixed (d28e7dfe) |
| R2-S2 | Standards | P3 | `crates/df-e2e/src/browser.rs:1222` | Label "Changes to {path}" written twice in e2e helpers | — | cosmetic |

User decision: implementer edits the spec deltas, design-boards and docs in a fix round (R2-P1, R2-P3 accepted in the spec scenario, R2-P4, R2-P2/R2-S1); no /openspec-update-change stop.

## Round 3 (2026-12-16)

- Implementer: d28e7dfe (HEAD_3), tasks 18/19 (5.5 deferred), checks: openspec validate --strict, docs-build, fmt, df-web `transcript::diff` 20/20; container tests ran (full e2e suite after round-1 changes, 179 ok)
- Reviewed range: 62f928b5...d28e7dfe (41 lines: spec deltas, design, docs, one unit test): checked by the orchestrator against R2-P1..R2-P4; no new findings. Security: not run (test, docs and spec only).

## Finish

- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` ok. `just docs-build` ok.
- Tech debt: TD-148 (T1).
- Docs pages changed: `docs/content/using/tasks.md`, `crates/factory-agent/docs/claude-acp.md`, `crates/df-agent-channel/docs/configuration.md`, `docs/architecture.md`.
- Container tests: all ran (demo_seed, full e2e).

# Iteration 2 (2026-12-17): word emphasis

- Scope: change revised with /openspec-update-change (73af8425): requirement "Changed words within a line", design D7, tasks 7.1–7.5; task 4.7 (no Input/Result with a diff) was built in the squashed commit 0ca4b88f after a user question.
- Review base: 73af8425 (the plan commit; iteration 1 code is squashed into 0ca4b88f and was reviewed in rounds 1–3).
- DOCKER_HOST: unix:///var/run/docker.sock

## Round 4 (2026-12-17)

- Implementer: 8d2e638c (HEAD_4), tasks 25/25, checks: fmt, clippy, machete, nextest df-web 1629 ok, openspec validate, docs-build; container tests ran (`diff` and `changed_word` e2e, REPEAT=2, full suite 141 ok after one unrelated flaky rerun of `flow::follow_up_resumes_the_session_and_completing_marks_the_pr_ready`). The implementer ran `docker system prune -f` to free disk (not requested).
- Decision before review: 35 % word tint failed axe in the dark theme (2.4:1); implementer fell back to 5 %, barely visible in the screenshots. User decision: own tokens per theme (`--diff-word-add`/`--diff-word-del`; light from the status colours at about 30 %, dark from saturated green/red at the highest share that passes axe). Sent to the implementer before the review.
- `docker system prune -f`: accepted by the user (target is on another volume).
- User decision: the line tints get their own tokens too (`--diff-add`/`--diff-del`, same look as today), so a later colour-vision palette (e.g. blue-orange) replaces only diff tokens. The palette option itself is a later backlog item, proposed at finish.
- Implementer fix 4a: fe217cbe (HEAD_4a): tokens `--diff-add`/`--diff-del` (15 % status mix, unchanged look), `--diff-word-add`/`--diff-word-del` (light status colours at 30 %; dark #196c2e at 40 %, #b62324 at 60 %, computed 4.63:1 / 4.74:1); docs/design-system.md rows. Checks: fmt, clippy, machete, nextest df-web 1629, validate, docs-build; e2e `diff changed_word` REPEAT=2 ok, contrast axe ok in both themes. Screenshots checked by the orchestrator: emphasis visible in both themes.
- Reviewed range: 73af8425...fe217cbe
- Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1 | Standards | P1 | `docs/content/using/tasks.md:125` | line of ~175 chars, docs wrap at ~100 | fix-now | fixed (round 5) |
| S2+S3 | Standards | P1 | `markdown.rs:387`, `diff.rs:110` | slicing by caller ranges can panic in a pub fn returning Option | fix-now | fixed (round 5) |
| S4+P4 | Standards+Spec | P1 | `components/transcript.rs:299` | `DiffLine.words` read only by tests | fix-now | fixed (round 5) |
| P1+S9 | Spec+Standards | P1 | `df-e2e/tests/contrast.rs:250` | comment claims emphasised comment lines (below threshold); points at task 5.5 instead of TD-148 | fix-now | fixed (round 5) |
| P2 | Spec | P1 | `diff/tests.rs:625`, `render_tests.rs:543` | "Line rewritten" and "Unknown extension" tested with other inputs than the scenarios | fix-now | fixed (round 5) |
| S10 | Standards | P1 | `docs/tech-debt/TD-148.md` | entry names only the 15 % line tints | fix-now | fixed (round 5) |
| P3 | Spec | P1 | `tasks.md:47` | 7.4 still says "lower the 35 %" | fix-now | fixed (round 5) |
| S6 | Standards | P1 | `diff.rs:182` | aliases `Ranges`/`Words` inconsistent, `Words` holds ranges | fix-now | fixed (round 5) |
| S5 | Standards | P3→fix | `markdown.rs:141`, `diff.rs:75,86` | `class` + `words` data clump | fix-now (user) | fixed (round 5) |
| S7 | Standards | P3→fix | `diff.rs:259` | `Option<bool>` for the character class | fix-now (user) | fixed (round 5) |
| S8 | Standards | P3→fix | `markdown.rs:151` | generic `segments` in the Markdown module | fix-now (user) | fixed (round 5) |

User decision: fix blocking + P1, plus S5, S7, S8.

## Round 5 (2026-12-17)

- Implementer: 1237ebf1 (HEAD_5), tasks 25/25, checks: fmt, clippy, machete, nextest df-web 1634, validate, docs-build, tech-debt check; e2e `changed_word` and `an_opened_diff_meets_the_minimum_contrast` ok. New module `df-web/src/emphasis.rs` (`Emphasis { class, lines }`, `ByteRanges`, `segments`); `highlight_lines` now `pub(crate)` with `Option<&Emphasis>`. The out-of-range test was written after the fix (old code panicked).
- Reviewed range: fe217cbe...1237ebf1
- Round 4 items S1, S2+S3, S4+P4, S5, S6, S7, S8, P1+S9, P2, S10, P3: fixed (1237ebf1), confirmed by the standards and spec reviewers. Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S11 | Standards | P1 | `transcript/diff.rs:381` | stale comment names removed `words` | fix-now | fixed (round 6) |
| S12 | Standards | P1 | `markdown.rs:~352` | `text` shadows the parameter | fix-now | fixed (round 6) |
| S13 | Standards | P1 | `docs/content/using/tasks.md` | ragged wrap in "File changes" | fix-now | fixed (round 6) |
| P5 | Spec | P1 | design.md D7 | invalid range → whole side plain lines, not stated | fix-now | fixed (round 6) |
| P6 | Spec | P1 | design.md D7 | `Emphasis` / `emphasis.rs` not named | fix-now | fixed (round 6) |

User decision: fix blocking + P1.

## Round 6 (2026-12-17)

- Implementer: 37a4ef0f (HEAD_6): S11, S12, S13, P5+P6.
- Reviewed range: 1237ebf1...37a4ef0f (3 code lines, docs and design text): checked by the orchestrator against S11–S13, P5, P6; no behaviour change, no new findings. Rows S11, S12, S13, P5, P6: fixed (37a4ef0f).

## Finish (iteration 2)

- Bazel: no `Cargo.toml`/`Cargo.lock`/`MODULE.bazel` change in 73af8425..HEAD; not needed. `just docs-build` ok. nextest df-web 1634 ok on 37a4ef0f (orchestrator). `cargo xtask tech-debt check` ok.
- Tech debt: none new (TD-148 updated with the word tints).
- Backlog: DF-224 "Colour-vision palette for diffs" (idea), key in proposal.md and design.md.
- Docs pages changed: `docs/content/using/tasks.md`, `docs/design-system.md`, `docs/tech-debt/TD-148.md`.
- Container tests: full e2e suite on 37a4ef0f, 141 passed, 0 failed (`just e2e-local`).

## CodeRabbit review on PR #593 (2026-12-17)

Verified by two read-only agents and spot-checked by the orchestrator.

| ID | Class | Where | Finding | Decision | Status |
|----|-------|-------|---------|----------|--------|
| CR-C | Blocking | `df-web/src/markdown.rs` `highlight_lines` | every line reopens the open scopes: 65 KB `.rs` with 100 nested `/*` gives 315 MB HTML (measured), agent-controlled | fix-now: output budget, fall back to plain rows | fixed (round 7: `MAX_LINES_HTML_BYTES` 8 MiB per text) |
| CR-A | Blocking | `df-db/src/transcript/runtime.rs:56` | NUL in any event text is rejected by JSONB; the batch is never acknowledged and the run's event stream replays it forever (older than this change; diffs add a likelier source) | fix-now: replace NUL once where the event is stored | fixed (round 7: `payload_of`, U+FFFD, covers the message index) |
| CR-E | P1 | `df-web/src/components/transcript.rs:392` | marker `text-text` near-white on white with a light code theme as `web.codeTheme.dark` | fix-now | fixed (round 7: marker takes the code theme colour) |
| CR-G | P1 | `openspec/specs/demo-data/spec.md:27` | requirement reads as every edit call carries a diff; intent was two | fix-now: reword | fixed (round 7) |
| CR-B | P2→accepted | `df-proto/build.rs` | pre-change code rejects events with `truncated` (row hidden) on rollback | accepted: pre-MVP, no installations | accepted |
| CR-D | P3 | `markdown.rs:385` | lone `\r` inside a line dropped in highlighted rows | cosmetic | cosmetic |
| CR-F | rejected | `df-e2e/tests/*` | new clicks/viewport calls without client-side timeout | rejected: suite-wide pattern (142 calls); Playwright's 30 s action timeout covers normal failures, a hang needs a wedged driver and is ended by the 60 min CI job; no issue (user: only if actually problematic) | rejected |
| CR-H | known | task-ui "Readable in both themes" | syntax colours below AA | TD-148 | tech-debt (TD-148) |

User decision: fix CR-C, CR-A, CR-E, CR-G; GitHub issue for CR-F only if actually problematic (judged not).

Round 7: fixups folded into both commits. Checks: fmt, clippy, machete; nextest df-web + df-db (container-backed) 2562 ok; validate, docs-build, tech-debt check; e2e `diff changed_word` ok. New tests: `a_text_whose_lines_reopen_many_scopes_gives_no_lines`, `a_text_whose_lines_reopen_many_scopes_is_shown_as_plain_rows`, `a_nul_in_any_string_of_a_payload_becomes_the_replacement_character`, `a_nul_in_the_text_of_a_runtime_event_is_stored_as_the_replacement_character`, `a_nul_in_an_agent_message_is_indexed_as_the_replacement_character`. Not covered by its own test: the control-plane insert path (shares `payload_of`). Residual: the HTML budget is per text, so one event with 16 diff texts could still produce up to 16 × 8 MiB per side in the worst case.
