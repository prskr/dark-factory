# ADR-0089: Message images are content-addressed and sent to the model unmodified

- **Status:** Proposed
- **Date:** 2026-12-29
- **Related:** [ADR-0012](0012-postgresql-and-blob-store.md), [ADR-0079](0079-the-transcript-stores-items-chunks-are-only-live.md), [ADR-0005](0005-agent-runtime-stack.md)

## Context

A board member can attach images to a message on a task or a chat (change `message-images`). The bytes have to be stored somewhere, kept for as long as the message, served to the web and sent to the run's harness as an ACP image prompt. Images are already binary content in ADR-0012's blob store on the transcript path: `transcript-storage` moves inline image bytes of a stored event to the content-addressed blob store and replaces them with a SHA-256 (`df-db/src/transcript/runtime.rs`). The same image is user input that reaches a language model, which raises the question whether to normalize it (decode and re-encode) before storing and sending.

## Decision

- A message image is stored in the existing content-addressed blob store (ADR-0012, Postgres `bytea`, `TranscriptBlobs` over the `blobs` table), keyed by the SHA-256 of its bytes, with a `blob_refs` row for the task in the same transaction as the message row. The message's content block refers to it by hash; the bytes are not repeated in the message row. The same image on two messages is one stored blob, with one reference per task.
- The uploaded bytes are validated by **content sniffing** (PNG, JPEG, WebP or GIF, then the `messages` byte and pixel limits) and are stored and sent **unmodified**. They are not decoded and re-encoded and their metadata (EXIF and the like) is not stripped.
- The control plane rehydrates a referenced image to inline bytes before it sends the prompt, so the sandbox never receives a hash it cannot resolve.

## Consequences

- The row stays small and identical bytes deduplicate across messages.
- `task-retention` (built) deletes the task's `blob_refs` rows with the task; the blob itself is deleted only when no reference remains, in the contract-release purge step that retention has not built yet. An image is therefore readable as long as its message, and a shared image survives while another task still references it.
- A photo can carry metadata (including location) to the web view and to the model; clients and models see the original bytes.
- Re-encoding stays possible later without a data migration, because only the reference, never the bytes' shape, is the contract.

## Alternatives considered

- **Inline bytes in `task_messages.content`**: a JSONB document of up to roughly 11 MiB per message in base64, duplicated for every reuse, and every reader of the message pays for it. Rejected.
- **A separate `message_attachments` table**: a second binary store next to the blob store and the artifact table, with its own access rules and purge. Rejected in favor of the store the transcript already uses.
- **The `task_artifacts` table**: task and name keyed, not content-addressed, written only by agents through `write_artifact`; it cannot hold a human upload. Rejected.
- **Re-encode every image now** to strip metadata and defeat polyglot files: more code and CPU, loses GIF/WebP animation, and the file is raster-only and served with `nosniff` anyway. Deferred to a follow-up.
