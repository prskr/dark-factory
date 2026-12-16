# Design

## Context

See `proposal.md` for the motivation. Current state, checked on `main` on 2026-12-14:

- `factory-agent/src/transcript.rs`: `convert_acp_tool_content_to_proto` turns every content that is not `Content` (so `Diff` and `Terminal`) into an empty text block; text content is cut by `truncate_raw_io` (64 KiB, `MAX_RAW_IO_BYTES`). `map_kind` maps `Delete`, `Move`, `Fetch` and `SwitchMode` to `Unspecified`. The runtime negotiates ACP `ProtocolVersion::V1` with empty `ClientCapabilities` (`factory-agent/src/harness.rs`).
- `contract/proto/darkfactory/transcript/v1/transcript.proto`: `ToolCallContent` has a `Diff` (`path`, `optional string old_text`, `new_text`) and `ToolKind` has all ACP kinds. `ToolCall.truncated` says that "any field" was shortened. A `ToolCallUpdate` replaces the content list as a whole.
- `df-web/src/transcript/mod.rs` folds `Diff` into `ToolContent::Diff { path, old, new }`; `df-web/src/transcript/tool.rs` renders it as a block labelled "Diff" with the path as caption and `diff_text` output highlighted as `diff`. `diff_text` prints all old lines with `-` and all new lines with `+`.
- `df-web/src/components/transcript.rs`: `tool_row` with the sunk panel (`bg-sunk`) and `tool_block` (label, caption, parts in `md-body md-tool`).
- Tokens in `df-web/styles/input.css`: `status-completed-bg/-fg`, `status-failed-bg/-fg` (light and dark), `sunk`, `border`, `muted`, `faint`.
- The demo seed (`df-e2e/src/seed/demo/`) writes edit tool calls with input and output only. The e2e cluster does not load the demo seed; transcript e2e tests write extra events with `df_e2e::db::append_tool_call`.

What the harnesses send (read from their sources):

| Harness | Kinds | Diff content |
|---|---|---|
| Claude adapter `@agentclientprotocol/claude-agent-acp` 0.115.1 (`deploy/images/claude-harness/package.json`) | `read`, `edit`, `execute`, `search`, `think`, `fetch`, `switch_mode`, `other` | `Edit`: `tool_call` with one diff of `old_string` → `new_string` (snippets, no position). `Write`: one diff with `oldText: null` and the full content, also when it overwrites a file. After the write, the PostToolUse hook sends a `tool_call_update` that replaces the content with one diff per hunk of the `structuredPatch` (hunk lines with 3 context lines, no position) and one location per hunk with the new start line; a Write that overwrote a file too large to diff gets a text block "previous content too large to diff" instead. `NotebookEdit`: kind `other`, no diff (dist/`tool-calls/reporters/file-edit.js`, dist/`diff.js`, function `toolUpdateFromDiffToolResponse`). |
| OpenCode 2.5.1 (`OPENCODE_VERSION` in `MODULE.bazel`) | `edit` for `edit`, `write`, `patch`; `execute`, `fetch`, `search`, `read`, `think`, `other` | The completed `tool_call_update` carries one diff per changed file with the whole old file and the whole new file; `oldText: null` for an added file, `newText: ""` for a deleted one (`packages/cli/src/acp/permission.ts`, `withCompletedDiffs`; `packages/cli/src/acp/tool.ts`). |
| `fake-acp-agent` | none (no `kind`) | none |

No harness sends `delete` or `move`; they are mapped anyway, because ACP defines them.

## Goals / Non-Goals

**Goals:**

- Store the diff of every edit tool call that a harness sends, bounded in size.
- Show it as a unified line diff that a board member reads at a glance, on a phone too.

**Non-Goals:**

- Session replay built on the recorded edits: rejected, its value is unclear.
- Line numbers in the diff: rejected for now, the stored texts have no reliable position (see D4).
- ACP v2 diffs and the `diffPatch` git patch form of the Claude adapter: rejected for this change, the standard v1 diff carries what the view needs; ACP v2 support as a whole is backlog task DF-220.
- `terminal` tool call content: backlog (proposed at archive).
- Word-level highlighting of the changed characters inside a line: rejected for now; the line diff with syntax highlighting is the goal of this change.

## Decisions

### D1: Store the texts, compute the diff when rendering

The runtime stores the old and new text as ACP sends them (proto `Diff` unchanged in form); `df-web` computes the line diff on every render.

- Alternative: compute a unified diff in `factory-agent` and store it as text. Rejected: it adds a diff crate to the sandbox runtime (`docs/architecture.md` rule 5, "The sandbox runtime stays small"), changes the stored form and loses the old and new texts that syntax highlighting (D6) needs.
- Cost: rendering diffs on each page load. A text side is at most 64 KiB (D3), and `imara-diff` (D2) stays fast in pathological cases.

### D2: `imara-diff` for the line diff

