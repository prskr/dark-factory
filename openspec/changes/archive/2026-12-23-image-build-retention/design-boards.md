# Design boards: image-build-retention

- Status: none needed (2026-12-23: the only view is the existing build page; its new texts reuse styles the page already has)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|

Nearest existing board: Config - Image build page / Build page · failed, succeeded with dropped log.

## Decisions the specs don't carry

- Log deleted: inside the log box (`bg-sunk`), the line "Log deleted on <time>." in the style of the empty-log placeholder (`font-sans text-muted`), replacing the lines and the "Earlier output dropped" note. The "Wrap lines" switch is not rendered (design D8).
- Image row notes: the image name stays as it is; "Deleted on <time>" or "Not deleted: <error>" goes on its own line below it as `block text-sm text-muted` (sans, not mono), so a long image name and the note don't wrap into each other in the details column. Both notes use the same style; neither is red.
- Times use `short_time` (`Dec 20 04:05`), like the other times of the page.
- Phone (390 px): no change beyond the above; the details column sits above the log as today.
