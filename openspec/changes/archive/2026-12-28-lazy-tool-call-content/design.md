# Design

## Context

Motivation: see `proposal.md`. How it works today (checked on `main`, ca8ad981):

- `render_item` (`crates/df-web/src/transcript/mod.rs`) builds the content of a tool call with `tool::blocks`, and `tool_row` (`crates/df-web/src/components/transcript.rs`) puts it into a closed `<details>`. Nothing is cached.
- `render_transcript` serves the task page, the chat page, the archived chat (`crates/df-web/src/chat_pages/archive.rs`), and once a page with a cursor from before the transcript items (`Start::Legacy` in `crates/df-web/src/sse.rs`).
- The live stream appends a new item and morphs a changed one (`item_partial`); the first call of a streak appends its whole group (`render_group`). It also knows which case it has after a reconnect (`since_start`). The morph keeps the `open` attribute (`HTMX_CONFIG` in `crates/df-web/src/layout.rs`).
- The server does not know which rows a reader has open.

## Goals / Non-Goals

**Goals:** a page view and a new row cost no highlighting for tool calls. An opened row behaves as it does today once its content is there.

**Non-Goals:**

- Cheaper live updates of changed calls: they cost what they cost today. Rejected, no measured problem.
- A span with phase totals for the loaded content: its `http.request` span is enough (D6). Rejected.

## Decisions

### D1: One endpoint per tool call

`GET /tasks/{key}/tool-calls/{item}` and `GET /chats/{key}/tool-calls/{item}`, one handler in the new file `crates/df-web/src/task_pages/tool_call.rs`. `{item}` is the id of the stored item, the number in the row's DOM id `item-<id>`.

- `content_task_by_key` gives the access rules, `404` for a wrong section and `410` for a deleted task or chat, as for the stream, the artifacts and the memory block. An archived chat is served like any other chat.
- `df_db::task_views::transcript_item` reads the one item and already filters by task. No new query.
- The answer is an HTML fragment: the locations, the blocks and the note "Truncated", from the same function that fills a changed row (D3).
- A request that does not come from htmx is redirected to the page of the task or chat, as for the memory block.

### D2: A button in the row loads the content

The panel of a row without content holds one button. The row needs no script of its own:

```html
<button type="button" hx-get="/tasks/DF-31/tool-calls/42" hx-swap="outerHTML" hx-sync="this:drop"
        hx-trigger="toggle[target.open] from:'closest details', click">…</button>
```

- `toggle` fires for touch, mouse and keyboard. The answer replaces the button, so a loaded row has nothing left that could load again.
- While the request runs, htmx sets the class `htmx-request` on the button. CSS then shows "Loading…" instead of "Load content".
- After a failure the button is still there. The toasts exist already: `htmxErrors.ts` for no answer, the middleware `htmx::error_answers` for an error status.
- Pressing the button moves the focus to the row's `<summary>` with a short inline `x-on:click`, because the button disappears when the content arrives.
- The panel gets `aria-live="off"`. The transcript is a live region (`role="log"`), and the loaded text would otherwise count as an addition to it.

Checked with the pinned htmx 4.0.2 and the page's `HTMX_CONFIG` in Chromium on 2026-12-27: loading by click and Enter, no request on reopening, retry by button and by reopening after a lost connection and after a 500, and the three cases of D3. `from:closest details` without quotes does not work.

### D3: New rows come without content, changed rows with it

| What the server sends | Tool call content |
|---|---|
| Page, archived chat, whole transcript for an old cursor | no |
| Live: new row, new group (`render_group`) | no; a new row is always closed |
| Live or after a reconnect: changed row (morph) | yes, as today |

The server decides with `Change::added`, which it has already. So:

- **Open row:** the morph replaces the old content with the new content. There is no second request and no empty state.
- **Closed row:** it now has its content, and opening it needs no request.
- **Load on its way while the change arrives:** the morph removes the button. htmx drops an answer whose target is no longer in the page, so old content cannot replace new content.
- **Reconnect after a long time:** calls that are new since then arrive without content. Only calls that the page already had and that changed carry it. Today all of them do.
- **Old cursor:** the page gets the whole transcript once, without content. Only pages from before the transcript items are affected. If a row stayed open, it shows the button "Load content".

