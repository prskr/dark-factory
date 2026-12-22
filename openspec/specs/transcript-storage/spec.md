# transcript-storage Specification

## Purpose

Stores the transcript of a task's runs as transcript items in order, built by the control plane from the runtime's transcript events, keeps binary content out of the item rows, sends live text as deltas, and uses the transcript to confirm that queued messages reached the agent (ADR-0012, ADR-0017, ADR-0079).

## Requirements

### Requirement: Binary content in the blob store
Inline binary data in a transcript event SHALL be moved to the blob store and replaced by its SHA-256 before the item that contains it is stored.

#### Scenario: Image in agent output
- **WHEN** an event contains an inline image
- **THEN** the stored item payload holds `sha256` instead of `inline` and the blob store returns the bytes for that hash

### Requirement: Delivery confirmation
Storing the user message item of a `UserMessage` event with a prompt id SHALL mark that queued message delivered by this run in the same transaction.

#### Scenario: Prompt delivered
- **WHEN** a `UserMessage` with prompt id P is stored as an item for run R
- **THEN** message P is marked delivered by R and is no longer re-sent

### Requirement: Live notification
After each committed transaction that writes transcript items, a `transcript_item` notification with the task id and the highest new revision SHALL be published. This SHALL also apply to items written by the control plane.

#### Scenario: UI follows live
- **WHEN** items are stored or updated for task `DF-1`
- **THEN** subscribers of `DF-1` receive a notification with the highest new revision

#### Scenario: Control-plane event live
- **WHEN** the control plane writes a forge activity item for task `DF-1`
- **THEN** subscribers of `DF-1` receive a notification with its revision

### Requirement: Items stored once in order
The transcript SHALL be stored as transcript items, each with kind, state, schema version and payload in canonical protobuf JSON, and a task-wide id in the order the items started. The control plane SHALL build items from the runtime's transcript events and SHALL NOT store the events. A runtime event SHALL take effect once per (run, seq); a control-plane item SHALL be identified by (run, source key). Every NUL in an item's payload, text and live deltas SHALL become U+FFFD.

#### Scenario: Message from chunks
- **WHEN** the agent of `DF-31` streams one message in 40 chunks
- **THEN** the transcript holds one agent message item with the joined text

#### Scenario: Duplicate delivery
- **WHEN** the chunk with seq 7 of run 2 arrives twice
- **THEN** its text is in the agent message item once

#### Scenario: Duplicate control-plane item
- **WHEN** the control plane writes a forge activity with the same (run, source key) twice
- **THEN** exactly one item exists

#### Scenario: Ordering across runs
- **WHEN** run 2's items are stored after run 1's
- **THEN** every item of run 2 has a higher id than every item of run 1

#### Scenario: Control-plane item between runtime items
- **WHEN** the control plane writes a forge activity while run R's agent message streams
- **THEN** the forge activity gets an id from the same task-wide order, after the message item

#### Scenario: NUL in agent text
- **WHEN** the agent streams a message whose text contains a NUL character
- **THEN** the message item, its search text and its live deltas hold U+FFFD in its place, and the batch is stored and acknowledged

#### Scenario: NUL in a control-plane item
- **WHEN** the agent writes an artifact whose name contains a NUL character
- **THEN** the factory activity item is stored with U+FFFD in its place

#### Scenario: Text resumes after a tool call
- **WHEN** the agent writes text, calls a tool and writes text again in one turn
- **THEN** the transcript holds an agent message item, a tool call item and a second agent message item, in that order

### Requirement: Tool calls merged into one item
A tool call and all its updates SHALL be one tool call item per (run, turn, tool call id). An update SHALL replace the fields it sets; content and location lists SHALL be replaced as a whole. An update without a stored tool call SHALL create the item.

#### Scenario: Status updates
- **WHEN** a tool call `cargo test` arrives as `pending`, then updates to `in_progress` and `failed` with output
- **THEN** one tool call item exists with status `failed` and the output

