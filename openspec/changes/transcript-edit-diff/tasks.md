# Tasks

## 1. Checks before coding

- [ ] 1.1 Re-check the harness table in `design.md` against the versions pinned at implementation time (`deploy/images/claude-harness/package.json`, `OPENCODE_VERSION` in `MODULE.bazel`): Claude adapter `tool-calls/reporters/file-edit.js` and `diff.js` (`toolUpdateFromDiffToolResponse`), OpenCode `packages/cli/src/acp/tool.ts` and `permission.ts` (`withCompletedDiffs`). Update the table if a version changed; done when the table names the checked versions.

## 2. Contract

- [ ] 2.1 Add `bool truncated = <n1>;` with its comment to `Diff` in `contract/proto/darkfactory/transcript/v1/transcript.proto`. Assign the final number (the next free one in `Diff`, checked against `reserved` entries) and replace `<n1>` in `design.md` and this file. Verify with `cargo build -p df-proto` and the pre-commit hooks.

## 3. Runtime (`factory-agent`)

- [ ] 3.1 Test first, then map every ACP tool kind in `map_kind` (`factory-agent/src/transcript.rs`): a test per kind, `read` to `other` (scenario "Fetch tool"); an unknown kind stays `Unspecified`. Verify with `cargo nextest run -p factory-agent transcript`.
- [ ] 3.2 Test first, then convert ACP `Diff` content to the proto `Diff` in `convert_acp_tool_content_to_proto`, for tool calls and tool call updates, in send order. Tests for the scenarios "Edit with a diff" (tool call) and "New file" (update, `old_text` absent).
- [ ] 3.3 Test first, then the size limits of design D3 in a function of their own (per diff: keep, new-file cut at a line end, shared-line trimming with 3 context lines, no text; per event: the 1 MiB budget in send order; `Diff.truncated` and the call's or update's `truncated` set). One test per scenario: "One line changed in a large file", "Large file rewritten", "Large new file", "Many diffs in one event"; plus a text that is not cut on a multi-byte character. Verify with `cargo nextest run -p factory-agent`.
- [ ] 3.4 Update the `acp-harness` behaviour in the runtime's reference (`crates/factory-agent/docs/claude-acp.md`, section on tool calls): diffs are kept, the limits, the kinds. Verify with `just docs-build`.

## 4. Web UI (`df-web`)

- [ ] 4.1 Add `imara-diff` 0.2 as a workspace dependency and a `df-web` dependency (skill `rust`, "Dependencies"; `Cargo.lock`, `MODULE.bazel.lock` if Bazel needs it); name it in `docs/architecture.md`, rule 1 ("`df-web` has the external dependency `imara-diff` …"). Verify with `cargo build -p df-web`, `bazel --bazelrc=.bazelrc.agents build //crates/df-web/...` and `cargo deny check`.
- [ ] 4.2 Carry `truncated` into `ToolContent::Diff` (`df-web/src/transcript/mod.rs`) and fold updates as today (content replaced as a whole).
- [ ] 4.3 Test first, then `df-web/src/transcript/diff.rs` (design D4): line diff with `imara-diff` (Histogram, `postprocess_lines` with the indent heuristic, design D2) and hunks with 3 context lines built from its `hunks` iterator (with a test that an added function is one block from signature to closing brace), hunks, gap rows with counts, new file, merge of consecutive diffs of one path with a gap row without a count, counts, notes for truncated diffs with and without text. Unit tests for "Two changes far apart" ("11 unchanged lines"), "File created" (+3, all added), "Edit in two places" (+2 −2, two hunks, one block), "Large file with a small change", "Change too large". Verify with `cargo nextest run -p df-web transcript::diff`.
- [ ] 4.4 Test first, then `markdown::highlight_lines` in `df-web/src/markdown.rs` (design D6): one closed HTML fragment per line, spans open at a line end closed and reopened at the next line, `None` for an unknown extension or a text above `MAX_HIGHLIGHT_BYTES`. Unit tests: every fragment has balanced spans; the middle line of a three-line `/* … */` comment in `.rs` has the comment class; `notes.unknownext` gives `None`. Verify with `cargo nextest run -p df-web markdown`.
- [ ] 4.5 Test first, then the `diff_block` component in `df-web/src/components/transcript.rs` and its use in `df-web/src/transcript/tool.rs` (design D5, D6) and the classes `diff-add` and `diff-del` in `df-web/styles/input.css`; remove `diff_text`. Render tests of the opened tool details: block with path, "New file" badge, count pills with accessible label, `+`/`-` markers in the text, `diff-add`/`diff-del` on added and removed lines and none on context lines, the notes; "Rust file" (`let` in the keyword class), "Line inside a block comment" (removed and added line in the comment class), "Unknown extension" (plain lines); "Script in a diff" (the line is escaped and shown as an added line); "Harness without diffs" (Input and Output blocks, no diff block). Replace `a_diff_is_highlighted_as_a_diff_and_the_raw_result_as_json` in `df-web/src/transcript/tests.rs` by a test of the new block. Verify with `cargo nextest run -p df-web` (insta snapshots reviewed, not blindly accepted).
- [ ] 4.6 Update `docs/content/using/tasks.md`, "Reading the transcript", bullet "Tool call details": the diff block (path, new file, counts, hunks, gap rows, tints with `+`/`-`, syntax highlighting by file extension in the code theme), the notes for shortened and too-large diffs, and that an edit without a diff shows input and output. Verify with `just docs-build`.

