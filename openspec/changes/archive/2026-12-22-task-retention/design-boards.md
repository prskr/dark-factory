# Design boards: task-retention

- Status: approved (2026-12-21)
- Rechecked: 2026-12-21, after `296437105` (TD-149 task 3.6 and out-of-scope tech debt entries): no UI scope added, boards unchanged
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Retention / Desktop · delete confirmation | `/tasks/<key>` | manual seed (not built): completed `DF-19` with completed subtasks `DF-21`, `DF-22`; Delete clicked. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · delete confirmation, exporting | `/tasks/<key>` | as Desktop · delete confirmation; "Export first" clicked, archive not complete. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · delete confirmation, export failed | `/tasks/<key>` | as Desktop · delete confirmation; the export ended with an error. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · export warning | `/tasks/<key>` | manual seed (not built): `DF-19`, Export clicked. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · task menu | `/tasks/<key>` | manual seed (not built): completed `DF-10`, task menu open. Partial board: header and menu | 1440 |
| Tasks - Retention / Desktop · task menu, delete disabled | `/tasks/<key>` | manual seed (not built): completed `DF-19` with running subtask `DF-21`, task menu open, pointer on Delete. Partial board: header, menu and tooltip | 1440 |
| Tasks - Retention / Desktop · deletion date | `/tasks/<key>` | manual seed (not built): completed `DF-10`, retention on, due in 4 days. Partial board: details only | 1440 |
| Tasks - Retention / Desktop · kept | `/tasks/<key>` | as Desktop · deletion date after "Keep". Partial board: details only | 1440 |
| Tasks - Retention / Desktop · deleted marker | `/tasks/<key>` | manual seed (not built): task with deleted parent `DF-19`, deleted subtask `DF-21`, subtask `DF-22`, deleted dependency `DF-23`, run 2 that created memory `m57`. Partial board: details only | 1440 |
| Tasks - Retention / Desktop · deleted task | `/tasks/<key>`, `/tasks?status=deleted` | manual seed (not built): deleted completed `DF-10` (PR #38) and deleted failed `DF-8` | 1440 |
| Tasks - Retention / Phone · delete confirmation | `/tasks/<key>` | as Desktop · delete confirmation. Partial board: dialog only | 390 |
| Tasks - Retention / Phone · deleted task | `/tasks/<key>` | as Desktop · deleted task | 390 |
| Chat - Retention / Archive · export and delete | `/chats` (archived chats modal) | manual seed (not built): archived chats; `DF-24-CHAT` selected, chat menu open | 1440 |
| Chat - Retention / Archive · deleted chats | `/chats` (archived chats modal) | manual seed (not built): deleted chats `DF-24-CHAT` and `DF-3-CHAT`, toggle on "Deleted" | 1440 |
| Chat - Retention / Archive · delete confirmation | `/chats` (archived chats modal) | archived `DF-3-CHAT`, Delete chosen in the chat menu. Partial board: dialog only | 1440 |
| Chat - Retention / Chat · export menu | `/chats` | active chat `DF-24-CHAT`, chat menu open. Partial board: header and menu | 1440 |
| Chat - Retention / Phone · deleted chat | `/chats` | deleted `DF-24-CHAT` | 390 |
| Config - Project retention / Settings · retention, admin | `/projects/<key>` (General tab) | admin; instance default 180 days, project `DF` with its own period of 30 days, completed `DF-1` and `DF-19` due in the next 7 days. Partial board: main column only | 1440 |
| Config - Project retention / Settings · retention, board member | `/projects/<key>` (General tab) | as above without the role `admin`. Partial board: main column only | 1440 |
| Config - Project retention / Settings · retention, save confirmation | `/projects/<key>` (General tab) | admin sets 30 days, Save clicked. Partial board: dialog only | 1440 |
| Config - Project retention / Phone · retention | `/projects/<key>` (General tab) | as Settings · retention, admin | 390 |

## Decisions the specs don't carry

- Project settings: the retention period is a group "Task retention" on the General tab, below "Agent runs" (the group pattern with separator and 15 px heading). Select "Delete closed tasks after" with "Instance default", "Own period" and "Never"; with "Own period" a days field "30 days" sits next to the select (below it on a phone). Hint: "Closed tasks and archived chats are deleted this many days after they were closed. Instance default: 180 days. A shorter period never deletes earlier than 7 days after saving."
- Due list "Due in the next 7 days": a bordered row per task (key in mono, title as link in `accent-strong`, due date in `status.limited.fg`, outline button "Keep" at the right; stacked on a phone). It is shown to every board member.
- Board member without `admin`: the select shows "Own period · 30 days" dimmed (60 % opacity, no chevron, no days field), hint "Only an admin can change the period. Instance default: 180 days."
- Save confirmation (only when the new period makes tasks due): "Delete after 30 days?", "7 tasks of project DF become due on 2026-12-28, 7 days from now. Nothing is deleted earlier. Tasks you keep are not deleted.", buttons Cancel and Save (primary accent).
- New design-workflow page rows: "Tasks - Retention", "Chat - Retention", "Config - Project retention" (already added to `docs/design-workflow.md`).
- Board stack notes: the boards show the app's own tokens only; none is new. "Desktop · deleted marker" draws the Memory section of a deleted run as plain text ("Created m57", link "Open in Memory tab"); the implementation keeps the run card's Memory component and drops the counts and "Show block".

- Archive modal: next to the title and count sits a toggle "Archived" / "Deleted" (30 px pills, active one filled `ink`). On "Deleted" the title reads "Deleted chats" and the count is the number of deleted chats. The chat bar shows the tabs and the meta line, then the borderless three-dot button (same as the task header); its menu lists Unarchive, Export and Delete (`failed`). There are no separate action buttons.
- Chat delete confirmation: "Delete <key>?", "Deletes <key>. This cannot be undone.", Removed ("Transcript, messages, artifacts, workspace, and each run’s detail text and summary."), Stays ("Topic, persona, key, run numbers, outcomes and times, and usage."), hint "“Export first” downloads <key>.zip before you delete.", buttons Export first / Cancel / Delete. States exporting and export failed look like the task dialog.
- Deleted chat page: topic (20 px, weight 600), meta line "<persona> · <key> · archived <date>", then the banner; no tabs, no actions. The same pane is the phone page.
- Chat header of an active chat: three-dot menu with the single item "Export"; no Delete and no Unarchive.

- Task menu: a borderless three-dot button (22 px bold dots, `text` colour) at the right end of the task header opens a 200 px menu with "Export" (download icon), "Reset workspace" (rotate icon) and "Delete" (trash icon, `failed`). The header has no PR button on any board. "Reset workspace" leaves the status select (spec delta `task-ui`, "Reset workspace action"); the old boards of "Tasks - Status" still show it there until the implementation.
- Delete in the menu while a subtask runs: the item is dimmed and a dark tooltip "DF-21 is still running" sits left of it.
- Block "Retention" in the details, below Properties: small label RETENTION, then one row with the state text (left, wraps, vertically centred) and a 32 px outline button ("Keep" or "Remove exemption"). "Will be deleted on <date>" is in the `status.limited.fg` tone, "Kept; not deleted automatically" in `text`. The block is absent when retention does not apply.
- Deleted marker: a pill (`sunk` background, `faint` 11 px text "deleted", full radius) after the link title; the title of a deleted link is `muted`, not the link colour. A live link stays `accent-strong`.
- Deleted task page: the banner is a `sunk` box with a border and 12 px radius on top of the transcript column, text 14 px weight 500; the list is on the Deleted chip with rows showing the final status badge and the deletion date ("Dec 14") instead of the time. No rename button, status select, composer or task menu. Run cards show no detail text.
- Phone: the delete confirmation drops the "Open" and "Export" links of subtask rows (the row is one link in `accent-strong`); the deleted task page has a plain header (key, Completed badge), the title, the banner, the PR link and the run list.

- Delete confirmation, 552 px wide dialog: title "Delete <key>?", body "Deletes <key> and its subtasks. This cannot be undone.", block "Removed" (transcript, messages, artifacts, workspace, description, completion summary, status line, PR body, and each run's detail text and summary), block "Stays" (title, status, PR link, run numbers, outcomes and times, and usage), block "Deleted with it" (one row per subtask: key in mono, title, links "Open" and "Export" in `accent-strong`), hint "“Export first” exports <key> only, not its subtasks.". The block "Deleted with it" is absent for a task without subtasks.
- Buttons of the confirmation: "Export first" (outline, download icon, left), then Cancel (outline) and Delete (danger outline, `failed`) right-aligned. The labels of Cancel and Delete are centred.
- While the export runs: the label reads "Exporting…", "Export first" and Delete are dimmed (Delete disabled), the hint reads "Preparing <key>.zip. Delete is enabled when the download is complete."
- Export failed: the hint is replaced by "Export failed. Nothing was deleted. Press “Export first” to try again." in `failed`; "Export first" is enabled again and Delete is enabled (the board member can still delete without an archive).
- Export warning: dialog "Export <key>?", body "The archive contains everything the transcript and artifacts contain, including secrets that were pasted or printed. No import is promised: the format is versioned, but there is no way to read an archive back into Dark Factory.", buttons Cancel and Download (primary accent button).
