## REMOVED Requirements

### Requirement: Continuation summary content
**Reason**: Completed tool calls are no longer collapsed into a counted line ("Successful tool calls collapsed", "Failed call breaks a streak" no longer apply), and tool lines gain inputs and a recent window with outputs.
**Migration**: Replaced by "Continuation summary entries", "Continuation summary tool lines" and "Continuation summary recent window". The scenarios "Tool calls in the summary", "Agent messages of two runs stay separate" and "Hidden blocks" move there unchanged. Nothing is stored, so no data migrates.

## MODIFIED Requirements

### Requirement: Continuation summary size cap
The continuation summary SHALL stay within a fixed size cap. When the cap is exceeded, entries SHALL be dropped oldest first in this order: tool lines and agent messages outside the recent window, then tool outputs inside the recent window (their tool lines stay), then user messages outside the recent window, then entries inside the recent window. The newest entry SHALL always be kept (shortened if it alone exceeds the cap), exempt from the drop order.

#### Scenario: User messages kept at the cap
- **WHEN** the entries exceed the size cap and include tool lines and agent messages older than a user message
- **THEN** those tool lines and agent messages are dropped before the user message

#### Scenario: Recent outputs kept before old messages are dropped
- **WHEN** the entries exceed the size cap and old tool lines and agent messages outside the recent window exist
- **THEN** they are dropped before any output of the recent window

#### Scenario: Recent outputs dropped before user messages
- **WHEN** the entries still exceed the cap after all tool lines and agent messages outside the recent window are dropped
- **THEN** outputs of the recent window are removed oldest first before any user message is dropped

## ADDED Requirements

### Requirement: Continuation summary entries
The continuation summary SHALL contain the task title and description, the visible text of user messages (blocks marked `hidden` are left out), the agent text messages and one line per tool call, in transcript order.

#### Scenario: Tool calls in the summary
- **WHEN** run 1 executed a tool call titled `cargo test` that ended `failed` and run 2 starts
- **THEN** `Assign.continuation.summary` contains a line with `cargo test` and `failed`

#### Scenario: Agent messages of two runs stay separate
- **WHEN** the last agent message of run 1 and the first agent message of run 2 follow each other and carry the same message id
- **THEN** the summary has two agent entries

#### Scenario: Hidden blocks
- **WHEN** a user message has a hidden block
- **THEN** the summary does not contain its text

### Requirement: Continuation summary tool lines
A tool line SHALL contain the call's final title, kind and status and a short form of its input (command, paths, search pattern or URL, depending on the kind), cut to 160 bytes and without line breaks. Paths below the workspace SHALL be shown relative to it. Completed tool calls SHALL NOT be collapsed into a counted line.

#### Scenario: Command of an older call
- **WHEN** run 1 had 5 turns and its first turn executed the command `cargo build -p df-db`, which completed
- **THEN** the summary contains a tool line with `execute`, `cargo build -p df-db` and `completed`, and no output of that call

#### Scenario: Paths of an edit
- **WHEN** an edit call reports the location `/data/repo/src/billing/invoice.rs`
- **THEN** its tool line contains `src/billing/invoice.rs` and not `/data/repo`

#### Scenario: Long input
- **WHEN** a call's command is 2,000 bytes long
- **THEN** its tool line contains the first part of the command cut to 160 bytes and no line break

#### Scenario: Raw input cut by the runtime
- **WHEN** an execute call's raw input was cut by the runtime and is no longer valid JSON
- **THEN** its tool line shows the start of the raw input, cut to 160 bytes

#### Scenario: Completed calls stay individual
- **WHEN** run 1 executed 37 consecutive tool calls that all ended `completed` and the summary fits the cap
- **THEN** the summary contains 37 tool lines and no line `Tool: 37 calls completed`

### Requirement: Continuation summary recent window
For the tool calls of the last 2 turns of the earlier runs (the recent window), the summary SHALL also contain the call's output, cut to its first 512 and last 1,536 bytes, with diffs shown as path and changed line counts. The outputs of the recent window together SHALL NOT exceed 24 KiB; the outputs of its oldest calls SHALL be left out first.