`df-web` uses `imara-diff` 0.2 (the diff engine of gitoxide): `Algorithm::Histogram`, then `postprocess_lines` with the `IndentHeuristic`, then its `hunks` iterator, from which `df-web` builds hunks with 3 context lines itself (the `unified_diff` printer of the crate is not used: the view needs structured lines, not patch text).

Why `imara-diff` over `similar` (already in `Cargo.lock` through `insta`):

- Readability. Histogram is git's variant of patience diff; it anchors on rare lines and avoids hunks that match on blank lines and braces. The slider post-processing with the indent heuristic moves an ambiguous change to the position a person expects (the same as `git diff --indent-heuristic`, git's default): an added function appears as one block from its signature to its closing brace, not shifted by one line. `similar` has Myers and Patience but no slider post-processing.
- Bounded time without a deadline: its Myers and Histogram have heuristics against quadratic blowup, so no timeout with a coarser fallback is needed. On large inputs it is many times faster than `similar` (its docs: up to 30 times on Linux kernel diffs).
- Cost: one more crate in the lock file and a lower-level API (hunks as line ranges); the hunk building is a small function with its own tests.
- Rejected: `similar` (above), `diff` and `dissimilar` (no hunks, `dissimilar` is character-level).
- `docs/architecture.md` gets the line: `df-web` has the external dependency `imara-diff` (line diff of tool call diffs).

### D3: Size limits in the runtime

The limits apply in `factory-agent` when it converts ACP content, before the event leaves the sandbox. Per diff, `MAX_RAW_IO_BYTES` (64 KiB) per text side:

1. Both sides fit: keep them.
2. New file (`oldText: null`) above the limit: keep the new text up to the last line end within 64 KiB.
3. Changed file above the limit: drop the leading lines and the trailing lines that old and new text share, except the 3 next to the change (the context the view shows). If both sides then fit, keep them. Otherwise keep the path, set `old_text` to `""` (present, so the diff does not read as a new file) and `new_text` to `""`.
4. Per event, the diffs together keep at most 1 MiB of text (`MAX_DIFF_EVENT_BYTES`), counted in send order; a diff that no longer fits is stored as in case 3 without text.

Every case that changes a text sets the new `Diff.truncated` and the call's `truncated` (or the update's `truncated`).

```proto
message Diff {
  string path = 1;
  // Absent for newly created files.
  optional string old_text = 2;
  string new_text = 3;
  // True if the runtime shortened the texts to the size limits: the shared lines at the start
  // and the end of a changed file, the end of a new file, or both texts (both empty) when the
  // change does not fit. The final number is assigned when the change is implemented.
  bool truncated = <n1>;
}
```

Why trimming shared lines (case 3): OpenCode sends whole files. Without it, one changed line in a 70 KiB source file would lose its diff. Trimming is a plain prefix/suffix comparison of lines, no diff algorithm, so the runtime stays small. Cutting both texts at 64 KiB instead was rejected: a diff of two prefixes shows lines as removed that only moved past the cut.

The raw input keeps its own limit (`truncate_raw_io`) and is not changed. For a Claude `Write` it repeats the file text (the adapter strips it only for its AIR client); dropping it was rejected as harness-specific and small (64 KiB at most).

The 1 MiB per event stays far below `df_sandbox_contract::MAX_MESSAGE_BYTES` (16 MiB) while allowing 8 diffs of full size.

### D4: View model and rendering in `df-web`

- `ToolContent::Diff` gets `truncated: bool`. A new module `df-web/src/transcript/diff.rs` turns the consecutive `Diff` items of one path into a `FileDiff { path, new_file, added, removed, hunks, note }`, where a hunk is a list of lines (`Context`, `Added`, `Removed`) and the hunks are separated by a gap with the count of unchanged lines. The diff is computed per stored `Diff`; hunks of consecutive diffs of the same path follow each other with a gap row without a count (their distance is unknown).
- `tool.rs` emits one block per `FileDiff`; `components/transcript.rs` gets a `diff_block` component next to `tool_block`. `diff_text` goes.
- No line numbers: a Claude `Edit` diff holds snippets, its hunk updates hold hunk lines without the old start; a number counted from the snippet would be wrong. The location row above the blocks (`path:line`) names the position when the harness knows it.
- A gap between hunks of one diff reads "N unchanged lines" (the count is known from the texts).

### D5: Visual design

Within the sunk panel of an opened tool call. The header uses the app tokens; the body is a code block in the configured code theme (`pre.hl-code`, as fenced code in agent messages), so the syntax colours (D6) keep their contrast:

```text
┌ border border-border rounded-md, bg-panel ───────────────────────────┐
│ src/cart/total.ts   [New file]                       [+12] [−3]      │  header: font-mono text-xs; counts as
├──────────────────────────────────────────────────────────────────────┤  small pills in the status colours
│   const items = cart.items;                                          │  body: pre.hl-code (theme colours)
│ - return round(sum(items));                                          │  removed: .diff-del tint
│ + return sum(items.map(round));                                      │  added: .diff-add tint
│   }                                                                  │  context: no tint
│ ⋯ 11 unchanged lines                                                 │  gap: bg-sunk text-faint, text-2xs
│ ...                                                                  │
├──────────────────────────────────────────────────────────────────────┤
│ Shortened: parts of the file are not shown                           │  note: text-xs text-faint on panel
└──────────────────────────────────────────────────────────────────────┘
```

