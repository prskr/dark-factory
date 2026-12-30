# Design

## Context

See `proposal.md` for the why. The current state, read on 2026-12-30 (`main` at `0b9db973`, `shared-composer` merged as a proposal and built first, `arborium-highlighting` archived):

- A message is stored as `task_messages.content`, a JSONB `Vec<ContentBlock>` (`df-db/migrations/20261017000001_initial_schema.sql`). The web builds it as `vec![ContentBlock::text(text)]` (`df-web/src/task_pages.rs`, `message_create`), and `df-db/tasks.rs` `queue_message` takes it as it is. Both the task and the chat route (`df-web/src/task_pages.rs`, `df-web/src/chat_pages.rs`) call that one handler, and the new-chat dialog builds the first message the same way (`chat_pages.rs`).
- The stored message reaches the runtime as `agent.v1.Prompt.content` (`df-agent-channel/src/assign.rs`, `prompt_from_row`), and the runtime echoes it back in the `UserMessage` transcript event, which the control plane folds into a `transcript.v1.Item` (`df-db/src/transcript/items.rs`). `ContentBlock` already has an `image` variant with `BlobData` (`inline` or `sha256`) and an `AgentMessage` item carries `content` blocks.
- `transcript-storage` (ADR-0012, ADR-0079) already moves inline binary content of an event into the content-addressed blob store and replaces it with its SHA-256 (`df-db/src/transcript/runtime.rs`, `externalize_block`; `df-db/src/blobs.rs` `TranscriptBlobs` over the `blobs` table, with a `blob_refs` row in the same transaction). Tool-result images use the same mechanism, rehydrating from `sha256` to inline before the runtime gets them (`df-agent-channel/src/tools.rs`, `rehydrate_images`). The `PgBlobStore` seam over `stored_blobs` is for named artifact bodies and session snapshots (`task-retention`), not for this.
- The runtime builds the ACP prompt in `factory-agent/src/harness.rs`, `build_acp_prompt_blocks`: it forwards only `ContentBlockKind::Text` and drops every other block. `setup_session` sends `initialize` with empty client capabilities and discards the response (`_init_res`), so it never reads `agentCapabilities.promptCapabilities`.
- `df-artifact-types/src/lib.rs` sniffs a content type from bytes (`sniff`, `sniff_kind`, `MAX_IMAGE_SIDE = 8000`) and knows PNG/JPEG/WebP/GIF; `df-core/src/artifacts.rs` enforces byte and pixel limits. Image artifacts are a separate `task_artifacts` table (`df-db/src/artifacts.rs`), not the blob store.
- The instance configuration has per-crate sections validated in `InstanceConfig::from_yaml_str` (`df-core/src/config.rs`), e.g. `ArtifactsConfig`.

### Verification of external behavior (done before writing)

