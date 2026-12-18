## MODIFIED Requirements

### Requirement: Live transcript
The task detail page SHALL show the task's transcript items across all runs in order and update them live via SSE. Agent text SHALL grow in place while it streams, on any replica, and be rendered as Markdown when the message is complete. Tool calls SHALL be collapsed to title, kind and status, expandable on tap. The end of a turn SHALL NOT be shown as a transcript item, except that a turn ended by an interrupt ends in the row of "Interrupted turns in the transcript".

#### Scenario: Streaming answer
- **WHEN** the agent streams a message in many chunks
- **THEN** one message element grows in place, updated at most every ~200 ms, and is replaced by rendered Markdown when the turn ends

#### Scenario: Tool call details
- **WHEN** the user taps a collapsed tool call
- **THEN** its input, output and diffs are shown as described in "Readable tool input and output", with all content escaped

#### Scenario: Turn ends
- **WHEN** a turn ends
- **THEN** no turn-end line appears (unless an interrupt ended the turn) and the agent's message is rendered as Markdown

#### Scenario: Viewer on another replica
- **WHEN** the page of `DF-31` is served by a replica that does not hold the agent stream of `DF-31`
- **THEN** the streaming message grows in place as on the replica that holds it

#### Scenario: Draft write while streaming
- **WHEN** a message streams and its draft is written while the page already shows text the draft does not contain yet
- **THEN** the message text on the page does not jump back and no part of it appears twice

#### Scenario: Late viewer
- **WHEN** a board member opens `DF-31` while a message has been streaming for 30 seconds
- **THEN** the page shows the text so far and the message keeps growing from there, without a repeated or missing part

### Requirement: Reconnect without gaps
SSE events SHALL carry the highest transcript item revision the page has received; on reconnect the server SHALL send every item changed after that revision. A page that reconnects with an id from before the upgrade to items SHALL receive the whole transcript once.

#### Scenario: Phone wakes up
- **WHEN** a phone loses the connection for a minute and reconnects
- **THEN** the items of that minute appear once, in order, and none twice

#### Scenario: Tool call finished while away
- **WHEN** a tool call shown as `in_progress` completes while the page is disconnected
- **THEN** after the reconnect the tool call shows `completed`

#### Scenario: Page from before the upgrade
- **WHEN** a page loaded before the upgrade reconnects with its old event id
- **THEN** its transcript is replaced once by the full transcript and then follows live

#### Scenario: Missed live text
- **WHEN** the page's replica misses a live text notification of a streaming message
- **THEN** the message shows the missing text within about one second and no text twice

## ADDED Requirements

### Requirement: Interrupted and truncated items
An interrupted agent message, thought or tool call SHALL show the marker "interrupted". A message or thought cut at the size cap SHALL show the marker "truncated". A turn ended by an interrupt SHALL show both the item markers and the row of "Interrupted turns in the transcript".
#### Scenario: Interrupt shows marker and row
- **WHEN** Peter Kurfer interrupts a turn while the agent streams a message
- **THEN** the message shows the marker "interrupted" at the end of the line under its bubble ("Linus · 10:53 · interrupted") and the row "Interrupted by Peter Kurfer" follows it

#### Scenario: Interrupted message
- **WHEN** a message was interrupted by a lost sandbox
- **THEN** the transcript shows its text so far, rendered as Markdown, with the marker "interrupted", followed by the row "Sandbox lost: <detail>" in the layout of "Interrupted by <name>" with the stop icon and the danger tint

#### Scenario: Interrupted thought rendered
- **WHEN** the user opens a thought that was interrupted
- **THEN** its text so far is rendered as Markdown

#### Scenario: Truncated thought
- **WHEN** a thought reached the 1 MiB cap
- **THEN** the collapsed thought row shows the marker "truncated" before the chevron

#### Scenario: Interrupted tool call
- **WHEN** a tool call was `in_progress` when the turn was interrupted
- **THEN** the tool call's collapsed row shows the marker "interrupted" in the place of its status, before the chevron, and the head of its tool call group shows "· 1 interrupted" and no running indicator

#### Scenario: Interrupted thought
- **WHEN** Peter Kurfer interrupts a turn while the agent streams a thought
- **THEN** the collapsed thought row shows "Thinking", the start of the thought and the marker "interrupted", and the row "Interrupted by Peter Kurfer" follows it

#### Scenario: Truncated message
- **WHEN** an agent message reached the 1 MiB cap
- **THEN** the line under the message's bubble ends with "· truncated"
