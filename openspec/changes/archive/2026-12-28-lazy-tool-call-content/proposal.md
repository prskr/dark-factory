# Proposal

## Why

Long task and chat pages are slow. In the dev environment (Peter Kurfer, 2026-12-27), rendering the transcript of one page took 2.15 s, and 1.93 s of it (90 %) was syntax highlighting. The page was 9 MB. Markdown took 0.07 s, the diffs 0.003 s.

The page renders the input, output and diffs of every tool call on every view, although all rows are closed when the page opens.

**Assumption:** most of the highlighting is in tool calls, not in the visible agent messages. This follows from the code; the traces do not show it. Task 1.1 checks it before the change is built, task 5.2 after.

## What Changes

- **A page sends tool call rows without their content.** Title, kind and status stay. This applies to the task page, the chat page, the archived chat, and new rows that arrive live.
- **Opening a row loads its content** from a new endpoint of the task or chat. The row shows "Loading…" until the content arrives. Closing and reopening it needs no new request.
- **If loading fails**, the row stays open with the button "Load content", and the usual error toast appears. The button, or closing and opening the row, tries again.
- **An open row stays current.** When a call changes, the live update brings the new content with it, as today. The row is never empty or outdated, also after a reconnect.
- **BREAKING: without JavaScript, the content of a tool call is no longer readable.** Today this works only for a single call: a group of two or more calls already needs JavaScript to open.
- **Screen readers do not read out the content of a tool call row on their own.** Otherwise the loaded text would be announced as a new transcript item.

Known disadvantages:

- Opening a row needs a request.
- The browser's search does not find text in rows that were not opened.

## Out of Scope

- **Thoughts:** they stay in the page. They are Markdown, which is cheap, and a thought streams, so it would need rules of its own. Rejected.
- **A render cache:** the first view stays slow and the page stays at 9 MB. Rejected.
- **Highlighting in the browser:** needs a second highlighter and moves the code themes into JavaScript, which ADR-0047 decided against. The page would still carry all the text. Rejected.
- **Highlighting only the shown lines of a diff:** `task-ui` ("Syntax highlighting in diffs") wants each line coloured in the context of its whole text. Rejected.
- **Reading less from the database:** the page still reads the whole transcript (`transcript.load`). No measurement shows a problem there. Rejected.
- **The task list query of the page:** Peter plans to move the task list to its own page. This change does not depend on where the list is.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `task-ui`: new requirements for loading on opening, a failed load, live updates of an opened row, and access; "Transcript is announced to screen readers" excludes the content of tool call rows.
- `markdown-rendering`: "Diagrams without JavaScript" no longer covers the content of tool calls.

Checked, and still true as written: `task-ui` "Live transcript", "Reconnect without gaps", "Expanding a tool call group", "Readable tool input and output" and the diff requirements (they describe an *opened* tool call); `chat-ui` "Chat header and transcript" and "Archive modal"; `telemetry` "Span coverage".

## Impact

- **Code:** the web UI only: `crates/df-web/src/components/transcript.rs`, `crates/df-web/src/transcript/mod.rs`, `crates/df-web/src/sse.rs`, `crates/df-web/src/task_pages.rs`, `crates/df-web/src/chat_pages.rs`, `crates/df-web/src/chat_pages/archive.rs`, and a new file for the endpoint. Browser tests in `crates/df-e2e/tests/transcript.rs`, with a helper in `crates/df-e2e/src/db.rs`.
- **No** new setting, stored state, cache, script, dependency, SQL query or protobuf change.
- **Docs:** `docs/content/using/tasks.md`, `docs/content/observability/telemetry.md`.
- **Domain model:** glossary unchanged. ADR-0047 gets an amendment, because it says that the page needs JavaScript for diagrams only.
- **Tech debt** (`cargo xtask tech-debt for --change openspec/changes/lazy-tool-call-content`, run on 2026-12-27): TD-148 (syntax colours of the default code themes miss the minimum contrast, `crates/df-e2e/tests/contrast.rs`) stays. It is about colours, and this change does not alter them.