- ACP: `image` prompt content is optional and gated by `agentCapabilities.promptCapabilities.image`; a client MUST NOT send a content type the agent did not advertise (`agentclientprotocol.com/protocol/v1/initialization.md`, "Prompt capabilities"; `content.md`, "Image content"). A baseline agent supports only `text` and `resource_link`.
- `@agentclientprotocol/claude-agent-acp` 0.115.1 (pinned in `deploy/images/claude-harness/package.json`) advertises `promptCapabilities: { image: true }` (`src/v1/acp-agent.ts:2009`) and converts an ACP image block to an Anthropic base64 image part (`src/prompt-to-claude.ts`, `SUPPORTED_PROMPT_CONTENT_TYPES`).
- OpenCode 2.5.1 (pinned in `MODULE.bazel`, `OPENCODE_VERSION`) advertises `"promptCapabilities": { "embeddedContext": true, "image": true }` (`packages/cli-rs/crates/acp/src/service.rs:78`) and maps an image block to a file/data-URL part (`packages/cli-rs/crates/acp/src/content.rs`, `content_block_to_parts`, branch `"image"`).
- The gateway's inference endpoint forwards request bodies unchanged and only restricts methods and paths (`openspec/specs/inference-endpoint/spec.md`, "Streaming pass-through", "Wire APIs and paths"): an image the harness sends reaches the provider untouched, so no gateway change is needed.
- The pinned `agent-client-protocol` 5.7.0 models what the runtime must read and send: `AgentCapabilities.prompt_capabilities` (a plain `PromptCapabilities`, so an absent `image` is its default `false`) and `ContentBlock::Image(ImageContent)` (docs.rs, checked 2026-12-19).
- Mistral Vibe `vibe-acp` 3.2.9 (verified in this sandbox at `/opt/harness/mistral-vibe`, the harness DF-100 ran): `initialize` reports `promptCapabilities: { audio: false, embeddedContext: true, image: true }` (`vibe/acp/agent.py`, `InitializeResponse`). An ACP `ImageContentBlock` becomes an `ImageAttachment` (`vibe/acp/image_blocks.py`, `extract_image_attachments`): base64-decoded, MIME limited to PNG/JPEG/GIF/WebP, at most 8 images per message and 7.5 MiB per image (`vibe/utils/images.py`, `MAX_IMAGES_PER_MESSAGE = 8`, `MAX_IMAGE_BYTES` = 10 MiB encoded × 3/4). Our defaults (4 images, 3 MiB each) stay below its limits, so a Vibe run takes our images unchanged.
- **(unverified)** The full runtime path — a run whose harness advertises `image`, through the gateway to a vision-capable model — is not exercised here (no container socket in this sandbox). The generic `initialize` gate (D5) covers every harness either way. A task verifies it in the harness-image tests and e2e before the change is archived.

## Goals / Non-Goals

**Goals:**

- A board member attaches one or more images to a task or chat message; the run's harness receives them as ACP image blocks when it supports images.
- Reuse the existing content-addressed blob store and the existing `ContentBlock`/`Prompt` contract; no protobuf change and no database migration.
- The transcript and chat view show the images; a rejected image never queues a message.
- The sandbox never receives bytes it cannot resolve (no bare `sha256` in a `Prompt`).

**Non-Goals** (see `proposal.md`, "Out of Scope"):

- Stripping metadata or normalizing images by re-encoding: backlog (proposed at archive).
- Downscaling oversized images: DF-50.
- Audio blocks: rejected. Images in summaries, search or memory: rejected.
- Attaching images to agent- or system-authored messages: rejected (`write_artifact` covers agent output).
- Starting a chat with an image-only first message: backlog (proposed at archive); the chat's description, topic and `task-title` job are seeded from the first message's text (D8).
- ACP v2 (DF-220), ACP terminals (DF-225), and the S3-compatible `BlobStore` seam plus blob purge (owned by `task-retention`).

## Decisions

### D1 — Store message images in the content-addressed blob store, referenced by SHA-256

An attached image is put into the existing `TranscriptBlobs` store (`df-db/src/blobs.rs`, `blobs` table) and the message stores an `ImageContent { mime_type, data: BlobData { sha256 } }` block, the same form `transcript-storage` already uses for binary content. The blob put and a `blob_refs` row for the task go in the same transaction as the message row (`put_in`, like `externalize_block_in`), so a blob never stands without a reference. The same image on two messages is one blob row, with one `blob_refs` row per task. Alternatives: **inline in `task_messages.content`** keeps the bytes in the row but makes a JSONB document up to ~11 MiB per message (base64) and duplicates every reuse — rejected; **the `task_artifacts` table** is task/name-keyed, not content-addressed, has no `write` path for humans, and is not reusable — rejected. This is the decision ADR-0089 records.

### D2 — Validate by content sniffing, do not re-encode

The web validates the uploaded bytes with `df-artifact-types` (an image-only helper next to `sniff`): the format is PNG, JPEG, WebP or GIF, detected from the magic bytes and never from the filename or the browser's content type; SVG and every other type are rejected. Per-image bytes and pixels (≤ 8000 px per side, `MAX_IMAGE_SIDE`) and the per-message counts (`messages.maxImages`, `messages.maxTotalImageBytes`) are enforced before anything is stored. The image is **not** decoded and re-encoded and its metadata is **not** stripped: that keeps the code small and the animation of GIF/WebP intact, at the cost that a photo can carry EXIF (including location). Re-encoding is a follow-up (proposal, Out of Scope). This mirrors the existing image-artifact posture (`df-core/src/artifacts.rs`).