#### Scenario: Output in the recent window
- **WHEN** the last turn of run 1 ran a command whose output is 10 KiB and ends with `error[E0425]`
- **THEN** the summary contains the first 512 and the last 1,536 bytes of that output, including `error[E0425]`, and a marker with the number of bytes cut

#### Scenario: Diff in the recent window
- **WHEN** the last turn of run 1 edited a file with a diff that adds 12 lines and removes 3
- **THEN** the summary shows the path with `+12 -3 lines` and not the diff text

#### Scenario: Window over its limit
- **WHEN** the recent window has 20 calls with 2 KiB of output each
- **THEN** the outputs of the oldest calls are left out until the rest fits 24 KiB, and their tool lines stay

### Requirement: Dropped entries named in the summary
When the size cap dropped whole entries, the continuation summary SHALL contain, right after the task header, one line with their number that says that the factory tool `search_history` finds earlier messages of the project and that hits of this task carry its key. Window outputs removed at the cap SHALL NOT count. Without dropped entries the line SHALL be absent.

#### Scenario: Entries dropped
- **WHEN** the cap drops 120 entries of runs 1 to 5 of task `DF-31` and run 6 starts
- **THEN** the summary has the line `[120 older entries left out. The factory tool search_history finds earlier messages of the project; hits of this task carry the key DF-31.]` after the task header

#### Scenario: Only window outputs removed
- **WHEN** the cap removes 3 outputs of the recent window and drops no entry
- **THEN** the summary has no line about left-out entries

#### Scenario: Nothing dropped
- **WHEN** all entries of run 1 fit the cap and run 2 starts
- **THEN** the summary has no line about left-out entries

### Requirement: Continuation summary strategy
The control plane SHALL build the continuation summary with the strategy `minion` only if the task's project has the setting `continuation_summary: minion` and the instance has a factory minion model; otherwise it SHALL use the strategy `mechanical`. Building the summary for an `Assign` SHALL NOT call a model.

#### Scenario: Default project
- **WHEN** run 2 of a task in a project with `continuation_summary: mechanical` starts
- **THEN** the summary is the mechanical summary and no minion request is sent

#### Scenario: Minion selected but off
- **WHEN** the project has `continuation_summary: minion`, no minion model is set and run 2 starts
- **THEN** the summary is the mechanical summary

#### Scenario: Assign does not wait for a model
- **WHEN** the project has `continuation_summary: minion`, the minion provider does not answer and run 2 starts
- **THEN** `Assign` is sent without waiting for the provider

### Requirement: Minion summary job at run end
The transaction that ends a run SHALL enqueue a `minion.continuation_summary` outbox job for the task when the effective strategy is `minion` and the task has no such job that is waiting and not yet claimed. The job SHALL run in an outbox dispatcher that handles no other kind. It SHALL end without a minion call when the task's ended runs have no events after the stored summary, the project's strategy is `mechanical` or the minion is off.

#### Scenario: Every end path enqueues
- **WHEN** run 1 of a task with strategy `minion` ends because its sandbox was lost
- **THEN** a `minion.continuation_summary` job for the task is enqueued in the same transaction

#### Scenario: Mechanical project enqueues nothing
- **WHEN** a run of a task in a project with `continuation_summary: mechanical` ends
- **THEN** no `minion.continuation_summary` job is enqueued

#### Scenario: Restart during a summary job
- **WHEN** the control plane restarts while a `minion.continuation_summary` job is pending
- **THEN** the job runs after the restart and the stored summary is updated

#### Scenario: Two quick run ends
- **WHEN** run 1 and run 2 of a task with strategy `minion` end before the dispatcher claims the job of run 1
- **THEN** the task has one waiting job, and one minion call covers both runs