*Alternative:* send changed rows without content too, and let an open row load again. Rejected: each update of a running call would replace the text with "Loading…" and need one more request.

*Alternative:* protect the panel from the morph and tell it to reload. Rejected: needs a revision in the row and a script.

### D4: Render functions

`render_transcript` and `render_group` take the path of the task or chat (`item_path`) and always render tool calls with the button. `render_item` takes what to put into the panel: the button with that path, or the content. Only the morph in `item_partial` asks for the content. The title of a row stays as it is; the `create_task` title still reads the call's input and result (`delegation_title`).

### D5: Tool calls need JavaScript

The specs promise that Markdown renders without JavaScript (`markdown-rendering`, "Diagrams without JavaScript"), and the output of a tool call is Markdown. Today only a single call can be read without JavaScript. A group of two or more stays closed, because Alpine opens it (`x-data` in `tool_group`, `[data-group-items]` in `crates/df-web/styles/input.css`).

Decision: the spec no longer promises it for tool calls. Agent messages stay readable without JavaScript. ADR-0047 gets an amendment; a new ADR is not needed, because the change is easy to reverse.

*Alternative:* a link instead of the button, with a full page for each call. Rejected: one more page to build and test, for a case that works only partly today.

### D6: Measuring

- `transcript.render` stays as it is. Its `highlight.secs` now shows only the visible messages and the thoughts.
- The load of one call is an `http.request` span with the route `/tasks/{key}/tool-calls/{item}`. The DEBUG spans `syntax.highlight` below it name the language and size.
- `docs/content/observability/telemetry.md` explains both.

**Before** (dev environment, Peter Kurfer, 2026-12-27, task 1.1, task `DF-101`): `transcript.render` duration 2.15 s, `highlight.secs` 1.9307, `markdown.secs` 0.0699, `diff_line.secs` 0.0018, `diff_word.secs` 0.0011, `transcript.html_bytes` 9,056,454. Stored size per kind (`SELECT kind, count(*), sum(octet_length(payload::text)) ... GROUP BY kind`): `tool_call` 349 items, 2,300,661 bytes; `thought` 181, 336,719; `agent_message` 29, 48,910; `user_message` 6, 5,063; the rest under 2 KiB each. Tool calls hold clearly more text than agent messages (47x), and more than everything else together: the assumption holds.

**Render time of one load** (sandbox, release build, 2026-12-27, task 5.2): the sandbox cannot run the server (no PostgreSQL), so this measures the render function `transcript::tool_call_content` alone — no database read, no axum response, no network. A typical row (about 7 kB of console output) renders in 31 ms cold (the first render in the process, where the lazy statics of the highlighter and the renderers initialize, as on the first request after a start) and 0.15–0.24 ms warm, into 8.6 kB of HTML. A large row (a diff with about 64 kB per side, 150 kB of content) renders in 212 ms cold and 180–195 ms warm, into 4.8 MB of HTML. The server time of the deployed endpoint (first request after a start and a later one) was not measured.

**After** (dev environment with the change deployed, Peter Kurfer, 2026-12-28, page of task `DF-101`):

| Value | Before (2026-12-27) | After (2026-12-28) |
|---|---|---|
| `transcript.render` duration | 2.15 s | 83.6 ms |
| `highlight.secs` | 1.9307 | 0.0565 |

`highlight.secs` is below half of the value before, as task 5.2 asks. `transcript.html_bytes` was not measured after the deployment, so that half of the condition is not checked.

## Risks / Trade-offs

- [The assumption is wrong and agent messages cause most of the highlighting] → Task 1.1 checks it before anything is built. The 9 MB of HTML would still shrink.
- [One call with a very large diff is slow to open] → At most 64 KiB per side of a diff and 1 MiB per event are stored, and only the opened call is rendered. "Loading…" is visible meanwhile.
- [The browser's search misses text in rows that were not opened] → Accepted. The export of a task or chat contains the whole transcript.
- [A reader opens many rows, one request each] → Accepted. Each request reads one row by its id.
