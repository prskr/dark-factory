# Design boards: iter3-parent-questions

- Status: approved (2026-12-14: no new boards; by the user's decision the change uses the existing request card boards unchanged, and the new states are text in the card's existing meta line, described below)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Tasks - Questions / Question card · single choice | `/tasks/<key>`, `/requests` | reference for every question state of this change: pending (`Pending · Other closed`, meta line "Nov 26 10:41") and answered (meta line "Answered by Peter Kurfer · Nov 26 10:52"). Partial board: cards only | 1440 |
| Tasks - Questions / Phone · question cards (390) | `/requests` | reference for the 390 px layout of the same cards | 390 |
| Request Inbox / Requests · inbox | `/requests` | reference for the inbox: it lists the same `Request card` | 1440 |

## Decisions the specs don't carry

- No new element, colour or component. The addressee, the readdressed note and the agent decider are text in the card's existing meta line (the line that holds the time, 11 px, `color.faint`), placed before the time and separated by " · ", like "Answered by Peter Kurfer · Nov 26 10:52".
- Pending, addressed to the parent: "Asked DF-20 (ceo) · Nov 26 10:41". `DF-20` is a link (task page, or chat page for a chat; `color.accent-strong` like the header key); the persona in parentheses.
- Pending, addressed to humans: "Asked humans · Nov 26 10:41".
- Pending, readdressed: "Asked humans, parent DF-20 ended · Nov 26 10:41"; `DF-20` links as above. The inbox card shows the same line.
- Answered by the parent's agent: "Answered by DF-20 (ceo) · Nov 26 10:52", in place of the human name; `DF-20` links as above.
- Answered by a human: unchanged ("Answered by <name> · <time>").
- The answer actions (input of the kind and "Answer") are the same for every pending question, whatever the addressee.
- Phone (390 px): the meta line wraps like other text in the card; no layout change.
