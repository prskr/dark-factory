# Proposal: Copy buttons for code, messages, artifacts and tool calls

## Why

To reuse a command, a message or an artifact, a board member selects the text by hand. This is slow, above all on a phone, and a message selected on the page loses its Markdown. Peter Kurfer asked for copy buttons on 2026-12-29.

## What Changes

- **Code blocks** in rendered Markdown get a button "Copy code". It copies the code that is already on the page, without a request. A Mermaid diagram copies its source.
- **Messages** of board members and agents get a button "Copy message". It copies the text as it was written, as Markdown. The page does not carry that text: the button loads it when it is pressed.
- **Artifacts** get a button in their header. A text artifact is copied whole (Markdown stays Markdown), an image is copied as PNG.
- **Tool calls:** the input, the raw result and the output of a running call get "Copy code". **Recommended**, because it is almost free: 71 bytes for each block, only in rows that a reader opened, and no request. The output of a finished call is Markdown, so its code blocks have the button already.
- **Calm by default:** with a mouse, the buttons of code and messages show only on hover or keyboard focus. On touch screens they always show, with a target of 44 x 44 px.
- **One shared clipboard function** for the new buttons and for the copy buttons of the settings pages. It also corrects a defect: "Copy secret" of the webhook settings writes to the clipboard after a request, and browsers can refuse that.

Cost for the page: 128 bytes for each message and 71 bytes for each code block, before compression. A transcript with 1,000 messages and 1,000 code blocks grows by 199 kB, or 6 kB compressed (`design.md`, D7).

## Capabilities

### New Capabilities

- `copy-buttons`: what the copy buttons of code blocks, tool calls, messages and artifacts copy, when they show, how they report success and failure, and the endpoint that serves the text of one message.

### Modified Capabilities

None. Checked, and still true as written: `artifact-ui` "Image endpoint" (text artifacts still answer 404, because their text is copied from the page), `task-ui` "Phone-ready task pages" and "Hidden content blocks", `forge-webhooks` "Masked webhook secret" and "Copy buttons need a secure context", `commit-signing` "Copy actions".

## Out of Scope

- Copying a diff, a thought, or the output of a finished tool call as a whole: rejected. Code blocks inside a thought or an output have their button.
- Copying a whole transcript: rejected. The export of a task or chat does that.
- Copying as formatted text (HTML) next to the Markdown: rejected. The request is Markdown.
- Copying without HTTPS (the old `document.execCommand`): rejected. The existing copy buttons are hidden there too.
- One shared Rust function for the button markup of the settings pages (three variants today): rejected for this change. Only the clipboard code is shared, so the open change `webhook-receiver`, which edits the same pages, is not disturbed.
- TD-148 (contrast of the code themes, `crates/df-web/styles/input.css`): stays. This change does not alter the code colours.
- TD-134 (cast for the size label, `crates/df-web/src/artifacts/view.rs`): stays. The label does not change.
- TD-122 (no browser test for the live appearance of the Artifacts tab, `crates/df-web/src/artifacts/`): stays. The tab does not change.

## Impact

- **Code:** only the crate `df-web`: `df-web/src/markdown.rs`, `df-web/src/transcript/mod.rs`, `df-web/src/transcript/tool.rs`, `df-web/src/components/transcript.rs`, `df-web/src/artifacts/view.rs`, `df-web/src/sse.rs`, `df-web/src/task_pages.rs`, `df-web/src/chat_pages.rs`, `df-web/src/layout.rs`, `df-web/src/htmx.rs`, a new file `df-web/src/task_pages/message_text.rs`, a new script `df-web/scripts/copyButtons.ts`, small changes in `df-web/scripts/copy-values.ts` and `df-web/scripts/secret-field.ts`, and `df-web/styles/input.css`. Browser tests in a new file `crates/df-e2e/tests/copy_buttons.rs`.
- **API:** new `GET /tasks/{key}/transcript/{item}/raw` and `GET /chats/{key}/transcript/{item}/raw`, `text/plain`.
- **No** new SQL query, stored state, setting, protobuf field or dependency.
- **Stylesheet:** about 2.1 kB more (0.5 kB compressed). `app.css` is 183 bytes below its budget today, so the budget in `df-web/src/assets.rs` goes up.
- **Other open changes:** `shared-composer` (PR #719) edits other functions of `components/transcript.rs`; neither change needs the other. `webhook-receiver` edits the same line of `secret-field.ts`; the second one to merge resolves a one-line conflict.
- **Docs:** `docs/content/using/tasks.md`, `docs/content/using/artifacts.md`, `docs/design-system.md`, `crates/df-web/AGENTS.md`.
- **Domain model:** unchanged. No new glossary term, no ADR: every decision here is easy to reverse.
