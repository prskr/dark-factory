# Design boards: acp-context-usage-bar

- Status: approved (2026-12-18)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Context usage / Run details · context bar | `/tasks/<key>`, `/chats/<key>` | run #8 `running`, 142000 of 200000 (71%); run #7 `completed`, 180000 of 200000 (90%); factory minion without bar. Partial board: Runs section only | 1440 |
| Tasks - Context usage / Run details · context bar colours | `/tasks/<key>` | four runs at 98k/200k (49%), 100k/200k (50%), 190k/200k (95%), 210k/200k (100%, window exceeded). Partial board: context block only | 1440 |
| Tasks - Context usage / Phone · details sheet, context bar | `/tasks/<key>` | as Tasks - Memory / Run details · memory section, run #8 at 142000 of 200000; details sheet open. Partial board: Runs section only | 390 |

## Decisions the specs don't carry

- Placement: last part of the usage block of a run card: after the token table and the "N requests without usage" line, before the memory divider. Same gap as the other parts of the card (8 px).
- Block: a row with "Context" (Inter 12/500, `text-muted`) on the left and the value (JetBrains Mono 12/400) on the right (`justify-between`), 4 px gap, then the bar over the full card width.
- Bar: track 6 px high, fully rounded, `bg-border`; fill rounded, width = percent (capped at 100).
- Fill colour: below 50% `faint` (light `#6B6560`, dark `#A8A29E`); from 50% `status-limited-fg` (light `#9A3412`, dark `#FED7AA`); from 95% `failed` (light `#B91C1C`, dark `#FCA5A5`).
- Value text: `text-muted` below 50%; from 50% the fill's colour. Light warning and danger look alike in the bar alone; the tinted text keeps them apart.
- A run without a value renders nothing (no empty track, no "Context" label). The factory minion block never shows a bar.
