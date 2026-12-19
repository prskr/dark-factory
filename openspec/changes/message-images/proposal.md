# Proposal: Images in chat and task messages

## Why

A board member reporting a UI bug works best with a screenshot, and the ACP harnesses we run accept images in a prompt: `claude-agent-acp` 0.115.1 advertises `promptCapabilities.image` and converts image blocks to Anthropic image parts, and `opencode` 2.5.1 advertises `promptCapabilities.image` and converts them to file parts (verified in their pinned sources). The wire contracts already carry the bytes too: `transcript.v1.ContentBlock` has an `image` variant, `agent.v1.Prompt.content` is a list of those blocks, and the content-addressed blob store (`df-db/src/blobs.rs`) already stores transcript and tool-result images. Only the paths in between are missing: the web stores a message as `vec![ContentBlock::text(text)]` (`df-web/src/task_pages.rs`), and `factory-agent` drops every non-text prompt block in `build_acp_prompt_blocks` (`factory-agent/src/harness.rs`). So a screenshot cannot reach the agent, although every layer below the UI can already handle it.

## What Changes

- A board member can attach images (PNG, JPEG, WebP, GIF) to a message on a task or a chat, alone or with text, by file picker, paste or drag-and-drop. Chat and task messages share the path (`message_create`), and the board chose to support both.
- The control plane validates each image by its content (formats, per-image and per-message byte limits, pixel size), stores the bytes once in the existing content-addressed blob store, and the message refers to the image by its SHA-256 (`BlobData`, the form the transcript already uses). A rejected image queues nothing and shows an error naming the limit.
- Before a run delivers a message, the control plane rehydrates the referenced bytes into inline content blocks of `agent.v1.Prompt`; the runtime never receives a hash it cannot resolve.
- `factory-agent` reads `promptCapabilities.image` from the harness's `initialize` response. When the harness advertises it, an image block reaches it as an ACP `ContentBlock::Image`; when it does not, the runtime replaces each image with a text block naming it and emits a `harness.image_unsupported` notice, and the run continues.
- The transcript and the message box show attached images (thumbnails that open the full image). A new task-scoped endpoint serves them.
- New instance configuration `messages.maxImages` (default 4), `messages.maxImageBytes` (default 3 MiB) and `messages.maxTotalImageBytes` (default 8 MiB), validated together against the agent channel's 16 MiB message limit.
- No protobuf change (`ContentBlock::Image`, `BlobData` and `Prompt.content` exist) and no database migration (`task_messages.content` is JSONB and the blob store exists). **Not breaking.**

## Capabilities

### New Capabilities

- `message-images`: images a board member attaches to a message on a task or a chat — the formats and limits, where they are stored and how long they live, how the web serves them, and how they reach the agent.

### Modified Capabilities

- `task-management`: a queued message's content may include images.
- `task-ui`: the message input accepts images, and the transcript shows them.
- `chat-ui`: the chat message box and the new-chat dialog accept images, and the chat transcript shows them.
- `acp-harness`: the runtime reads the harness's image prompt capability and delivers image blocks, with a placeholder and a notice when the harness does not support them.
- `fake-acp-agent`: the fake agent advertises the image prompt capability and records the content blocks of every prompt, for the tests.

## Impact

- **Code:** `df-web` (`task_pages.rs` message handlers, the message box and the new-chat dialog, the transcript and queued-message rendering, a new image route), `df-core` (`MessagesConfig`), `df-artifact-types` (an image-only sniff helper), `df-db` (message content and the blob store), `df-agent-channel` (rehydrate images into the `Prompt`), `factory-agent` (`harness.rs`: initialize capabilities and `build_acp_prompt_blocks`), `fake-acp-agent`, `df-e2e`.
- **Database:** none. The `blobs` table and the JSONB `task_messages.content` already exist.
- **Operators:** new `messages` configuration section; the published configuration reference gains it.
- **Domain model:** new glossary term **Message image**; new ADR-0085 "Message images are content-addressed and sent to the model unmodified" (amends ADR-0012 for the message path).
- **Docs:** `docs/content/using/tasks.md` and `docs/content/using/chats.md` (attaching and viewing images), the configuration reference for `messages.*`.

## Out of Scope

- Normalizing or re-encoding uploaded images to strip EXIF/metadata or defeat polyglot files: the first iteration validates by content sniffing and stores the bytes as uploaded (the board confirmed this posture); re-encoding is backlog (proposed at archive).
- Starting a chat with an image-only first message: backlog (proposed at archive); the chat's description, topic and `task-title` job are seeded from the first message's text, so the new-chat dialog keeps requiring text.
- Downscaling an image that is over a limit instead of rejecting it: covered by the existing idea DF-50.
- Audio (`audio`) prompt blocks: rejected.
- Images in continuation summaries, history search and memory: rejected (they belong to the transcript and are never text).
- Attaching images to messages authored by agents or the system: rejected; agent output already reaches humans through `write_artifact` (`task-artifacts`).
- ACP v2: DF-220; ACP terminals: DF-225.
- A separate object store for message images (an S3-compatible `BlobStore` seam) and the purge of unused blobs: they belong to `task-retention` (`BlobStore` seam, task-retention design); not duplicated here.

`cargo xtask tech-debt for --change openspec/changes/message-images` reports entries whose files this change touches but which are unrelated to it; each stays:

- TD-20 (the client CA file depends on the issuer), TD-127 (the GitHub plugin's default `extraHosts`), TD-122 (the Artifacts tab has no browser test), TD-132 (`selected(row, event)` is duplicated in two list components), TD-148 (syntax colours miss the minimum contrast), TD-27 (container-backed tests cannot run on remote workers or in agent sandboxes): this change only adds a `messages` section to the same chart, scripts and e2e files and does not fix any of them.