## 5. Demo seed and end-to-end tests (`df-e2e`)

- [ ] 5.1 Let a demo `Step::Tool` carry diffs (`df-e2e/src/seed/demo/tasks.rs`, `write.rs`): "Edit src/cart/total.ts" of "Fix rounding of discounted cart totals" gets a diff of a changed file (per-line rounding), "Edit src/components/AddressForm.tsx" a diff of a new file. Extend `df-e2e/tests/demo_seed.rs` with a test that the seeded edit tool call of the cart task carries a diff with old and new text and the address form one a diff without old text (scenario "Edit with a diff" of `demo-data`). Verify with `cargo test -p df-e2e --test demo_seed` (container-backed; name it in the report if no socket).
- [ ] 5.2 Add `db::append_edit_tool_call(pool, key, seq, call_id, title, diffs)` to `df-e2e/src/db.rs`, next to `append_tool_call`: a completed edit tool call with the given `Diff`s, written into the task's latest run.
- [ ] 5.3 New e2e test in `df-e2e/tests/transcript.rs`, `an_opened_edit_tool_call_shows_its_change_as_a_line_diff` (scenario "One line changed"): own task as in `an_open_tool_call_group_and_row_stay_open_while_another_call_arrives`, append the edit call of the scenario, open it, assert the block text (path, "+1 −1", context lines, no `a`/`i`) and the computed backgrounds (`getComputedStyle`): the added and the removed line each differ from the background of an unchanged line and from each other.
- [ ] 5.4 New e2e test `a_long_diff_line_scrolls_inside_its_block_on_a_phone` (scenario "Long line on a phone"): phone viewport (390 px), a diff with a 400-character line, open it; the block's `scrollWidth` is larger than its `clientWidth` and `assert_no_sideways_scroll` holds for the page.
- [ ] 5.5 New test in `df-e2e/tests/contrast.rs`, `an_opened_diff_meets_the_minimum_contrast` (scenario "Readable in both themes"): own task, an edit call with a `.rs` diff (keywords, a comment, added and removed lines), opened in the light and in the dark session; axe's `color-contrast` rule passes on the diff block. If a default theme fails on a tint, lower the tint in `input.css`.
- [ ] 5.6 Run the three tests with `E2E_KEEP=1 E2E_TEST_ARGS="--ignored --test-threads=1 diff" just e2e-local` (the filter matches all three names), then `E2E_REPEAT=2`, then the full suite once (skill `e2e`). Look at the rendered block in the light and the dark theme: take a Playwright screenshot of the opened block on the kept cluster and write it as a task artifact for the reviewer. Without a container socket: build with `cargo test -p df-e2e --tests --no-run` and say in the report that CI runs them.

## 6. Integration

- [ ] 6.1 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `openspec validate transcript-edit-diff --strict` pass; `cargo xtask tech-debt for --change openspec/changes/transcript-edit-diff` reports nothing new.

## Workflow follow-up

- At archive: propose a backlog task for `terminal` tool call content (skill `backlog`) and write its key into `proposal.md` and `design.md`.
