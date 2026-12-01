# Design boards: web-ui-components-and-tokens

- Status: approved (2026-11-30)
- Tokens added: `color.code-on-agent` in sets `light` (`#44403C`) and `dark` (`#D6D3D1`), the values of the CSS token `--code-on-agent`, which keeps its name
- Components added or changed: none in PenPot. Code: `count_label` and `count_pill` follow the existing PenPot drawings (design D4)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Markdown / Markdown · table · transcript | `/tasks/<key>` | manual seed (not built): a user message and an agent message, each with a 3-column table (Browser, Cookie, Result; a long sentence in Result, inline code in Cookie) and a paragraph with inline code. Partial board: transcript only | 1440 |
| Tasks - Markdown / Markdown · table · artifact preview | `/tasks/<key>` | manual seed (not built): `findings.md` opened in Preview with inline code in a paragraph and a 3-column table whose Source column holds a long URL (the table scrolls in its box). Partial board: artifact view only | 1440 |
| Tasks - Markdown / Phone · Markdown · table | `/tasks/<key>` | manual seed (not built): an agent message with a 2-column table (Browser, Result; a long sentence in Result) and inline code. Partial board: transcript only | 390 |

## Decisions the specs don't carry

- Table cells: 12 px left and right, 6 px top and bottom (`px-3 py-1.5`), top-aligned, left-aligned text in the body size of the surrounding Markdown (14 px in bubbles).
- Row lines: 1 px in the text colour of the surface at 20 % (`border-current/20`) below every row, the last one included. Header: semibold, its line at 40 % (`border-current/40`). No fill on header or rows.
- Inline code: `code-on-agent` in the agent bubble (`md-agent`), `panel` in the user bubble (`md-user`, unchanged), `sunk` on panels (artifact preview, the default). Mono at 0.9 em (`text-code`), 4 px radius, 4/2 px padding.
- Known weak spot, unchanged by this change: in dark mode the inline-code chip of the agent bubble (`code-on-agent` `#D6D3D1` on `agent-bg` `#E7E5E4`) barely stands out from the bubble. Its text stays readable, and axe doesn't check backgrounds, so the contrast check won't flag it. Task 6.5 decides whether to darken the dark `code-on-agent`.
- A wide table keeps its natural width inside a scroll box the width of the Markdown column; the native scrollbar shows below it. The page does not scroll.
- Tab counts and the archived count of the chat list: plain `count_label` (Inter 13 px, `faint`), no pill. PenPot draws them so on the `Tab` component (layer `count`) and the "Archived chats" row of the Chat boards.
- Subtask `done/total` chip: outlined `count_pill` (`border` stroke, no fill, mono 11 px, `muted`, 999 radius). PenPot pads it 7/1 px; use `px-1.5 py-px` (6/1 px, on the spacing scale).
- Details tabs (`TabsStyle::Inline`) and the archive link tabs: PenPot already draws them as `Tab` / Underline with a 2 px `color.accent-strong` marker and the label in `color.text` (inactive `color.muted`). No board change.
- No visual change: `confirm_dialog` (the same frame as today's three confirmations), the toast inside an open modal dialog (TD-133: same toast, now above the dialog), the type, radius and colour token renames (same values), and `status_dot` (sizes of the existing dots). Contrast fixes (task 6.5) are decided by the check, not designed up front.
