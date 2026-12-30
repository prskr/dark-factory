# Tasks

## 1. Validation, storage and configuration

- [ ] 1.1 Add an image-only sniff helper to `df-artifact-types` next to `sniff`: return the MIME type and pixel dimensions for PNG, JPEG, WebP and GIF, and reject every other type. Verify with a unit test over a PNG, a JPEG, a GIF, an SVG, a text file and a PNG with a damaged header (`crates/df-artifact-types/src/lib.rs`).
- [ ] 1.2 Add `MessagesConfig` to `df-core/src/config.rs` (`maxImages` default 4, `maxImageBytes` default 3 MiB, `maxTotalImageBytes` default 8 MiB), validate it at startup (each ≥ 1, `maxImageBytes` ≤ 8 MiB, `maxTotalImageBytes` below the agent channel's 16 MiB limit), and unit-test the missing section, `maxImages: 0` and a 32 MiB total (scenarios "Missing section", "Invalid value", "Total above the channel limit").
- [ ] 1.3 Store an attached image once in `TranscriptBlobs` and reference it by SHA-256 from the message, with a `blob_refs` row for the task in the same transaction as the message row: a `df-db` test stores the same PNG for two messages and asserts one `blobs` row, two `task_messages` rows with the same hash and two `blob_refs` rows (scenarios "The same image on two messages", "One of two tasks is deleted").
- [ ] 1.4 Render `messages.*` in the Helm chart (`deploy/helm/dark-factory/values.yaml`, `values.schema.json`, `templates/configmap.yaml`, `README.md`) and update the chart test snapshot; `bazel --bazelrc=.bazelrc.agents test //deploy/helm/...` passes.
- [ ] 1.5 Document `messages.maxImages`, `messages.maxImageBytes` and `messages.maxTotalImageBytes` in `crates/df-agent-channel/docs/configuration.md`; `just docs-build` passes.

## 2. Message handlers and image serving

- [ ] 2.1 `message_create` (task and chat, `df-web/src/task_pages.rs` and `df-web/src/chat_pages.rs`) parses a multipart body (text plus image files), validates each image with 1.1 and the `messages` limits, stores the bytes in `TranscriptBlobs` with a `blob_refs` row in the same transaction as the queued message (1.3), queues the message with the text block then the image blocks, and keeps the draft with an inline error for a rejection. Router-test every scenario of "Attaching images to a message" (text and image, image only, SVG, 4 MiB, 9000 px, five images, empty) and "Image next to text" of `task-management`.
- [ ] 2.2 Add the task-scoped image route `/tasks/{key}/messages/{id}/images/{index}` (and `/chats/{key}/...` through the same handler) that serves the stored image with its MIME type, `X-Content-Type-Options: nosniff`, an inline disposition and an ETag, and answers 404 for another task's message, a missing blob or a non-image index. Router-test the "Rendered image" and "Image of another task" scenarios of `message-images`.
- [ ] 2.3 Make `edit_queued_message` (`df-db/src/tasks.rs`) replace only the text blocks and keep the image blocks of a queued message. Unit-test the task-ui scenario "Editing keeps the images".
- [ ] 2.4 Show "Image" as the chat list's last-message preview when the last item carries an image and no text (`df-db/src/chat_views.rs`). Unit-test the chat-ui scenario "Image-only last message".

## 3. Prompt delivery

- [ ] 3.1 In `df-agent-channel/src/assign.rs` rehydrate `sha256` image blocks to inline before a `Prompt` is sent (the shape of `rehydrate_images` in `df-agent-channel/src/tools.rs`), replacing a missing blob with a text block and keeping the block order. Unit-test the "Inline image" and "Attachment order" scenarios of `message-images`.

## 4. Runtime: harness image capability

- [ ] 4.1 Keep the `InitializeResponse` in `setup_session` (`factory-agent/src/harness.rs`) and expose `agent_capabilities.prompt_capabilities.image`, defaulting to false. Unit-test that a response without `promptCapabilities.image` reads as false and one with the field as true (scenario "Capability read from initialize").
- [ ] 4.2 Extend `build_acp_prompt_blocks` with the capability: with support an image block becomes an ACP `ContentBlock::Image`; without it, a text placeholder plus one `harness.image_unsupported` notice per run. Unit-test both and the "Text and image in one prompt" order (scenarios "Harness with image support", "Harness without image support", "Text and image in one prompt").

## 5. Fake ACP agent

- [ ] 5.1 Let the `fake-acp-agent` script switch `promptCapabilities.image` on and off and record the content blocks of every received prompt. Test the default off, the on switch and the recorded text-then-image order (the three scenarios of `fake-acp-agent`).

## 6. Web UI

- [ ] 6.1 Add image attachments to the shared composer of `shared-composer` (built first): the attach button in the place `start` and the thumbnails and their error in the place `below` of `crates/df-web/src/components/composer.rs`; `paste` and `dragover/drop` on the box (not the textarea, which the highlighting editor hides from 768 px), in "Preview" too, a hidden file input behind the paperclip button, thumbnails with a remove action and an inline error for a rejection. The Send/Interrupt rule must also look at pending images (image-only shows Send while a turn runs). Component tests cover the paste thumbnail, the remove before sending, the rejected-image error, the image-only Send and the draft losing images on reload; e2e covers "Start with a screenshot" and "Image in the chat message box".
- [ ] 6.2 Render a message's images in the transcript bubble and in the queued stack (thumbnail, opening the full image) in `df-web/src/transcript/mod.rs` and `df-web/src/components/transcript.rs`. Component test the two-image bubble and the queued thumbnail; e2e covers "Open the full image" with a Playwright assertion on the opened image's size.
- [ ] 6.3 Update `docs/content/using/tasks.md` and `docs/content/using/chats.md` (attaching images, the supported formats and limits, what the agent sees, and that pending images are not part of the draft and do not survive a reload); `just docs-build` passes.

## 7. End-to-end and external verification

- [ ] 7.1 e2e: a task message with an image reaches a `fake-acp-agent` harness that advertises image support, the agent records the image block and the transcript shows it (scenarios "Text and image", "Harness with image support").
- [ ] 7.2 e2e: a chat message with an image, including a chat started with text and an image (scenarios "Chat message", "Start with a screenshot", "Image-only last message").
- [ ] 7.3 e2e: a harness that advertises no image support receives the placeholder and the run emits `harness.image_unsupported` (scenario "Harness without image support").
- [ ] 7.4 **(unverified)** Verify the full path with the real harnesses: an image prompt through the gateway's inference endpoint to a vision model reaches `claude-agent-acp`, `opencode` and Mistral Vibe (`vibe-acp` 3.2.9 advertises `image: true` and takes our formats and limits, verified in the source; the live model path is not). Deliver the result as an artifact; a harness that cannot take images stays on the placeholder path.

## 8. Decisions and glossary

- [x] 8.1 ADR-0089 `docs/adr/0089-message-images-are-content-addressed.md` (status Proposed) and its row in `docs/adr/README.md`, amending ADR-0012 for the message path; number checked across every `origin` branch (0085–0088 taken).
- [x] 8.2 Add the glossary term **Message image** to `product/GLOSSARY.md` with `_Avoid_: Attachment`.

## Workflow follow-up

- Run `cargo xtask tech-debt for --change openspec/changes/message-images` and fold every reported entry into the proposal.
- Before archiving: list the follow-up backlog tasks from the proposal's Out of Scope for board approval and create them in Kaneo, then write their `DF-<n>` keys into this change.
- Archive the change once its pull request is reviewed and merged.