#### Scenario: Update before its call
- **WHEN** an update of tool call `t1` arrives and no tool call `t1` is stored in that turn
- **THEN** a tool call item `t1` is created from the update

### Requirement: Draft items
An agent message or thought SHALL be stored while it streams, as an item in state `streaming`, from its first chunk on. Its stored text SHALL include each chunk within one second, be rewritten for new text at most once per second, and also be written when it ends, for a non-text block and before any later agent message of the run is applied. A replica that takes over the agent stream SHALL continue the draft; an outdated writer SHALL NOT overwrite it.

#### Scenario: Replica fails mid-message
- **WHEN** the replica holding the agent stream of `DF-31` stops while a message streams and the runtime reconnects to another replica
- **THEN** the message item ends `complete` with the full text, each chunk once

#### Scenario: Draft visible on another replica
- **WHEN** a message streams for 10 seconds
- **THEN** a reader on any replica sees the stored text grow at least every second

#### Scenario: Agent pauses mid-message
- **WHEN** the agent sends three chunks of a message and then nothing for 30 seconds
- **THEN** the stored draft contains the three chunks within one second and they are acknowledged

#### Scenario: Stale replica writes after takeover
- **WHEN** replica A holds unwritten chunks 23–25 of a message, the runtime reconnects to replica B, which continues the draft at seq 22, and then A tries to write its draft
- **THEN** at most one of the two writes succeeds, the other session closes its stream, and the item ends with chunks 23–25 once and no text lost

### Requirement: Item revisions
Every insert and update of a transcript item SHALL give it a new revision from one task-wide increasing sequence. Revisions of one task SHALL become visible in increasing order.

#### Scenario: Status change gets a revision
- **WHEN** a tool call item with revision 41 changes to `completed`
- **THEN** it has a revision higher than every revision of the task before the change

#### Scenario: Revisions visible in order
- **WHEN** a control-plane item and a draft update of the same task are written concurrently
- **THEN** no item becomes visible with a lower revision than one already visible, so a reader resuming from the highest revision it has seen misses no change

#### Scenario: Run end next to a control-plane item
- **WHEN** run 2 ends through a hard timeout, marking a message `interrupted`, while the control plane writes a forge activity item for the same task
- **THEN** the two changes become visible in revision order, and a reader resuming from the highest revision it has seen misses neither

### Requirement: Interrupted items
An agent message, thought or tool call that is still open SHALL become `interrupted` when a turn ends with stop reason cancelled or error, and when the run ends. A turn ending with another stop reason SHALL mark open messages and thoughts `complete`. A later update of an interrupted tool call in the same run SHALL still apply.

#### Scenario: Board member interrupts
- **WHEN** Peter Kurfer interrupts a turn while the agent streams a message and a tool call is `in_progress`
- **THEN** the message item and the tool call item are `interrupted` and keep the text and output received so far

#### Scenario: Sandbox lost
- **WHEN** the sandbox pod of run 3 is lost while a message streams and the run ends
- **THEN** the message item is `interrupted` with the text stored so far

#### Scenario: Late tool result after an interrupt
- **WHEN** a tool call was marked `interrupted` by a cancelled turn and the harness then reports it `completed` in the same run
- **THEN** the tool call item shows `completed` and state `complete`

### Requirement: Run-end notice
When a run end marks at least one item `interrupted`, the same transaction SHALL write a control-plane notice item of the run with code `run.ended`, level `error` and the message "<outcome label>: <detail>", or only "<outcome label>" when the detail is empty.

#### Scenario: Sandbox lost notice
- **WHEN** the sandbox pod of run 3 is lost while a message streams and the run ends with detail "pod df-run-3 was evicted (node shutdown)"
- **THEN** a notice item `run.ended` with the message "Sandbox lost: pod df-run-3 was evicted (node shutdown)" follows the interrupted message