#### Scenario: Run end while a job runs
- **WHEN** the job of run 1 is claimed and runs while run 2 ends
- **THEN** a second job is enqueued, and it covers the events of run 2

#### Scenario: Summary jobs do not delay titles
- **WHEN** 2 summary jobs wait for slow model responses
- **THEN** a pending `minion.task_title` job still runs without waiting for them

### Requirement: Stored minion summary
The control plane SHALL keep at most one stored summary per task with the id up to which it covers the transcript. A job SHALL send the previous summary and the oldest whole turns after that id that fit the input, stopping before the first event of a run that has not ended; on success it SHALL store the text with the id below the lowest event not sent, and enqueue a follow-up job when events remain. A lower id SHALL NOT replace a higher one; a failed job SHALL change nothing.

#### Scenario: Summary updated at run end
- **WHEN** run 1 of a task with strategy `minion` ends and the job succeeds
- **THEN** a stored summary exists for the task that covers the highest event id of run 1

#### Scenario: Next run end catches up
- **WHEN** the stored summary covers run 1, the job after run 2 was given up, and run 3 ends
- **THEN** the job after run 3 sends the events of runs 2 and 3 and the stored summary then covers run 3

#### Scenario: Backlog larger than the input
- **WHEN** the events after the stored summary fold to 600 KiB of entries and the job runs
- **THEN** it sends the oldest whole turns that fit, stores the id below the lowest event it did not send, and enqueues a follow-up job; after the follow-up jobs the stored summary covers all events and no event was skipped

#### Scenario: Interleaved turns at the input limit
- **WHEN** turn A has events 100 and 300, turn B has events 200 and 400, and only turn A fits the input
- **THEN** the job sends turn A and stores the cover id 199, and the next job sends events 200 to 400

#### Scenario: Late update of a covered call
- **WHEN** the stored summary covers event 100, the `tool_call` event of a call, and a late batch of the ended run stores its `failed` update as event 101
- **THEN** the next job sends that call's line with status `failed`

#### Scenario: Tool status after the cut
- **WHEN** a backlog is split into two jobs and a tool call of turn 7 ends `failed` in a later event of the same turn
- **THEN** no job cuts inside turn 7, and the summary sent with turn 7 shows the call as `failed`

#### Scenario: Late event of an ended run
- **WHEN** run 2 is active with events 500 to 520 and a late batch of the ended run 1 is stored as events 521 and 522, then a summary job runs
- **THEN** the stored summary covers at most event 499, and events 500 to 520 are sent by a later job once run 2 has ended

#### Scenario: Older job finishes last
- **WHEN** an attempt covering up to event 900 finishes after an attempt covering up to event 1,200 stored its result
- **THEN** the stored summary still covers event 1,200

### Requirement: Assign with a stored minion summary
With the strategy `minion` and a stored summary, `Assign` SHALL send the task header, the stored summary (at most 32 KiB: a longer one keeps its first 8 KiB and last 24 KiB with a cut marker) and the mechanical entries from the earlier of the first event after the covered id and the start of the recent window, within the size cap. Without a stored summary it SHALL send the mechanical summary.

#### Scenario: Stored summary used
- **WHEN** a stored summary covers all events of runs 1 and 2 and run 3 starts
- **THEN** `Assign.continuation.summary` contains the stored text under "Summary of earlier runs" and the mechanical entries of the last 2 turns under "Recent activity"

#### Scenario: Events after the stored summary
- **WHEN** the stored summary covers run 1, the job after run 2 was given up and run 3 starts
- **THEN** the summary contains the stored text and the mechanical entries of all events of run 2

#### Scenario: Long stored summary keeps the next step
- **WHEN** the stored summary is 40 KiB long and ends with the section "Next step" and run 3 starts
- **THEN** the summary contains the first 8 KiB and the last 24 KiB of the stored text, including "Next step", with a cut marker between them

#### Scenario: No stored summary yet
- **WHEN** the job after run 1 is still pending and run 2 starts
- **THEN** the summary is the mechanical summary and `Assign` is not delayed
