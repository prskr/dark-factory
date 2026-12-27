# Tasks

Write each test first and watch it fail (TDD). Quoted names are scenarios of this change's specs. Tests that need PostgreSQL use `df-test-postgres` (skill `rust`), e2e tests follow skill `e2e`; state in the report which ones could not run without a container socket.

## 1. Check the assumption

- [x] 1.1 Ask Peter Kurfer for two results of the slow page in the dev environment and write them into `design.md` (D6): the `transcript.render` attributes (duration, `highlight.secs`, `transcript.html_bytes`), and the stored size per kind: `SELECT kind, count(*), sum(octet_length(payload::text)) FROM transcript_items WHERE task_id = (SELECT id FROM tasks WHERE key = '<key>') GROUP BY kind`. Verify: tool calls hold clearly more text than agent messages. If not, stop and ask before you continue. (Done 2026-12-27, task `DF-101`: `tool_call` 2,300,661 bytes vs `agent_message` 48,910; assumption holds.)
- [x] 1.2 Run `cargo xtask tech-debt for --change openspec/changes/lazy-tool-call-content` again and name new entries in `proposal.md`. Verify: `openspec validate lazy-tool-call-content --strict --no-interactive` passes. (Done 2026-12-27: no new entries; validate passes.)

## 2. Endpoint

- [ ] 2.1 Router tests for `/tasks/{key}/tool-calls/{item}` and `/chats/{key}/tool-calls/{item}`, then the handler in `crates/df-web/src/task_pages/tool_call.rs` (design D1): "Not signed in", "Deleted task", "Tool call of another task", "Item that is not a tool call". Also: an unknown id and an id that is not a number answer `404`, a chat key under `/tasks` answers `404`, a tool call of an archived chat is served, a request without htmx is redirected to the page. The content is the one of "Readable tool input and output" for a call with input, Markdown output and result, and for a call with a diff. Verify: `cargo nextest run -p df-web`.

## 3. Rows without content

- [ ] 3.1 Render tests, then the button and the panel in `crates/df-web/src/components/transcript.rs` and the render functions of design D4: `render_transcript` and `render_group` hold the title, kind and status but no content, a changed row holds the content, the button names the URL of its call, the panel has `aria-live="off"`. Move the existing content tests (`crates/df-web/src/transcript/tests/tool_output.rs`, `crates/df-web/src/transcript/diff/render_tests.rs`) to the function that renders the content; update the snapshots. Verify: `cargo nextest run -p df-web`.
- [ ] 3.2 Page tests for "Page without tool call content" on the task page, the chat page and the archived chat, and for "Tool call with scripts disabled" (the HTML of the page has the row and no content). A test with the `transcript.render` span (`crates/df-web/src/transcript/tests/render_spans.rs`): a transcript with only tool calls has `highlight.calls` 0.
- [ ] 3.3 Stream tests in `crates/df-web/src/sse/tests.rs`, then `item_partial` (design D3): a new row and a new group arrive without content; a changed row arrives with its new content, live and after a reconnect with `?after=`; a call that is new since the cursor arrives without content; an old cursor gets the whole transcript without content.

## 4. Browser behavior and docs

- [ ] 4.1 E2e tests in `crates/df-e2e/tests/transcript.rs`, one per behavior: "Open a row with the keyboard", "Slow answer" (hold the answer with `page.route`), "Reopen a row" (count the requests), "Row that arrived live", "Archived chat". The tests that open a tool call today (this file and `crates/df-e2e/tests/contrast.rs`) still pass.
- [ ] 4.2 E2e tests for a failed load: "No connection" (`set_offline`), "Server error" (an error answer from `page.route`), "Try again with the button" (press Enter, then check that the row's `<summary>` has the focus), "Try again by reopening".
- [ ] 4.3 E2e tests for an opened row, with a helper in `crates/df-e2e/src/db.rs` that stores a running call and finishes it: "Running call finishes", "Call finishes while the page is disconnected", "Change while the content loads" (hold the answer until the row shows "completed", release it, then check the content).
- [ ] 4.4 Manual check, because no test can do it: "Open a tool call row" with a real screen reader (NVDA or VoiceOver). Verify: the report names the reader and the result.
- [ ] 4.5 Docs: `docs/content/using/tasks.md` ("Tool call details": loads on opening, "Load content" after a failure, needs JavaScript, the browser's search finds only opened rows); `docs/content/observability/telemetry.md` ("Spans" and "Find out why a view is slow", design D6). Amend ADR-0047 (consequence "The page needs JavaScript for diagrams only") and its row in `docs/adr/README.md`. Verify: `just docs-build`.

## 5. Integration checks

- [ ] 5.1 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo nextest run -p df-web`, `just e2e-local` or the e2e workflow, `openspec validate lazy-tool-call-content --strict --no-interactive`.
- [ ] 5.2 Ask Peter Kurfer for the `transcript.render` attributes of the page of task 1.1 with the change deployed, and write before and after into `design.md` (D6). Verify: `highlight.secs` and `transcript.html_bytes` are below half of the values before. If not, report which part of the highlighting is left (`syntax.highlight` DEBUG spans) before the change is archived.
