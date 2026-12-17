# Design boards: transcript-edit-diff

- Status: approved (2026-12-16)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Diffs / Transcript · edit diff | `/tasks/<key>` | manual seed (not built): agent message, tool group with Read `src/cart/lines.ts` and Edited `src/cart/total.ts` opened; one diff, +3 −2, two hunks with a "⋯ 11 unchanged lines" gap. Partial board: transcript only | 1440 |
| Tasks - Diffs / Diff block · states | `/tasks/<key>` | manual seed (not built): four opened diff blocks: new file `docs/setup.md` (+3); two diffs of `src/money.rs` in one block (+2 −2, gap "⋯"); shortened `src/cart/cart.ts` (+1 −1, note); too large `src/generated/schema.ts`. Partial board: blocks only | 1440 |
| Tasks - Diffs / Phone · diff, long line | `/tasks/<key>` | manual seed (not built): opened Edited `src/cart/total.ts` with an added line of over 100 characters | 390 |

## Decisions the specs don't carry

- Block: `border border-border rounded-md bg-panel`, `overflow-hidden`; full width of the tool details.
- Header row (padding 8/12, gap 8): path `font-mono text-xs text-text`; "New file" badge right after the path; then a spacer; then the "+N" pill (completed colours) and the "−N" pill (failed colours), `font-mono` 11 px semibold, radius 4, padding 1/6. A diff with no text (too large) has no pills.
- A 1 px `border` line between header and body. Body is `pre.hl-code` (code theme background), padding 6 px top and bottom, no padding left and right so the tints run to the block edge.
- Line: 20 px high, padding 0 12 px; the marker (`+`, `-`, space) bold in the code theme's text colour, one space, then the highlighted code. Tint over the whole line width: `diff-add` / `diff-del` at 15 % in both themes, from the tokens `--diff-add` / `--diff-del` (with `--diff-word-add` / `--diff-word-del` the four colours of the diff block, replaceable together; approved; the dark tints are close to each other, the markers carry the meaning; lower or raise only if the axe test of task 5.5 fails).
- Word emphasis (added after approval, 2026-12-17, not drawn on the boards by user decision): changed words of a paired line on `diff-add-word` / `diff-del-word`, on their own tokens `--diff-word-add` / `--diff-word-del` over the line tint (light: status colours at 30 %; dark: deep `#196c2e` at 40 % / `#b62324` at 60 %, the light status colours failed the contrast check), no radius, no padding, so the word keeps its position in the line.
- Gap row: `bg-sunk`, `text-faint` 11 px, padding 2/12, text "⋯ N unchanged lines"; between consecutive diffs of the same path only "⋯".
- Note row (shortened, too large, part too large: "Part of this change is too large to show", for a merged block with lines and a diff without text; it replaces "Shortened"): below the body (or directly below the header when there are no lines), top border `border`, padding 6/12, `text-xs text-faint` on `bg-panel`.
- Phone: the block keeps the full width of the opened call; a long line is cut at the block edge and the body scrolls sideways (scrollbar below the last line); the page does not scroll.
- The opened tool call keeps today's sunk panel (`bg-sunk`); the diff block replaces the old "Diff" label and code block.