### D3 — A `messages` configuration section

New `df-core/src/config.rs` section, alongside `ArtifactsConfig`:

```yaml
messages:
  maxImages: 4           # images per message
  maxImageBytes: 3145728 # 3 MiB per image
  maxTotalImageBytes: 8388608 # 8 MiB per message
```

Validated at startup: each value ≥ 1, `maxImageBytes` ≤ `MAX_ARTIFACT_BYTES` (8 MiB), and `maxTotalImageBytes` below the agent channel's 16 MiB message limit (`agent-channel` spec, "Message size limit"). Separate from `artifacts.*` because the two have different limits and a message also carries text inside the same 16 MiB frame. The defaults keep a full message (4 × 3 MiB ≤ 8 MiB plus text and framing) well below 16 MiB.

### D4 — The control plane rehydrates images into the prompt

`df-agent-channel` builds prompts in `assign.rs` (`pending_prompts` → `prompt_from_row`). Before a `Prompt` goes on the wire, every image block whose `BlobData` is `sha256` is replaced by `inline` with the stored bytes and the stored MIME type — the same shape as `rehydrate_images` for tool results (`df-agent-channel/src/tools.rs`). A missing blob replaces the image with a text block and logs a warning, so the message still delivers; a missing blob should not happen (the blob put and its `blob_refs` row commit in the same transaction as the message row, D1) and failing the run over it would strand the message. The order of the blocks is kept. Rehydration happens where prompts are sent (`Session::send_new_prompts`): `pending_prompts` is also used as an emptiness check (`busy_on_connect`), which must not load megabytes of blobs to learn there is nothing to send. This is why the runtime needs no blob-store access.

### D5 — Gate on the harness capability; fall back to a placeholder

`factory-agent/src/harness.rs`: `setup_session` keeps the `InitializeResponse` and passes `agent_capabilities.prompt_capabilities.image` (a plain `PromptCapabilities` in `agent-client-protocol` 5.7, so an absent field reads as its default `false`) to the turn builder. `build_acp_prompt_blocks` gains an `images_supported: bool`: with `true` an `ImageContent` becomes `AcpContentBlock::Image(ImageContent)` with the base64 bytes and MIME type; with `false` each image block becomes a text block `[image: <n> of <n> — the harness does not support image prompts]` and the runner emits one `harness.image_unsupported` `Notice` per run. This satisfies ACP's rule that a client must not send an unadvertised content type. The runtime's logs already stay content-free (`log_prompt_received` logs the prompt id only), so no logging change is needed. Alternatives: **reject the message when the persona's harness has no image support** would need a capability known before the first run of a fresh workspace (it is not) and would strand an image-only message — rejected; **send the image anyway** violates ACP — rejected.

### D6 — Serve an image at a task-scoped URL

A new route `/tasks/{key}/messages/{id}/images/{index}` (and the `/chats/{key}/…` path, which resolves to the same handler) loads the message of that task by prompt id, takes the image block at `index`, loads the blob, and answers with the stored MIME type, `Content-Type`, `X-Content-Type-Options: nosniff`, `Content-Disposition: inline`, `Cache-Control: no-cache` and an `ETag` of the SHA-256 (304 on `If-None-Match`), like the artifact raw endpoint (`df-web/src/artifacts/routes.rs`). A message of another task, a missing blob, or an index that is not an image is 404. The route is task-scoped (not `/blobs/{sha}`) so today's project authorization applies unchanged. The delivered message stays readable because its `task_messages` row is kept. `task-retention` (built) deletes the task's `blob_refs` rows with the task; the blob itself is deleted only when no reference remains, in the contract-release purge step retention has not built yet.

### D7 — The shared composer and the transcript

