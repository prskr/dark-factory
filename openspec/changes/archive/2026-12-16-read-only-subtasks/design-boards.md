# Design boards: read-only-subtasks

- Status: approved (2026-12-16)
- Tokens added: none
- Components added or changed: `section_marked` (`crates/df-web/src/components/lists.rs`), `section` with a right-aligned marker chip on the title row; `section` itself is unchanged
- Re-checked (2026-12-16) after the tech-debt tasks of design D11 were added: they change no UI.

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Details Overview / Desktop · overview, read-only subtask | `/tasks/<id>` | as Desktop · overview, base task; DF-23 created with `base_task: DF-20` and `read_only: true` (empty branch), `running`. Partial board: details only | 1440 |

## Decisions the specs don't carry

- The marker is the existing `chip` (`components/badges.rs`: `bg-sunk`, `text-muted`, `text-xs`, rounded-full), label "Read-only", right-aligned on the row of the "Now" label (`justify-between`); the status line stays on the row below.
- The Branch row is left out when `task.branch` is empty; the other property rows are unchanged.
- The Details header is unchanged (the app shows it only when the page has one tab, so the marker does not go there).
- No visual change: the `workspace.read_only_checkout` notice uses the generic transcript notice row (code and message); Done status, the hidden reset action and the composer (no new option) use existing views.
- Phone (390): same Now section in the details sheet; the chip stays on the "Now" row.