- Line tints: two classes in `df-web/styles/input.css`, `diff-add` and `diff-del`, a translucent wash of the `status-completed-fg` and `status-failed-fg` tokens (`color-mix(in srgb, var(--status-completed-fg) 15%, transparent)`) over the theme background, so the same rule works in light and dark and with any code theme. The marker column is bold and in the theme's text colour.
- The badge "New file" uses the existing status pill style with the completed colours; a file whose new text is empty shows no badge (ACP cannot tell a deleted file from an emptied one).
- Lines: `font-mono text-xs`, `whitespace-pre`; the body is `overflow-x-auto` so a long line scrolls inside the block (the transcript column never widens). The marker (`+`, `-`, space) is text in the line, so screen readers and copied text keep it; the colour is never the only signal.
- The counts carry an accessible label ("12 lines added, 3 removed").
- The texts are escaped like every other transcript text (task-ui "Transcript content is untrusted"); the highlighter escapes the text it wraps in spans.
- Contrast: the header texts sit on pairs that the token contrast test already checks (`df-web/src/components/mod.rs`, `every_text_pair_meets_the_minimum_contrast_in_both_themes`): `status-completed-fg` on `status-completed-bg`, `status-failed-fg` on `status-failed-bg`, `faint` on `panel` and `sunk`, `text` on `panel`. The syntax colours on the tints depend on the code theme, so a new e2e test in `df-e2e/tests/contrast.rs` runs axe over an opened diff in the light and the dark session (default themes). If a default theme fails on a tint, the tint is lowered, not the theme changed.

### D6: Syntax highlighting of diff lines

The lines are highlighted by the file extension of the diff's path with the highlighter of the Markdown fences (`df-web/src/markdown.rs`, syntect with `hl-` classes and the code theme stylesheet).

- Whole texts, not single lines: the old text and the new text are each highlighted as a whole, line by line with one parse state, so a line inside a block comment or a multi-line string gets the right colours. Removed lines take their HTML from the old text, added and context lines from the new text, by line index.
- Each line must be a closed HTML fragment, because the diff shows lines out of their order. A new function `markdown::highlight_lines(extension, text) -> Option<Vec<Markup>>` closes the spans still open at a line end and opens them again at the start of the next line from the scope stack (syntect `line_tokens_to_classed_spans` with a carried `ScopeStack`).
- `None` (unknown extension, text above `MAX_HIGHLIGHT_BYTES`, a parse error) means plain escaped lines, as today for fences.
- A diff whose shared lines the runtime dropped (D3) starts in the middle of the file; its first lines can be highlighted as if outside a comment. Accepted: the note "Shortened" is shown.
- Cost: syntect over at most 2 × 64 KiB per diff per render, the same bound as a fenced block of an agent message.

### D7: Tests

- `factory-agent`: unit tests of the conversion (diff kept, new file, each size case, event budget, update path) and of `map_kind` for every ACP kind.
- `df-web`: unit tests of `transcript/diff.rs` (hunks, gaps, counts, merge of same-path diffs, truncated notes), of `markdown::highlight_lines` (closed fragments, a multi-line comment, unknown extension) and render tests of the tool details (blocks, badge, notes, highlighting, escaping, fallback without a diff).
- e2e (`df-e2e/tests/transcript.rs`): a new helper `db::append_edit_tool_call` writes a completed edit tool call with given diffs into the test's own task, as `append_tool_call` does. One test opens it and checks the diff rows and that an added and a removed line have a tint and an unchanged line has none (computed background); one checks a long line at phone width (the block scrolls, the page does not). A new test in `df-e2e/tests/contrast.rs` checks the contrast of an opened diff.
- Demo seed: the existing calls "Edit src/cart/total.ts" (changed file) and "Edit src/components/AddressForm.tsx" (new file) get diffs; `df-e2e/tests/demo_seed.rs` checks that the seeded tool calls carry them.

## Risks / Trade-offs

- [Claude `Write` over an existing file first shows as a new file, until the hook update replaces it] → Accepted: the final state is right, and a reload shows the folded final content.
- [Gap rows between per-hunk diffs of the Claude adapter cannot show a count] → The gap row without a count still separates the hunks; the location list names the start lines.
- [A diff computed per render on large texts costs CPU per page load] → 64 KiB per side and 1 MiB per event bound it; `imara-diff` stays fast in pathological cases and highlighting has the bound of fenced code.
- [A harness changes its diff form in a later version] → The view only depends on the ACP standard `diff` block; the harness table above is re-checked when a harness version is bumped (task 1.1).

## Migration Plan

Additive. Stored events without diffs (all events before this change) keep showing as before; events stored without the new field read it as `false`. No data migration, no rollback steps beyond reverting the code.