Built on `shared-composer`: one `Composer` component (`crates/df-web/src/components/composer.rs`) for the task and chat message boxes and the new-chat dialog, with the script `crates/df-web/scripts/composer.ts`. The attach button goes into the place `start`, and the pending thumbnails and their error into the place `below` (shared-composer D1). An Alpine component owns the pending images; the **box** is the drop target (`dragover/drop`) and the `paste` target, in "Preview" too, because from 768 px the highlighting editor hides the textarea behind it (shared-composer D5a) — a handler on the textarea would never fire. A hidden file input sits behind the paperclip button. Pending images render as thumbnails with a remove action and an inline error for a rejection. The form posts `multipart/form-data` (htmx `hx-encoding`) with the text and the files; the handler parses it and keeps the draft/`message-queued` machinery. The new-chat dialog uses the same component, next to the text it already requires.

**Send vs. Interrupt.** The shared composer picks Send or Interrupt from the text alone (`:placeholder-shown` on the hidden textarea). A message with only an image has no text, so while a turn runs the box would show Interrupt instead of Send. The rule must also look at pending images: with at least one pending image the action is Send (or Save while editing), regardless of the text. This is a change to the shared composer's action rule, not a second rule in `message-images`.

**Drafts.** Images are not part of the draft (shared-composer D7, `sessionStorage` keys `df.draft.*` hold text only). After a reload the text is back and the images are not; the pending thumbnails are gone. Say this in the spec and in the docs, so a board member does not expect the screenshot to survive.

Transcript and queued messages render each image as a thumbnail (`<img loading="lazy">`) that opens the full-size image; the existing markdown of a bubble is unchanged. This is a small addition to the shared composer; see the `interface-design` skill's checks (states: empty, uploading, rejected; thumbnails bounded by the bubble width).

### D8 — Three text-seeded paths keep their text contract

- **Editing a queued message** (`df-db/src/tasks.rs`, `edit_queued_message`) replaces the whole content today, which would drop the images. It SHALL replace only the text blocks and keep the image blocks; the audit entry stays text-only as it is.
- **The chat list's last-message preview** (`df-db/src/chat_views.rs`) is built from the item's text, so an image-only message would preview as nothing. It SHALL show "Image" when the last item carries an image and no text.
- **The first message of a chat** (`df-db/src/chats.rs`, `create_chat_tx`) seeds the chat's description, the topic placeholder and the minion `task-title` job from its text, and the hidden `set_task_title` instruction rides along. The new-chat dialog therefore keeps requiring text; images are additional. An image-only chat start is backlog (proposed at archive).

### D9 — Tests

Unit tests cover the validation helper, the config validation, `build_acp_prompt_blocks` with and without image support, and the prompt rehydration. Router/component tests cover the handler (text+image, image only, each rejection) and the rendering. `fake-acp-agent` advertises the image capability by script and records received prompt blocks (spec `fake-acp-agent`). The e2e suite (`crates/df-e2e`) sends a chat and a task message with an image and checks the transcript shows it and the agent received it.

## Risks / Trade-offs

- **Prompt injection through an image.** A screenshot can contain instructions for the model; there is no reliable filter. → Images are user input like text is; the agent's instructions already treat message content as data, and the same risk exists for text today. Documented in the published docs.
- **EXIF/metadata and polyglot files.** Not stripped (D2). → Formats are raster-only, detected by content, served with `nosniff`; re-encoding is a named follow-up.
- **Total size vs. the agent channel.** A careless `messages` configuration can build a `Prompt` over the 16 MiB message limit. → Startup validation (D3).
- **Blob orphaned when a message is never delivered.** The blob put and its `blob_refs` row commit in the same transaction as the message row (D1), so a crash leaves no unreferenced blob. → No orphan to clean; the contract-release purge of retention covers any other unreferenced blob.
- **Build order.** `shared-composer` is merged and built first; this change only adds controls to its places. If it is built after this proposal, the places named here (`start`, `below`, the box) do not exist yet.

## Migration Plan

No database migration and no protobuf change. Deploy is one release; the `messages` section is optional (defaults apply). Rollback: revert the release; stored `sha256` blocks in `task_messages` become inert and are ignored (the old code renders the text parts), and the `blobs` rows stay while a `blob_refs` row references them.

## Open Questions

- The exact placeholder text for a harness without image support (`[image: n of m …]`) is left to the implementation task; it does not change any spec.
- Whether an image can be reordered within a message before sending (drag the thumbnails) is a UI nicety for the implementation task, not a requirement.
