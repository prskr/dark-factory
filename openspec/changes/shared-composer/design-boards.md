# Design boards: shared-composer

- Status: approved (2026-12-29)
- Page: "Tasks - Composer" (new). It holds the boards of this change only. The boards of today's three boxes stay as they are until the change is built (task 7.4).
- Tokens added: none
- Components added or changed: none. The tabs are instances of `Field tabs`.

## Boards

All boards are partial: the message box with its panel, or the dialog without the page behind it.

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Composer / Desktop · message box, empty | `/tasks/<key>` | task `waiting` | 1440 |
| Tasks - Composer / Desktop · message box, text | `/tasks/<key>` | as above, three lines of Markdown typed, focus in the box | 1440 |
| Tasks - Composer / Desktop · message box, preview | `/tasks/<key>` | as above, "Preview" selected | 1440 |
| Tasks - Composer / Desktop · message box, made higher | `/tasks/<key>` | as with text, handle dragged to a text field of 240 px | 1440 |
| Tasks - Composer / Phone · message box, empty, turn running | `/tasks/<key>` | task `running` | 390 |
| Tasks - Composer / Phone · message box, text | `/tasks/<key>` | as on the desktop | 390 |
| Tasks - Composer / Phone · message box, preview | `/tasks/<key>` | as on the desktop | 390 |
| Tasks - Composer / Phone · message box, room for later controls | not built by this change | attach button, effort and mode of the three open proposals; only checks the room | 390 |
| Tasks - Composer / Desktop · new chat | `/chats?project=DF` | "New chat" clicked, Grace chosen, message typed | 1440 |
| Tasks - Composer / Desktop · new chat, persona list | `/chats?project=DF` | as above, persona picker open | 1440 |
| Tasks - Composer / Desktop · new task | `/tasks` | new-task action clicked | 1440 |
| Tasks - Composer / Desktop · new task, issue and branch | `/tasks` | as above, description typed, issue 7 and branch `renovate/serde-1.x` entered | 1440 |
| Tasks - Composer / Phone · new chat | `/chats?project=DF` | as on the desktop | 390 |
| Tasks - Composer / Phone · new chat, persona list | `/chats?project=DF` | as on the desktop | 390 |
| Tasks - Composer / Phone · new task | `/tasks` | as on the desktop | 390 |
| Tasks - Composer / Phone · new task, issue and branch | `/tasks` | as on the desktop | 390 |

## Decisions the specs don't carry

- Box: radius 16 px, border `border`, with focus inside `border-strong`. Padding 12 px left and right.
- Handle: a grip of 32 x 4 px in `border-strong`, centered on the top border. The whole top edge takes the pointer.
- First row: 36 px high in the dialogs, 32 px in the message box, on a phone 44 px. The project is on the left (a new chat shows only its name, a new task the picker), then the tabs, then the close button. The message box has only the tabs, right-aligned.
- Highlighting: the markers `**`, `-` and backticks in `faint`, bold text in weight 600, inline code in JetBrains Mono 14 px on `sunk`. The other text keeps the font of the plain field. The phone boards show the plain field.
- Chips of issue and branch: `accent-soft` with `accent-strong` text, 32 px high, 8 px above the toolbar; on a phone 44 px, one below the other when they don't fit on one row.
- Text field: 16 px text, 24 px lines, 8 px above and below. One row is 40 px, five rows are 136 px.
- Toolbar: 44 px high, 8 px between the controls. "Task options" is 36 px, on a phone 44 px.
- Persona button: avatar, display name and chevron, at every width. The harness is only in the list.
- Persona list: avatar, name, and below it harness and model in 12 px `muted`. The chosen entry has the fill `accent-soft` and a check mark. The radio buttons stay in the markup for the keyboard and are not visible. Rows are 48 px, on a phone 52 px. The list opens above the toolbar, right-aligned inside the box, 352 px wide; on a phone it has the width of the toolbar.
