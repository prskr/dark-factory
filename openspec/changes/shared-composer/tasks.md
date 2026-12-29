# Tasks

Write each test first and watch it fail (TDD). Quoted names are scenarios of this change's specs. Browser behavior is tested in `crates/df-e2e/tests/composer.rs` (skill `e2e`), one test for each behavior. Tests that need PostgreSQL or the cluster run only with a container socket: say in the report which ones CI has to run. `df-web` = `cargo nextest run -p df-web`, `e2e` = `just e2e-local` or the e2e workflow.

## 1. Preparation

- [ ] 1.1 Run `cargo xtask tech-debt for --change openspec/changes/shared-composer` again and name new entries in `proposal.md`. Verify: `openspec validate shared-composer --strict --no-interactive` passes.
- [x] 1.2 PenPot (design D9, skill `penpot`): the boards on the page "Tasks - Composer", listed in `openspec/changes/shared-composer/design-boards.md`. Verify: Peter Kurfer approved the boards before group 2 starts. (approved 2026-12-29)

## 2. Persona picker

- [ ] 2.1 Component tests, then `crates/df-web/src/components/persona_picker.rs`, moved from `crates/df-web/src/chat_pages/view.rs`, without the description (design D8): "Entries", "Two personas with the same display name", escaped names, the chosen persona checked. Verify: `df-web`.
- [ ] 2.2 `crates/df-web/scripts/personaPicker.ts` in `COMPONENT_SCRIPTS`, used by the new-chat dialog. e2e: "Choose with the arrow keys", "Escape", "List on a phone" (bounding boxes at 390 px). Verify: `e2e`.
- [ ] 2.3 Use the picker in the new-task composer: `Choices::personas` as `PersonaRecord`s, `scripts/composer.ts` renamed to `scripts/newTask.ts`, preselecting and remembering by radio button, `data-explicit` on the `fieldset`. Adjust `compose_task` in `crates/df-e2e/src/browser.rs` and the assertion on `select[name='persona']` in `crates/df-e2e/tests/composer.rs`. Verify: `df-web` ("Missing description" keeps the assignee) and `e2e` (the existing tests of "Composer remembers project and assignee" pass).
- [ ] 2.4 Docs: the picker in `docs/content/using/chats.md` ("Start a chat", step 2) and `docs/content/using/tasks.md` ("Create a task"); `docs/design-system.md` ("New-task composer"). Verify: `just docs-build`.

## 3. One composer

- [ ] 3.1 Component tests, then `crates/df-web/src/components/composer.rs` with the places of design D1, and the message box on it. Delete `message_box` and `MESSAGE_TEXTAREA_CLASS`. The existing tests of the message box, Send, Interrupt and Save pass, adjusted only to the new markup. Verify: `df-web`.
- [ ] 3.2 The new-chat dialog and the new-task composer on the component; the field of the new-chat dialog gets the ID `new-chat-message` (adjust `create_chat` in `crates/df-e2e/src/browser.rs`). Router test: the page of a chat and its new-chat dialog share no element ID. The existing tests for "Linked issue set", "Existing branch set" and "Rejected branch" pass. Verify: `df-web`.
- [ ] 3.3 e2e with bounding boxes: "Message box of a task", "New task", "Linked issue and branch", "Long persona name on a phone", "Long project name on a phone", "Narrow transcript column". Verify: `e2e`.
- [ ] 3.4 Docs: `docs/design-system.md` ("Message input", "Composer details", "New-task composer") and `crates/df-web/README.md`. Verify: `just docs-build`.

## 4. Height

- [ ] 4.1 The height rules of design D4 in `crates/df-web/styles/input.css`. e2e: "Five lines", "Long text", "Long text on a phone", "Sent" (one row again), and growth with `field-sizing` turned off by the test (`CSS.supports` answers false, the property is overridden). Verify: `e2e`, and the size test of `app.css` in `df-web`.
- [ ] 4.2 `crates/df-web/scripts/composer.ts` with the handle and the chosen height. e2e: "Drag up", "Drag in a centered dialog", "Long text in a chosen height", "Keyboard" (also `aria-valuenow`), "Phone", "Dragged down", Home and double click. Verify: `e2e`.
- [ ] 4.3 The remembered height. e2e: "Another task" (task, then chat, after a reload), "Dialogs keep their own height", "Storage blocked". Verify: `e2e`.
- [ ] 4.4 Docs: growth, handle and keys in `docs/content/using/tasks.md` ("Follow and steer it"), linked from `docs/content/using/chats.md` ("Talk to the persona"). Verify: `just docs-build`.

