# Design boards: iter3-routines

- Status: approved (2026-12-14)
- Tokens added: none
- Components added or changed: `Rail` (entry Routines below Requests in every variant, new variant `Active=Routines`); `Bottom bar` (new item Routines, new order Requests, Tasks, Chats, Routines, Projects with a larger Chats in the middle, icons in 24 px boxes, new variant `Active=Routines`)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Components / Rail · Active=Routines | `/routines` | any. Component only | 1440 |
| Components / Bottom bar · Active=Routines | `/routines` | any. Component only | 390 |
| Config - Routines / Routines · list | `/routines` | manual seed (not built): DF "Nightly deps" (CEO, `0 2 * * *` Europe/Berlin, last created DF-41), DF "Stale Renovate PRs" (CEO, `0 8 * * 1` UTC, last skipped, DF-37 open), WEB "Weekly report" (Grace, `30 17 * * 5` Europe/Berlin, disabled, last created WEB-12), WEB "Docs link check" (Grace, `0 6 1 * *` UTC, never fired) | 1440 |
| Config - Routines / Routines · new, next-firing preview | `/routines/new` | projects DF and WEB, persona CEO; schedule `0 2 * * *`, timezone `Europe/Berlin` entered. Partial board: modal only | 1440 |
| Config - Routines / Routines · edit, invalid schedule | `/routines/<id>/edit` | as Routines · list; "Nightly deps" saved with schedule `every night`. Partial board: modal only | 1440 |
| Config - Routines / Routines · delete confirmation | `/routines` | as Routines · list; Delete of "Nightly deps" clicked. Partial board: dialog only | 1440 |
| Config - Routines / Phone · routines list | `/routines` | as Routines · list | 390 |
| Config - Routines / Phone · new routine | `/routines/new` | as Routines · new, next-firing preview | 390 |
| Config - Routines / Desktop · created by a routine | `/tasks/<id>` | DF-41 (persona CEO) created by routine "Nightly deps", which exists. Partial board: details Properties only | 1440 |
| Config - Routines / Desktop · created by a deleted routine | `/tasks/<id>` | as above after "Nightly deps" was deleted. Partial board: details Properties only | 1440 |
| Empty states / Empty · no routines | `/routines` | no routine | 1440 |

## Decisions the specs don't carry

- Rail: Routines uses the Lucide icon `calendar-clock` (16 px in the 44 px button, stroke 1.8), directly below Requests and above Network traffic. The empty state uses the same icon.
- `/routines` is a rail section, not a settings page: no settings sidebar; the page header has the title with the routine count, a one-line subtitle ("Routines create a task on a cron schedule. A firing is skipped while the routine's last task is still open.") and the primary action New routine on the right.
- Project filter: a select "All projects" (200 px) right-aligned in the toolbar above the table; full width on phones.
- Table column widths at 1440 px: Routine 230, Project 80, Schedule 200, Enabled 90, Next firing 150, Last firing 150, Last outcome 196, actions 200 (right-aligned); rows 60 px.
- The cron expression is set in the mono font, the timezone below it in 12 px `faint`; the persona below the name in 12 px `faint`.
- Next and last firing are shown in the routine's own timezone, as "Dec 15, 02:00" (year only in the form preview).
- Last outcome: "created" / "skipped:" and "still open" in `muted`, the task key in `accent-strong`, weight 500, as the link. Empty cells show "—" in `faint`; a routine that never fired shows "Never".
- Enabled in the list is the switch of `memory_tab.rs` ("Memory on": 36×20, `border-strong` off, `accent-strong` on, `panel` knob); it saves on change and re-renders the row. In the form, Enabled is a checkbox with the help "A disabled routine doesn't fire on its schedule. Run now still works."
- Run now is a secondary text button; Edit and Delete are `Icon button` instances (Pencil, Trash); Size Phone on phones.
- Form order: Project | Persona (one row), Name, Prompt (textarea, about 5 lines, help "The description of every task this routine creates."), Schedule | Timezone (one row; helps "Five fields: minute, hour, day of month, month, day of week." and "IANA time zone, for example UTC or America/New_York."), Next firing (read-only box on `sunk`, "Tue, Dec 15, 2026, 02:00 (Europe/Berlin)", "—" while the schedule is invalid), Enabled. Two-field rows stack on phones; the form is a full-height sheet there.
- Edit: Project is read-only (`sunk` background, no chevron, `muted` text), because it is fixed after creation.
- Delete dialog body: "The routine stops firing and is removed. Tasks it already created stay and keep "Routine · Nightly deps" as creator."
- Phone list: no New routine button in the header; the floating `Create button` (56 px, 16 px from the right edge and above the bottom bar) creates the routine. One card per routine (name 15/600 with the switch on the right; "DF · CEO"; cron and timezone; "Next Dec 15, 02:00 · Last Dec 14, 02:00"; outcome; Run now left, Edit and Delete right).
- Phone bottom bar, in this order: Requests, Tasks, Chats, Routines, Projects. Chats sits in the middle and is a bit larger: 86 px wide, 18 px icon, 13 px label; the others are 72 px wide with a 16 px icon and a 12 px label (at 390 px, 8 px side padding). Every icon sits in a 24 px box, so all labels share one baseline; the Requests count badge is placed over the top right corner of its icon, outside the flow. Routines uses the `calendar-clock` icon and is marked as current on `/routines`. The floating create button keeps the bar independent of an odd or even item count. The rail keeps its own order.
- Task details: in "Routine · Nightly deps" only the routine name is underlined as the link (like the task key in "DF-19 · CEO"); without the routine, nothing is underlined.
