# Tasks

Write each test first and watch it fail (TDD). Quoted names are scenarios of this change's spec. Tests that need PostgreSQL use `df-test-postgres` (skill `rust`), e2e tests follow skill `e2e`; state in the report which ones could not run without a container socket.

## 1. Design file

- [ ] 1.1 Draw the buttons in PenPot (skill `penpot`): one partial board with an agent and a user message, a code block, a diagram and an opened tool call, desktop with hover and phone, plus the check mark; and the artifact header. Export the light PNGs and ask Peter Kurfer for approval. Verify: the board names are in the mapping table of `docs/design-workflow.md`.

## 2. Server

- [ ] 2.1 Router tests, then the handler `df-web/src/task_pages/message_text.rs` with its routes in `df-web/src/task_pages.rs` and `df-web/src/chat_pages.rs` (design D3): "Markup in a message" (content type, `nosniff`, `no-store`, the text unchanged), "Not signed in", "Message of another task", "Not a message", "Deleted task", "Hidden block" with `web.showHiddenBlocks`. Also: a user message and an agent message, a streaming message and an unknown or non-numeric id answer 404, a chat key under `/tasks` answers 404, a message of an archived chat is served. Verify: `cargo nextest run -p df-web`.
- [ ] 2.2 Render tests, then the button of a message in `df-web/src/components/transcript.rs`, with the path for every item in `render_item` (design D3, D4): a finished user and agent message name their address, a streaming message and a message with only hidden blocks have no button, an interrupted one has it. A page test for "Page with a long message". A stream test in `df-web/src/sse/tests.rs`: the update that ends a streaming message carries the button. Verify: `cargo nextest run -p df-web`.
- [ ] 2.3 Render tests, then the button of code blocks in `df-web/src/markdown.rs` (fenced, indented, Mermaid) and `df-web/src/transcript/tool.rs` (shell line, input, result, running output; not diffs), and a page test for "Closed row". Update the snapshots. Verify: `cargo nextest run -p df-web`.
- [ ] 2.4 Render tests, then the button in the header of `df-web/src/artifacts/view.rs`: "Copy text" with a `data-copy-source` that holds the whole text for Markdown and other text, "Copy image" with the `/raw` address, in all three places. Verify: `cargo nextest run -p df-web`.

## 3. Script and styles

- [ ] 3.1 `df-web/scripts/copyButtons.ts` with `window.dfClipboard` (design D2, D5), its type in `scripts/types/`, its entry in `COMPONENT_SCRIPTS` and `PLAIN_SCRIPTS`, and the "Could not copy" template in `df-web/src/layout.rs` with a `Region`. Verify: the `web-typecheck` hook and `cargo nextest run -p df-web`; the behavior is tested in section 4.
- [ ] 3.2 `copy-values.ts` and `secret-field.ts` write through `dfClipboard.writeText`; `secretField` passes the promise of the secret. If `webhook-receiver` is merged, its user and password go the same way. Verify: tasks 4.6 and 5.1.
- [ ] 3.3 The rules in `df-web/styles/input.css` (design D6), and the budget in `df-web/src/assets.rs` with the reason in its comment. Verify: the test `stylesheet_contains_only_classes_from_the_sources` on a merge with the current `main`.

## 4. Browser tests

New file `crates/df-e2e/tests/copy_buttons.rs`, one test for each behavior, with the fake clipboard of design D8 as a helper in `crates/df-e2e/src/browser.rs`. Verify each with `just e2e-local` or the e2e workflow.

- [ ] 4.1 Code: "Highlighted code" (count the requests), "Diagram", "Long line" (bounding boxes), "Live update", "Shell command".
- [ ] 4.2 Messages: "Agent message with a table", "Streaming message", "Archived chat".
- [ ] 4.3 Artifacts: "Markdown in Preview", "Text file", "JPEG" (type and size of the recorded image).
- [ ] 4.4 Visibility: "Mouse", "Keyboard", "Phone" (a context with touch, 390 px; measure the target with `elementFromPoint`), "Plain HTTP" (without the fake; compare the positions with the buttons removed from the page).
- [ ] 4.5 Feedback: "Success" (check mark, "Copied" in the toast region, focus), "No connection", "Session ended" (delete the session cookie), "Slow answer" (hold the answer with `page.route` until the test releases it; the test proves that the write starts before the answer, the 7 seconds are checked in 5.1).
- [ ] 4.6 Settings pages: with the fake clipboard, "Copy secret" of the webhook settings and "Copy public key" of a persona copy their values and show "Copied". The existing test in `crates/df-e2e/tests/webhooks.rs` still passes.

## 5. Finish

- [ ] 5.1 Manual check with the real clipboard, because the suite has none (design D8). Ask Peter Kurfer to press "Copy code", "Copy message", "Copy image" (PNG and JPEG) and "Copy secret" over HTTPS in Safari on macOS, Safari on iOS and Firefox, and once in Chromium with an answer slowed to 7 seconds. Also "Success" with a real screen reader. Verify: the browser versions and results are in the table of design D5. If a browser refuses, stop and ask before the change is archived.
- [ ] 5.2 Docs: `docs/content/using/tasks.md` ("Reading the transcript", "Agent messages": copy code, copy a message, tool calls, HTTPS), `docs/content/using/artifacts.md` ("Artifact header": copy text and image, PNG, first frame of a GIF), `docs/design-system.md` (the copy button and its states), `crates/df-web/AGENTS.md` (`copyButtons.ts` as a plain script and `dfClipboard` as the only way to the clipboard). Verify: `just docs-build`.
- [ ] 5.3 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo nextest run -p df-web`, `cargo xtask tech-debt for --change openspec/changes/copy-buttons` (name new entries in `proposal.md`), `openspec validate copy-buttons --strict --no-interactive`.
