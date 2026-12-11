# Design boards: iter6-agent-memory

- Status: approved (2026-12-10)
- Tokens added: none
- Components added or changed: none

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Project memory / Memory · tab | `/projects/<key>?tab=memory` | project `DF`, login as admin; memories `m55` (project, replaced by DF-40 run 1, created by DF-12-CHAT run 4), `m57` (persona `linus`, DF-31 run 2), `m42` (project, pinned, Peter Kurfer), `m53` (persona `woz`, edited by Peter Kurfer, created by DF-12-CHAT run 3) | 1440 |
| Config - Project memory / Memory · empty | `/projects/<key>?tab=memory` | project without memories. Partial board: main column only | 1440 |
| Config - Project memory / Memory · memory off | `/projects/<key>?tab=memory` | as Memory · tab; "Memory on" switched off. Partial board: main column only | 1440 |
| Config - Project memory / Memory · edit | `/projects/<key>?tab=memory` | as Memory · tab; row `m55` clicked; editor bundle embedded. Partial board: modal only | 1440 |
| Config - Project memory / Memory · new, secret found | `/projects/<key>?tab=memory` | "New memory" clicked, summary "Deploy key for the staging cluster", content with an OpenSSH private key, "Create" clicked. Partial board: modal only | 1440 |
| Config - Project memory / Memory · delete confirmation | `/projects/<key>?tab=memory` | as Memory · edit; "Delete" clicked. Partial board: dialog only | 1440 |
| Config - Project memory / Phone · project settings page, memory | `/projects/<key>?tab=memory` | as Memory · tab | 390 |
| Config - Project memory undo / Memory · run filter | `/projects/<key>?tab=memory&run=<run id>` | run 1 of `DF-40` (persona `linus`) created `m60`, replaced `m55`, deleted `m50` (persona scope). Partial board: main column only | 1440 |
| Config - Project memory undo / Memory · undo confirmation | `/projects/<key>?tab=memory&run=<run id>` | as Memory · run filter; "Undo memory changes of this run" clicked. Partial board: dialog only | 1440 |
| Config - Project memory undo / Memory · undo result, skipped | `/projects/<key>?tab=memory&run=<run id>` | as Memory · run filter, plus run 1 of `DF-41` replaced `m55` later and the persona scope of `linus` filled to 200; undo confirmed. Partial board: main column only | 1440 |
| Tasks - Memory / Run details · memory section | `/tasks/<key>`, `/chats/<key>` | run that got 1 pinned and 2 indexed memories, created `m57` and deleted `m50`. Partial board: Runs section only | 1440 |
| Tasks - Memory / Run details · memory block | `/tasks/<key>`, `/chats/<key>` | as Run details · memory section (block of DF-31 run 2); "Show block" clicked. Partial board: modal only | 1440 |
| Tasks - Memory / Transcript · memory loaded | `/tasks/<key>` | run 2 with a memory-loaded event (1 pinned, 37 in index). Partial board: transcript only | 1440 |
| Tasks - Memory / Phone · details sheet, memory | `/tasks/<key>` | as Run details · memory section; details sheet open. Partial board: Runs section only | 390 |

## Decisions the specs don't carry

- The Memory tab has no "Save project" button in the page header; the switch saves on change, the modal saves memories.
- Row line 1: summary (14/500). Line 2: scope badge, author line, `· <date>`, id in mono (`faint`), pin marker last (pin icon and "Pinned" in `accent-strong`). Chevron right at the row end. On phones the author line moves to a third line.
- Scope badge: "Project" in `sunk`/`muted`; a persona badge shows the persona name in that persona's avatar colours (`avatar.N.bg`/`.fg`).
- Author line: plain text in `muted`, task key and "run <n>" as separate links in `accent-strong`.
- Toolbar: search (320 px) "Search summary and content", selects "Scope: All" and "Author: All" (150 px), checkbox "Pinned only", count "<n> memories" right-aligned in `faint`.
- Memory off: an amber notice (`status.waiting` bg/fg) under the switch; the list and "New memory" stay.
- Memory modal: 896 px wide. Edit has the form (536 px) on the left and the history column (`sunk`) on the right; New has the form at full width and no history. Footer: Delete (danger, trash icon) left, Cancel and Save (or Create) right.
- Content field of the modal: no Editor/Preview switch, only the "Highlighting" switch. Markdown markers and HTML comments in `muted`, headings semibold at body size. Turn font ligatures off (`font-variant-ligatures: none`): JetBrains Mono draws `<!--` and `-->` as arrows, which hides characters.
- Secret scan error: the field border turns `failed` and the error line sits between the field and its hints.
- Run filter: a chip "Run: <task key> run <n>" with a clear button sits in the toolbar. Between toolbar and list, a `sunk` panel names the run and its counts ("Created 1, replaced 1, deleted 1.") and holds the secondary button "Undo memory changes of this run".
- Rows under the run filter start line 2 with an action badge: Created (`status.completed`), Replaced (`status.running`), Deleted (`status.failed`). A deleted memory shows its last summary in `muted`.
- Undo confirmation: the danger button says "Undo <n> changes" (undo icon); the cancel button "Keep changes".
- Undo result: an amber notice (`status.waiting`) above the run panel, title "<k> of <n> memory changes undone, <s> skipped", then one line per skipped memory: id (mono), summary, "Skipped: changed later by <actor>." or "Skipped: scope full, <scope> holds <limit> memories.". Rows get a trailing badge "Undone" (`status.completed`) or "Skipped" (`status.waiting`).
- The run filter is a query parameter of the tab (`?tab=memory&run=<run id>`), so "Open in Memory tab" on the run view is a plain link.
- Run view: the Memory part sits inside each run card, after the usage, separated by a divider. Head "Memory" (12/500 `muted`) with "Show block" right-aligned; the counts line; "Changed" with one line per memory (action badge, id in mono `faint`, summary); "Open in Memory tab" last.
- Block modal: 720 px, title "Memory block of <task key> run <n>", subtitle with the counts, the block in mono 12 on `sunk`, wrapped, no Markdown rendering; close button only.
- "Memory on" switch: reuse the markup of `linear_history_row` in `crates/df-web/src/config_pages/push_policy.rs` (checkbox with `role="switch"`, `aria-labelledby`, `aria-describedby`); the board draws that look.
- Secret scan error: the masked match is the output of the existing mask (first 4 characters, the rest `*`; `mask()` in `df-gateway` `git/secret_rules.rs`, moved to `df-core` by task 1.1), unchanged.
- Toolbar: it wraps when it gets too narrow. With the run chip it no longer fits in one line at 1024 px; the board "Memory · run filter" omits the count for that reason, but the count stays ("Tab controls").
- Phone (390 px): "New memory" full width and 48 px high, search full width, the "Scope" and "Author" selects side by side, "Pinned only" and the count in one row.
- Transcript: the memory-loaded indicator looks like a tool-call row (book icon, text in `muted`, link right-aligned) between two separators, right after the run separator.
