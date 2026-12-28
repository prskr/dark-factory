# Design boards: show-starting-tasks

- Status: approved (2026-12-28)
- Tokens added: none
- Components added or changed: `Status badge` (page "Components"), new variant `Starting` with the tokens of `Queued`

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Details Overview / Desktop · starting again after a lost sandbox | `/tasks/<key>` | manual seed (not built): task DF-12 `running`, resume count 1 of `runs.maxAutoResumes` 3; run #1 ended `sandbox_lost`, run #2 `provisioning`; PR #41 and issue #7. Partial board: details only | 1440 |

## Decisions the specs don't carry

- "Now": 8 px dot in `status-queued-fg` (the dot of `Tone::Queued`), 8 px gap, text 14/500 in `text`. At the panel width of 320 px the text has 264 px and wraps to two lines (20 px each). The dot is centered on the whole text, as today (`items-center`). The text is never truncated.
- Status select: "starting" in lower case, like the other status names in the web UI. Older boards draw "Running" with a capital. The control keeps the size and look it has in the web UI; it gets no badge and no tone.
- Order of the properties: Status, Project, Persona, Branch, Resumes. The board leaves out "Created by" and "Parent"; their place does not change (after Branch, before Resumes).
- The row "Resumes" stays while the task is starting: "1 of 3 automatic" next to "attempt 2 of 4" in "Now".
- Badge: label "Starting" on the component, "starting" in the web UI; size and font of every other status badge, `status-queued-bg` / `status-queued-fg`.
- Runs: collapsed, as by default. The badge of a run card keeps the run state (`provisioning`), not "starting".
