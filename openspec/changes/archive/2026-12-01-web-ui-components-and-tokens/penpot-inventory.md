# PenPot inventory: web-ui-components-and-tokens

- Status: complete (2026-11-30, read through the PenPot MCP, read only, file "App Design").
- Token sets: `light` and `dark`, 56 tokens each, all of type `color`. There are no typography, radius, shadow, spacing or font tokens, and the file has no library colours or typographies. The type and radius tokens of design D6 therefore keep their names.

## Colour tokens (sets `light` / `dark`)

| PenPot token | Light | Dark | CSS token after the rename | Value in `input.css` |
|---|---|---|---|---|
| `color.app` | `#FAFAF9` | `#0C0A09` | `app` | same |
| `color.panel` | `#FFFFFF` | `#1C1917` | `panel` | same |
| `color.sunk` | `#F5F5F4` | `#292524` | `sunk` | same |
| `color.border` | `#E7E5E4` | `#2E2A27` | `border` (was `line`) | same |
| `color.border-strong` | `#A8A29E` | `#57534E` | `border-strong` (was `line-strong`) | same |
| `color.text` | `#1C1917` | `#F5F5F4` | `text` (was `ink`, text and focus ring) | same |
| `color.muted` | `#57534E` | `#D6D3D1` | `muted` | same |
| `color.faint` | `#6B6560` | `#A8A29E` | `faint` | same |
| `color.ink` | `#1C1917` | `#F5F5F4` | `ink` (fills; was `ink`) | same |
| `color.on-ink` | `#FAFAF9` | `#1C1917` | not in code (fills use `text-panel`) | n/a |
| `color.accent` | `#00FF41` | `#00FF41` | `accent` | same |
| `color.on-accent` | `#0C0A09` | `#0C0A09` | `on-accent` (unchanged) | same |
| `color.accent-soft` | `#DCFCE7` | `#052E16` | `accent-soft` (unchanged) | same |
| `color.accent-strong` | `#00691A` | `#5CFF8A` | `accent-strong` (was `accent-text`) | same |
| `color.rail` | `#1C1917` | `#000000` | `rail` | same |
| `color.rail-active` | `#292524` | `#292524` | `rail-active` (was `rail-hover`, the hover and active fill) | `#292524` / `#1c1917` |
| `color.selected` | `#F0FDF4` | `#292524` | not in code (the selected row uses `accent-soft`) | n/a |
| `color.agent-bg` | `#1C1917` | `#E7E5E4` | `agent-bg` (was `bubble-agent`) | same |
| `color.agent-fg` | `#FAFAF9` | `#1C1917` | `agent-fg` (was `on-bubble-agent`) | same |
| `color.me-bg` | `#ECEBE9` | `#292524` | `me-bg` (was `bubble-me`) | `#e7e5e4` / `#44403c` |
| `color.avatar-me` | `#E7E5E4` | `#44403C` | not in code as its own token | n/a |
| `color.failed` | `#B91C1C` | `#FCA5A5` | `failed` (was `danger`) | same |
| `color.status.<tone>.bg` / `.fg` | | | `status-<tone>-bg` / `-fg` | tones: running, waiting, queued, completed, failed, limited, review |
| `color.status.running.dot` | `#0284C7` | `#38BDF8` | not in code (dots use `Tone::dot_class()`) | n/a |
| `color.avatar.<n>.bg` / `.fg` | | | `avatar-<n>-bg` / `-fg` | n = 1 to 8 |
| `color.code.bg`, `.text`, `.keyword`, `.string`, `.function`, `.comment` | | | not in `input.css` (editor theme in `editor/markdown-editor.ts`) | n/a |
| `color.code-on-agent` | `#44403C` | `#D6D3D1` | `code-on-agent` (unchanged) | same |

Values differ in a few places between PenPot and `input.css` (`me-bg`, `rail-active` dark, the dark status and avatar backgrounds). This change renames; it doesn't change values.

## Tokens without a PenPot counterpart (code only, keep their names)

`raised` (the lifted fill of the egress graph nodes), `fab-shadow` (the shadow of the floating create button), `danger-soft`, `rail-ink`.

## Variant sets of the Components page

| Component | Properties | Variants |
|---|---|---|
| `Button` | Style, Icon | Primary/None, Primary/Plus, Secondary/None, Ink/None, Danger/None |
| `Profile menu` | none | main component |
| `Request card` | Kind, State, Size | Create issue (Pending, Approved, Denied; Desktop, Pending Phone), Question (Pending, Answered, Closed; Desktop and Phone), Approval (Pending, Approved, Denied; Pending Phone), Push check exception (Pending; Desktop and Phone) |
| `Task row` | State, Sub | Selected/Yes, Selected/No, Default/Yes, Default/No, Pending/No |
| `Field tabs` | Active | Write, Preview |
| `Bottom bar` | Active | Chats, Requests, Tasks, Projects |
| `Status badge` | Status | Awaiting dependencies, Cancelled, Blocked, In review, Running, Waiting, Queued, Completed, Failed, Rate limited |
| `Answered option` | Mark | Circle, Square, None |
| `Icon button` | Icon, Size, State | 21 variants: Icon (Maximize, Pencil, Close, Trash, PanelRight, ChevronLeft, Ellipsis, List, PullRequest, Issue), Size (Desktop, Phone), State (Default, Hover) |
| `Settings nav` | Active | Projects, Personas, Credentials, Model providers, Egress rules, MCP servers (a second, empty set with the value `Value 5` also exists) |
| `Question option` | Control, State | Radio/Off, Radio/On, Checkbox/Off, Checkbox/On |
| `Rail` | Active | Chats, Requests, None, Tasks, Settings, Network traffic |
| `Tab` | Style, State | Boxed (Focus, Inactive, Active), Underline (Active, Inactive), Side (Active, Inactive); layers `label` (Active `color.text`, Inactive `color.muted`, Inter 14), `count` (Inter 13, `color.faint`) and `marker` (2 px, `color.accent-strong`, Active only). The details tabs and the archive link tabs are Underline |
| `Create button` | none | main component |
| `Artifact type badge` | none | main component |

16 components in the local library, 13 variant sets and 3 single components.

## Smaller drawings

- `subtasks chip` of `Task row` (layer `count`, "3/5"): stroke `color.border`, no fill, radius 999, padding 7/1, JetBrains Mono 11 `color.muted`. It exists on the `Task row` board.
- "Archived chats" row (Chat boards): label Inter 13 `color.muted`, count Inter 13 `color.faint`, no pill.
- Dots: the details boards draw an 8 px `status dot` (ellipse) and 12 px circles in the strip. `Status badge` and `Task row` hold no dot shape. The 10 px needs-you dot comes from the approved `task-list-tree` boards; the 6 px size inside a badge is today's code and stays.