#### Scenario: Run ends without open items
- **WHEN** run 3 is stopped after its last turn ended and no item of run 3 is open
- **THEN** no item is marked `interrupted` and no `run.ended` notice is written

### Requirement: Items frozen at run end
The items of a run SHALL NOT change after the run ended. Runtime events of an ended run SHALL be acknowledged and dropped, with a warning log and a dropped-events metric. Control-plane items of the run SHALL still be written.

#### Scenario: Event after run end
- **WHEN** a chunk of run 2 arrives after run 2 ended
- **THEN** no item of run 2 changes, the chunk is acknowledged, and the dropped-events metric counts it

#### Scenario: Draft write after an outside run end
- **WHEN** a message of run 2 streams, run 2 ends through a hard timeout, and the session's draft timer then fires with chunks it holds
- **THEN** the message item stays `interrupted` and its text does not change

#### Scenario: Other agent message after an outside run end
- **WHEN** run 2 ended through a hard timeout while its runtime is still connected, and the runtime then sends a push report or a factory tool call
- **THEN** the push report is applied and acknowledged once, and the tool call is refused (the run has ended) and acknowledged once

#### Scenario: Control-plane item after an outside run end
- **WHEN** the control plane writes a control-plane item for run 2 after run 2 ended
- **THEN** the item is stored for run 2

#### Scenario: Pull request after run end
- **WHEN** the control plane records a pull request opened for run 2 after run 2 ended
- **THEN** the forge activity item is stored for run 2

### Requirement: Item text cap
The text of one agent message or thought item SHALL be at most 1 MiB. Beyond that the text SHALL be cut at a character boundary, the item SHALL be marked truncated, and later chunks of it SHALL be acknowledged and dropped. User messages SHALL NOT be cut. The cap applies to text written after the migration to items; the migration keeps the text it folds, so a migrated message may be longer.

#### Scenario: Runaway message
- **WHEN** the agent streams a 3 MiB message
- **THEN** the item holds the first 1 MiB of text, is marked truncated, and ends `complete`

#### Scenario: Large user message
- **WHEN** a board member's message of 3 MiB is delivered
- **THEN** the user message item holds the complete text

### Requirement: Live text deltas
While an agent message or thought streams, the control plane SHALL publish its new text as deltas over a PostgreSQL notification, with the task id, the item id, the byte offset and the text, at most once per item every 150 ms. A delta whose notification would exceed the payload limit SHALL be split at character boundaries. Deltas SHALL NOT be stored.

#### Scenario: Fast stream
- **WHEN** the agent streams 100 chunks within one second into one message
- **THEN** at most 7 delta notifications for that item are published in that second

#### Scenario: Large chunk
- **WHEN** one chunk of 20 KB arrives
- **THEN** it is published as several notifications, each below 8,000 bytes, whose deltas join to the chunk

#### Scenario: Interrupt during a burst of deltas
- **WHEN** 50 runs stream messages and a board member interrupts the turn of one of them
- **THEN** the interrupt reaches that run's session

### Requirement: Unreferenced blobs are deleted
When the content of a deleted task is purged, the control plane SHALL delete every blob that task referred to (from transcript items or stored tool results) that no other task refers to. A blob stored concurrently by another run SHALL NOT be lost. While replicas that do not record blob references may still run (a rolling update), blobs SHALL be kept and deleted once no such replica runs.

#### Scenario: Image only in the deleted task
- **WHEN** an image was posted only in `DF-1` and `DF-1` is purged
- **THEN** the blob store no longer holds that image

#### Scenario: Image shared with another task
- **WHEN** the same image appears in the transcripts of `DF-1` and `DF-2` and `DF-1` is purged
- **THEN** the blob store still returns the image for `DF-2`

#### Scenario: Image in another task's tool result
- **WHEN** the same image is in a transcript item of `DF-1` and in a stored tool result of running `DF-2`, and `DF-1` is purged
- **THEN** a retried call of `DF-2` still gets the image from its stored result
