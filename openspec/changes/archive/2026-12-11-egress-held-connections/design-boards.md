# Design boards: egress-held-connections

- Status: none needed (one hint line on the existing pending `network-access` card, "Request Inbox / Requests · deny always"; existing text and icon styles, no new token)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|

## Decisions the specs don't carry

- Position: a line of its own in the card body, below "Blocked N times in this run. Raised by …" and above the approval form. Only on pending `network-access` cards.
- Text: "The agent is waiting · 0:47", 12 px, weight 500, colour `muted`, with a leading 14 px Lucide `hourglass` icon. The `m:ss` part uses `tabular-nums` so the line does not jitter while it counts down.
- States: hidden without `held_until` or once the deadline has passed; the rest of the card is unchanged in every state.
- Same line in the transcript and the inbox, desktop and phone (it wraps on phone).
