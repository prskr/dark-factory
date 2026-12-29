# Proposal: One shared composer

## Why

The web UI has three text boxes in which a board member writes to an agent: the message box of tasks and chats, the new-chat dialog and the new-task composer. Each has its own markup. The message box stays two rows high for a text of any length, no box can preview Markdown, and a reload loses the text.

Three open proposals each add controls to the message box: `chat-slash-commands` (PR #600), `acp-session-options` (PR #601) and `message-images` (PR #637). Without a shared composer, each of them changes the layout again. This change is therefore built first.

## What Changes

- **One composer** for the three boxes: the text on top, one toolbar row below it. The toolbar has fixed places for the controls that the three proposals add later.
- **The text field grows** with its text up to 40 % of the viewport height (30 % on phones), then it scrolls inside.
- **A drag handle** on the top edge makes the box higher, with the pointer or the keyboard. The browser remembers the height. Phones have no handle.
- **Markdown is highlighted while typing** from 768 px, with the editor of the persona prompt. Phones keep the plain text field.
- **Tabs "Write" and "Preview".** The preview shows the text as the sent message will look. The tabs show as soon as the box has text.
- **Everything is inside the box.** In the dialogs, the project, the tabs and the close button share one row above the text. The chips of a linked issue and a branch move between the text and the toolbar.
- **Drafts survive a reload**, a change to another page and a closed dialog, as long as the browser tab is open.
- **One persona picker** for new chats and new tasks. It lists name, harness and model, without the description. It replaces the plain select of the new-task composer.
- **Two defects of today's picker are fixed**, because new tasks would inherit them: the first arrow key closes the list, and Escape closes the whole dialog.
- **Saving an edited queued message** gives back the draft from before the edit. Today only "Cancel" does that and "Save" drops the draft.

## Capabilities

### New Capabilities

- `composer`: the text box that tasks, chats and the two dialogs share: layout, growth, height, highlighting, preview, drafts and the persona picker.

### Modified Capabilities

- `chat-ui`: "New chat dialog" uses the composer and its persona picker, without the description.
- `task-ui`: "Message input" and "New task composer" use the composer; "Editing queued messages in the input" gives the draft back after saving.
- `markdown-editor`: "Preview rendered by the server" names the composer as the place where a single newline is a line break; "Editor bundle loaded only where needed" names the composer as a second user of the editor. The Markdown fields do not change.

"Composer remembers project and assignee" (`task-ui`) stays as it is and must keep working with the new picker.

## Out of Scope

- The controls of the three proposals. `design.md`, "Text changes in the open proposals", lists what each of them has to change.
- Autocomplete of file and skill names (`@`): DF-167.
- `base_task`, `depends_on` and "read-only" in the new-task composer: DF-127, DF-125, DF-222. They belong into its options menu.
- Drafts that last after the tab is closed, or that follow the board member to another browser: rejected. The agreed goal is the reload.
- Formatting buttons (bold, list, link): rejected.
- A "Highlighting" switch in the composer: rejected. The composer follows the switch of the Markdown fields.
- Remembering the persona of the last chat: rejected. The new-chat dialog keeps its default, the first persona.
- The answer field of question cards: rejected. It keeps the plain tabs layout of `markdown-editor`.
- TD-148 (contrast of the code themes, `crates/df-web/styles/input.css`): stays. The preview shows code with the same themes as the transcript, and this change does not touch them.

## Impact

- **Code:** only the crate `df-web`: new `df-web/src/components/composer.rs` and `df-web/src/components/persona_picker.rs`; changed `df-web/src/components/forms.rs`, `df-web/src/components/transcript.rs` (Edit button of the queued stack), `df-web/src/task_pages.rs`, `df-web/src/task_pages/composer.rs`, `df-web/src/task_pages/view.rs`, `df-web/src/chat_pages/view.rs`, `df-web/src/markdown_preview.rs`; the scripts `composer.ts`, `newTask.ts`, `personaPicker.ts` and `markdownField.ts`; the editor `df-web/editor/markdown-editor.ts` (a second look for the composer); `df-web/styles/input.css`. In the tests, the helpers of `crates/df-e2e/src/browser.rs` that choose a persona and write into one of the three boxes.
- **API:** `POST /markdown/preview` gets an optional form field `hard_breaks`. No database, protobuf or configuration change, no new dependency.
- **Browser storage:** new keys `df.draft.*` (session storage) and `df.composer.height.*` (local storage). The key `df.composer` (last project and persona) does not change.
- **Design:** PenPot has the boards of this change on the new page "Tasks - Composer" (`design-boards.md`). The older boards that show one of the three boxes follow when the change is built.
- **Docs:** `docs/content/using/chats.md`, `docs/content/using/tasks.md`, `docs/design-system.md`, `crates/df-web/README.md`.
- **Domain model:** new glossary term **Composer**. No ADR: every decision here is easy to reverse.
