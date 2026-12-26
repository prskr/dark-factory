# Design boards: subtask-closing-and-deadlocks

- Status: approved (2026-12-25)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Subtasks / Desktop · mark done confirmation | `/tasks/<id>` | DF-30 `waiting`; DF-33 `running` without PR, PR of DF-34 closed without a merge, forge gives no answer for the PR of DF-35; "Mark done" pressed. Partial board: dialog only | 1440 |
| Tasks - Subtasks / Desktop · mark done confirmation, unknown only | `/tasks/<id>` | forge unreachable; only subtask DF-31 of DF-30 `in_review` with PR; "Mark done" pressed. Partial board: dialog only | 1440 |
| Tasks - Subtasks / Phone · mark done confirmation | `/tasks/<id>` | as Desktop · mark done confirmation. Partial board: dialog only | 390 |

## Decisions the specs don't carry

- The dialog is the existing confirmation dialog of "Reset workspace" (480 px, `bg-panel`, title 18/600, body 14/400): title, then the "Cancels …" line, then the "… stays open …" line, each only if its list is not empty; no hint line.
- Buttons: "Keep task" secondary, "Mark done" primary (ink fill), not danger: the task itself is not destroyed. No icons, like the other confirmation dialogs. Desktop: right-aligned, "Keep task" left of "Mark done". Phone: full width, stacked, "Mark done" on top.
- Keys in both lines are plain text, not links.
- No visual change: "Done parent with a waiting subtask" (existing needs-you dot, struck-through title and status line); the busy "Mark done" menu item while the request runs uses the existing disabled item style (`cursor-not-allowed text-faint`).