## 5. Preview and highlighting

- [ ] 5.1 Router tests, then the field `hard_breaks` of `POST /markdown/preview` in `crates/df-web/src/markdown_preview.rs`: with it a newline is a line break, without it "Newline in a system prompt". Verify: `df-web`.
- [ ] 5.2 The tabs and the preview panel as functions that `markdown_field` and the composer share; the option `composer` in `crates/df-web/scripts/markdownField.ts`, still without the editor; Ctrl/Cmd+Enter on the form of the message box (design D5); `edit(id, text)` for the Edit button in `crates/df-web/src/components/transcript.rs` and the selector for Save instead of `$refs` (design D6). e2e: "Preview like the sent message", "Empty box", "Server not reachable" and Retry. The existing tests of question cards pass unchanged. Verify: `df-web`, `e2e`.
- [ ] 5.3 e2e: "Shortcut in the preview" (one message in the database), "Preview while a turn runs" (the stream replaces `#composer-action` during the preview), "Edit from the preview" (also the focus). Verify: `e2e`.
- [ ] 5.4 One helper in `crates/df-e2e/src/browser.rs` that finds the visible field of a composer (editor or textarea). `compose_task`, `create_chat`, `send_message`, `send_message_with_shortcut` and the tests that use `#message` or `#description` directly go through it. Verify: the suite passes before 5.5 and after it.
- [ ] 5.5 The option `composer` of `attach` in `crates/df-web/editor/markdown-editor.ts` (design D5a: look, placeholder, spell checking, Ctrl/Cmd+Enter left out), focus and cursor moved to the editor in `mount`, and the editor in the composer from 768 px, with the height rules of D4. e2e: "Bold text and inline code", "Phone" (no request for the bundle), "Highlighting turned off", "Typing while the editor loads" (the test holds the bundle back), "Shortcut in the editor", "Interrupt while the editor is empty". Repeat "Long text", "Drag up", "Sent" and "Edit from the preview" with the editor. Verify: `e2e`, the size test of the editor bundle in `df-web`, and the type check of `crates/df-web/editor`.
- [ ] 5.6 Docs: tabs and highlighting in `docs/content/using/tasks.md`; `docs/design-system.md` ("Message input"; "Stop and cancel": Send stays in the preview); the header comment of `markdown-editor.ts` and `crates/df-web/README.md`. Verify: `just docs-build`.

## 6. Drafts

- [ ] 6.1 The stored draft in `crates/df-web/scripts/composer.ts` (design D7). e2e: "Reload", "Two tasks", "Closed dialog", "Sent" (new task and new chat), "Send fails", "Storage blocked" (`localStorage` and `sessionStorage` throw), "Dialog over an open chat", and a second tab that does not show the draft. Verify: `e2e`.
- [ ] 6.2 Drafts with server text and edits. e2e: "Rejected new task", "Reload during an edit", "Edit and save", "Draft before the edit", and Cancel during an edit. Verify: `e2e`.
- [ ] 6.3 Docs: drafts in `docs/content/using/tasks.md` and `docs/content/using/chats.md`: per tab, only the text, gone with the tab. Verify: `just docs-build`.

## 7. Integration checks

- [ ] 7.1 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `df-web`, the type check of the scripts (`web-typecheck` hook), `openspec validate shared-composer --strict --no-interactive`.
- [ ] 7.2 By hand, because the e2e suite runs only in Chromium: growth, handle, highlighting, preview and picker in Firefox, and the message box with the on-screen keyboard of a phone. Verify: the report lists what was checked and on which browser.
- [ ] 7.3 Compare the three composers with the boards of task 1.2 (`docs/design-workflow.md`, "Comparing a view"). Verify: the report lists no open defect.
- [ ] 7.4 PenPot: put the new composer into the boards of "Chat - New chat", "Tasks - Queue", "Tasks - Filter and new task" and "Tasks - Phone" that show one of the three boxes, and move the rows of `design-boards.md` into `docs/design-workflow.md`. Verify: `storage.overlaps()` is empty on each page, and every mapping row names an existing board.
