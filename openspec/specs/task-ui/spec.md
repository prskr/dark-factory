# task-ui Specification

## Purpose
The board member's view of delegated work: listing and creating tasks, following an agent's transcript live, sending follow-up messages and seeing runs, pull request and issue — usable on a phone (ADR-0035).

## Requirements

### Requirement: Task list
The UI SHALL list tasks in the chosen sort order (default: last update, newest first) with key, title, status cue, time of the last update and status line, and update statuses and order live without a reload. A task's last update SHALL be the latest of its creation, a status change and a rename. Agent output and queued messages that do not change the status SHALL NOT change it.

#### Scenario: Status changes while viewing
- **WHEN** a listed task changes from `queued` to `running`
- **THEN** the list shows the `running` cue (no badge) within 2 seconds without a page reload

#### Scenario: Status change moves a task up
- **WHEN** the list shows the default sort and the third task changes its status
- **THEN** within 2 seconds that task is listed first without a page reload, and its row shows the new update time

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

### Requirement: Transcript content is untrusted
All transcript content SHALL be rendered escaped; Markdown rendering SHALL NOT pass through raw HTML.

#### Scenario: HTML in agent output
- **WHEN** an agent message contains `<script>alert(1)</script>`
- **THEN** the page shows the text literally and no script runs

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

### Requirement: Message input
The task detail page SHALL have a message input that queues a message on the task. The draft SHALL survive SSE reconnects. Queued, undelivered messages SHALL be shown in the queued message stack above the input until the transcript shows them delivered.

#### Scenario: Follow-up message
- **WHEN** the board member sends "also add a test for X" on a `waiting` task
- **THEN** the message appears in the queued message stack and the task status becomes `queued`

### Requirement: Runs, PR and issue
The task details SHALL show the task's status line, links to the pull request and linked issue when they exist, project, persona, task branch and the runs, newest first. A run shows number, state, outcome, detail, start/end time, compact token counts (k and M, exact value as tooltip) for input, output, cache read and cache write per model from the gateway's usage records, and the number of requests with unknown usage. The run number SHALL link to that run in the transcript.

#### Scenario: Rate-limited run
- **WHEN** a run ended with outcome `rate_limited` and a retry time
- **THEN** the run list shows "rate limited" and the retry time

#### Scenario: PR opened
- **WHEN** the draft PR is opened while the page is open
- **THEN** the PR link appears without a reload

#### Scenario: Run order
- **WHEN** a task has runs #1, #2 and #3
- **THEN** the list shows #3 first and #1 last

#### Scenario: Jump to a run
- **WHEN** a board member clicks the number of a run in the runs list
- **THEN** the transcript scrolls to the divider of that run and does not jump back to the latest item

#### Scenario: Token table
- **WHEN** a run used model `claude-sonnet-5-5` with 182,000 input tokens
- **THEN** the run card shows the model name on its own line, `182k` under "in", and the tooltip shows `182000`

#### Scenario: Requests without usage
- **WHEN** two model requests of a run reported no usage
- **THEN** the run card shows "2 requests without usage" below the token table

#### Scenario: Usage refreshed at turn end
- **WHEN** a turn of a running run ends while the page is open
- **THEN** the run card shows the usage stored up to then without a reload

### Requirement: Attached PR marker
The task details SHALL follow the link of an attached pull request with an "attached" marker.

#### Scenario: Attached PR
- **WHEN** the details of `DF-13`, attached to Renovate's PR #40, are shown
- **THEN** the PR link is followed by an "attached" marker and the task branch is `renovate/serde-1.x`

### Requirement: Collapsible runs list
The runs list SHALL be collapsible to its header; it starts collapsed, shows the run count in its header and keeps its state across live updates.

#### Scenario: Closed by default
- **WHEN** a board member opens a task
- **THEN** the runs list is collapsed to its header with the run count

#### Scenario: Open runs
- **WHEN** a board member opens the runs list and a new run starts
- **THEN** the list stays open

### Requirement: Task details layout
From 768 px the sections above the runs SHALL stay fixed and the runs list SHALL scroll inside its own section, which fills the remaining height of the details column. The open runs section SHALL keep room for about two run cards; if the sections above leave less, the whole details body SHALL scroll instead. A long task description SHALL be cut after three lines, with the full text as its tooltip.

#### Scenario: Many runs
- **WHEN** a task has more runs than fit in the details column
- **THEN** the sections above the runs do not move and the runs list scrolls inside the Runs section

#### Scenario: Collapsed runs area
- **WHEN** the runs list is collapsed
- **THEN** only the Runs header remains below the fixed sections

#### Scenario: Long description
- **WHEN** the task description is longer than three lines
- **THEN** the details show three lines and the full text as tooltip

#### Scenario: Little room
- **WHEN** the sections above the runs leave room for fewer than about two run cards
- **THEN** the whole details body scrolls and the open runs list keeps room for two cards

### Requirement: Phone-ready task pages
Task list, new-task composer and task detail SHALL be usable at 390 px width: no horizontal page scrolling (code blocks scroll inside their block), touch-sized targets, no hover-only interactions. On phones the composer SHALL open as a bottom sheet.

#### Scenario: Long code line on a phone
- **WHEN** the transcript contains a 300-character code line
- **THEN** only that code block scrolls horizontally

#### Scenario: New task on a phone
- **WHEN** the floating New task button is tapped at 390 px width
- **THEN** the composer opens as a bottom sheet over the task list

### Requirement: Task workspace layout
At 1280 px and more, a task's page SHALL show the task list, the transcript with the message input and the task details side by side. From 768 to 1279 px the task list and the transcript SHALL be side by side and the details SHALL open as a panel over the transcript. Below 768 px the task list and the transcript SHALL be separate screens, with the details in a bottom sheet. Selecting a task SHALL NOT reload the task list.

#### Scenario: Selecting another task on desktop
- **WHEN** a board member clicks DF-11 in the list while DF-12 is open at 1440 px width
- **THEN** the transcript and details of DF-11 replace those of DF-12, the list keeps its scroll position and the URL becomes `/tasks/DF-11`

#### Scenario: Split-screen window
- **WHEN** a task is opened at 900 px width
- **THEN** the task list and the transcript are shown side by side, and the details button opens the details as a panel over the transcript

#### Scenario: Details on a phone
- **WHEN** the details button of DF-12 is tapped at 390 px width
- **THEN** a bottom sheet with status line, links, project, persona, branch and runs opens over the transcript

### Requirement: Task list filters
The task list SHALL filter by status group (Active = queued, running, rate limited, awaiting dependencies, waiting, blocked, in review, limit reached; Done = completed, cancelled, failed; All; Deleted) and by project (default: Active, all projects). The URL SHALL also take narrower filters `queued` (queued), `running` (running, rate limited) and `waiting` (the "Waiting" status group), which have no chip and select none. Filters SHALL be in the URL and apply to live updates.

#### Scenario: Live update respects filters
- **WHEN** the list shows Active tasks and a listed task becomes `completed`
- **THEN** the task leaves the list without a reload

#### Scenario: Narrower filter from a link
- **WHEN** `/tasks?status=queued` is opened
- **THEN** only queued tasks are listed, live updates keep that filter, and no status chip is marked current

#### Scenario: Task released from its dependencies
- **WHEN** the list shows Waiting tasks and a listed task leaves `awaiting_dependencies` for `queued`
- **THEN** the task leaves the list without a reload

#### Scenario: Active includes tasks that wait
- **WHEN** the task list opens with the default filter and there are tasks in `running`, `waiting`, `blocked` and `in_review`
- **THEN** all of them are listed, and the chips are Active, Done, All and Deleted

#### Scenario: Waiting task stays in Active
- **WHEN** the list shows Active tasks and a listed task goes from `running` to `waiting`
- **THEN** the task stays in the list

#### Scenario: Waiting from a project counter
- **WHEN** `/tasks?status=waiting` is opened from a project's Waiting counter
- **THEN** only tasks in awaiting dependencies, waiting, blocked, in review and limit reached are listed, and no status chip is marked current

#### Scenario: Deleted task leaves Done
- **WHEN** the list shows Done tasks and a listed task is deleted
- **THEN** the task leaves the list without a reload

#### Scenario: Deleted filter
- **WHEN** a board member opens `/tasks?status=deleted`
- **THEN** only deleted tasks are listed, each with its final status and deletion date

### Requirement: Project filter
From 768 px the project menu SHALL sit in the task list's title row and offer a search over project names and keys; below 768 px the list SHALL offer no project menu and is filtered by project from the Projects screen, showing the project as a removable filter.

#### Scenario: Filter by project
- **WHEN** the board member picks "Website" in the project menu
- **THEN** only tasks of project `WEB` are listed and the URL contains `project=WEB`

#### Scenario: Project search
- **WHEN** "fac" is typed into the project menu's search
- **THEN** the menu lists only "Dark Factory"

#### Scenario: Project filter on a phone
- **WHEN** a board member opens the task list of project `DF` from the Projects screen at 390 px width
- **THEN** only tasks of `DF` are listed, the list shows "Dark Factory" as a filter with a control to remove it, and the status chips still work

### Requirement: Task title display and rename
Wherever a task title is shown, a placeholder title (no title set yet) SHALL be marked as provisional. The transcript header SHALL let a board member rename the task inline, with explicit save and cancel controls; the new title SHALL appear in the list and header without a reload.

#### Scenario: Placeholder in the list
- **WHEN** a task was created and its persona has not set a title yet
- **THEN** the list shows the first sentence of its description in italics

#### Scenario: Rename
- **WHEN** the board member renames DF-15 to "Stop duplicate nightly backups"
- **THEN** list and header show the new title in regular style

#### Scenario: Cancel rename
- **WHEN** the board member edits the title and chooses cancel
- **THEN** the header shows the previous title and nothing is stored

### Requirement: New task composer
The UI SHALL offer a new-task composer, opened from the new-task action of the rail or bottom bar, with project, assignee (persona), one description field and an options menu holding the optional linked issue and the optional existing branch. Submitting it SHALL create the task through the task-management operations and open the new task.

#### Scenario: Create DF-1
- **WHEN** a board member submits the composer for project `DF` with a description
- **THEN** the new task `DF-1` opens with status `queued`

#### Scenario: Missing description
- **WHEN** the composer is submitted with an empty description
- **THEN** the composer stays open with an error and the chosen project and assignee kept

#### Scenario: Linked issue set
- **WHEN** issue 7 is entered in the options menu
- **THEN** the composer shows "Issue #7" as a removable chip and the task is created with issue number 7

#### Scenario: Existing branch set
- **WHEN** branch `renovate/serde-1.x` is entered in the options menu
- **THEN** the composer shows "Branch renovate/serde-1.x" as a removable chip and the task is created on that branch

#### Scenario: Rejected branch
- **WHEN** the composer is submitted with branch `renovate/serde-1.x` while `DF-13` holds it
- **THEN** the composer stays open with an error naming `DF-13` and the entered values kept

### Requirement: Conversation layout
The transcript SHALL read as a conversation: human messages aligned to the right, agent messages to the left, each with author name and time below it. Consecutive messages of one author SHALL show the avatar only once, at the last message. Tool calls SHALL be one-line rows between the messages with a tool icon in front, an expand chevron at the end and a thin separator line above and below, shared by consecutive tool calls. The start of each run SHALL be marked with a divider naming the run.

#### Scenario: Agent writes twice
- **WHEN** the agent sends two messages in a row, with a tool call between them
- **THEN** both agent messages are on the left, only the second shows the avatar, and the tool call is a collapsed one-line row between them

#### Scenario: Second run
- **WHEN** run #2 of a task starts
- **THEN** the transcript shows a divider "Run #2 started" with its start time before the run's first event

#### Scenario: Tool call row
- **WHEN** the transcript shows a tool call
- **THEN** the row starts with the tool icon, ends with a chevron and has a separator line above and below

#### Scenario: Consecutive tool calls
- **WHEN** two tool calls follow each other, also when the second arrives while the page is open
- **THEN** a single separator line is between them

#### Scenario: Expand a tool call
- **WHEN** a board member opens a tool call
- **THEN** the chevron points the other way and the input and output of the call are shown

### Requirement: Agent message author
The author of an agent message in the transcript SHALL be the persona's display name with its `@handle`, and its avatar the persona's generated avatar.

#### Scenario: Persona as author
- **WHEN** the agent of a task with persona `reviewer` ("Code Reviewer") sends a message
- **THEN** the message shows author "Code Reviewer @reviewer" and the avatar "CR"

### Requirement: Queued message stack
Undelivered messages of the task SHALL be shown as a stack directly above the message input, oldest first, with their queue time, not in the transcript. The stack SHALL have a header "N queued · <persona> reads them at the next turn" (for a `failed` or `completed` task: "N queued · sent with the next run"). It SHALL show at most three rows and scroll inside itself, so the message input keeps its position. A delivered message SHALL leave the stack and appear in the transcript as a normal message.

#### Scenario: Message while the agent works
- **WHEN** a board member sends a message during a turn
- **THEN** the message appears in the stack above the input, not in the transcript

#### Scenario: Message picked up
- **WHEN** the next turn starts with that message
- **THEN** it leaves the stack and appears in the transcript as the board member's message without a reload

#### Scenario: Many queued messages
- **WHEN** seven messages are queued
- **THEN** the header reads "7 queued · Linus reads them at the next turn", three rows are visible, the list scrolls to reach the others, and the message input is not pushed down

### Requirement: Authors in the queued stack
The queued message stack SHALL include messages queued by agents and the system. A row of an agent or system author SHALL start with the author's readable name (`<name>: `); a row of a human author SHALL have no prefix.

#### Scenario: Author prefix of non-human rows
- **WHEN** the stack holds a message queued by the agent "Linus", a message queued by the system with reason `task.assigned`, and a board member's message
- **THEN** the first row starts with "Linus: ", the second with "Task assignment: ", the third has no prefix, and neither the agent's nor the system's row offers edit or remove

### Requirement: Readable system authors
Messages authored by a system principal SHALL show a readable author name in the transcript and the queued message stack, never the reason code. The agent SHALL receive the same name in its author line. A reason without a defined name SHALL show "Dark Factory".

#### Scenario: Assignment message
- **WHEN** a board member opens a task whose first message was queued by the system with reason `task.assigned`
- **THEN** the message's author reads "Task assignment"

#### Scenario: Unknown reason
- **WHEN** a message was queued by a system principal with a reason that has no defined name
- **THEN** its author reads "Dark Factory"

### Requirement: Editing queued messages in the input
Each held-back message of a human in the stack SHALL offer edit and remove. Edit SHALL load the message into the message input, mark the input as editing a queued message with a way to cancel, and replace the send action by save; the message in the stack stays highlighted until saved or cancelled. Messages the agent has already received SHALL offer neither action.

#### Scenario: Edit and save
- **WHEN** a board member edits a queued message in the input and saves it
- **THEN** the stack shows the new text and the input is empty again

#### Scenario: Forwarded while editing
- **WHEN** the message is forwarded to the agent while it is being edited and the board member saves
- **THEN** the input keeps the edited text and shows "The agent has already received this message."

#### Scenario: Remove
- **WHEN** a board member removes a queued message
- **THEN** it disappears from the stack without a reload

### Requirement: Collapsible details column
At 1280 px and more, the details column SHALL have a control that collapses it to a narrow strip showing the task status and links to the pull request and issue, and a control in the strip that expands it again. The browser SHALL remember the choice across tasks and reloads.

#### Scenario: Collapse and reload
- **WHEN** a board member collapses the details at 1440 px width and reloads the page
- **THEN** the details are still collapsed and the transcript uses the freed width

### Requirement: Resizable side columns
From 768 px, the task or chat list SHALL have a handle on its right edge and, while it is a column or a slide-over and not collapsed, the details column SHALL have a handle on its left edge. Dragging a handle, its arrow keys (Shift for bigger steps), Home and End SHALL resize the column, and a double click SHALL restore the default width.

#### Scenario: Widen the details
- **WHEN** a board member drags the left edge of the details column at 1440 px width 80 px to the left
- **THEN** the details column is 80 px wider than by default and the transcript column is narrower by as much

#### Scenario: Reset
- **WHEN** a board member double-clicks the handle of a resized column
- **THEN** the column has its default width again and the browser forgets the width

### Requirement: Side column width limits and memory
A resized column SHALL stay at least 16 rem (list) or 300 px (details) wide, and the transcript column SHALL keep at least 360 px. The browser SHALL remember each width, and a window too small for it SHALL shrink the column without forgetting the width.

#### Scenario: Width survives a reload
- **WHEN** a board member widens the details column at 1440 px width by 80 px and reloads the page
- **THEN** the details column is still 80 px wider than by default

#### Scenario: Narrow window
- **WHEN** a board member who widened the list column narrows the window until the transcript column would drop below 360 px, then widens it again
- **THEN** the list column shrinks so the transcript keeps 360 px, and returns to the chosen width once there is room

### Requirement: Empty task list and workspace
When the task list has no entries for the current filters, it SHALL say so and offer to show all tasks. When no task is selected on a screen that shows the transcript column, that column SHALL say that no task is selected and offer the new-task action.

#### Scenario: No active tasks
- **WHEN** the task list is filtered to Active and no task is active
- **THEN** the list shows "No active tasks" and a link "Show all tasks"

#### Scenario: Workspace without selection
- **WHEN** `/tasks` is opened at 1440 px width
- **THEN** the transcript column shows "No task selected" and a New task button

### Requirement: Transcript follows the latest item
The transcript SHALL open scrolled to its last item, also when another task is opened from the list. While the reader is at the bottom of the transcript (within 48 px), new and growing items SHALL keep the last item in view. A reader who scrolled up SHALL NOT be moved by new items. Neither the transcript nor the page SHALL scroll past the last item, also when the last item is a pending question or approval card.

#### Scenario: Open a long task
- **WHEN** a board member opens a task whose transcript is longer than the viewport
- **THEN** the latest item is visible without scrolling

#### Scenario: Agent streams while at the bottom
- **WHEN** the reader is at the bottom and the agent's message grows or a new item arrives
- **THEN** the view stays at the bottom

#### Scenario: Reader scrolled up
- **WHEN** the reader scrolled up to earlier items and a new item arrives
- **THEN** the scroll position does not change

#### Scenario: Pending question at the end
- **WHEN** a board member opens a task whose transcript ends with a pending question card, on desktop or phone width
- **THEN** the card with its answer field is fully visible, no blank area follows it, and the page itself does not scroll

#### Scenario: Pending question arrives live
- **WHEN** the reader is at the bottom and a pending network-access approval card is appended
- **THEN** the card is fully visible and no blank area follows it

### Requirement: Mark done action
The details pane SHALL show the task status as a select above Project. Its menu SHALL list "Mark done" for every task except a `completed` or deleted one, disabled while the task is `queued` or `running`; a `completed` or deleted task shows the plain status name. Using it, and accepting the confirmation if one is needed, SHALL set the task to `completed` without a reload; the badge and the task list row update live. Tasks in `in_review` SHALL show an "In review" badge.

#### Scenario: Mark done from the status select
- **WHEN** a board member presses "Mark done" on a `waiting` task
- **THEN** the badge shows "Completed", the action disappears and the task moves to the "Done" filter

#### Scenario: Disabled while working
- **WHEN** the task is `running`
- **THEN** the status menu shows "Mark done" disabled

#### Scenario: Plain status when completed
- **WHEN** the task is `completed`
- **THEN** the details pane shows the status without a menu

#### Scenario: Deleted failed task
- **WHEN** a board member opens deleted `DF-4`, whose final status is `failed`
- **THEN** the details pane shows "Failed" without a menu

#### Scenario: Task started meanwhile
- **WHEN** the page of `DF-30` still offers "Mark done", `DF-30` has become `running`, its subtask `DF-33` is `waiting` with a PR, and a board member presses "Mark done"
- **THEN** the request is refused without a confirmation and without a request to the forge, and the pane shows `DF-30` as running

### Requirement: Notices as transcript rows
A runtime or control plane notice SHALL be shown as one line in the transcript, aligned with tool rows, with the `bot-message-square` icon, the notice code and the message, without a background box. The row SHALL be expandable (touch and keyboard) to show the full message. The level SHALL only tint the code. A notice row directly after a tool row or another notice row SHALL share its divider line.

#### Scenario: Notice row
- **WHEN** the transcript contains the notice `runtime.outbox_discarded`
- **THEN** it is one line with the icon in front, the code and the message, and a divider line above and below

#### Scenario: Long notice
- **WHEN** a notice message is longer than one line
- **THEN** the row shows it truncated and opening the row shows the full message

#### Scenario: Mixed rows
- **WHEN** a notice directly follows a tool call
- **THEN** both share one divider line between them

### Requirement: Hidden content blocks
By default, content blocks marked `hidden` SHALL NOT be shown in the transcript or in the queued message stack, and a message whose blocks are all hidden SHALL NOT be rendered. With the instance option `web.showHiddenBlocks` set, hidden blocks SHALL be shown in both places, visually distinct and labeled as an instruction for the agent, and a message of only hidden blocks SHALL be rendered. Hidden blocks SHALL still be delivered to the harness.

#### Scenario: Title instruction not shown
- **WHEN** a task without a title is created and the first run starts
- **THEN** the transcript shows the description as the user's message and does not show the `set_task_title` instruction

#### Scenario: Debug option
- **WHEN** `web.showHiddenBlocks` is `true` and the same transcript is opened
- **THEN** the instruction is shown below the description, muted, with the label "Instruction for the agent"

#### Scenario: Queued stack
- **WHEN** a message with a hidden block is queued and `web.showHiddenBlocks` is `false`
- **THEN** the queued stack shows only its visible text, and with the option set it also shows the hidden text

#### Scenario: Existing events
- **WHEN** a stored `UserMessage` event has no `hidden` key on its blocks
- **THEN** all its blocks are shown

### Requirement: Stop and cancel actions
The task detail SHALL offer "Interrupt" in the message box while a turn of the active run is running, "Stop run" for an active run in the status switch and in the run row, and "Cancel task" for tasks that can be cancelled, on phone and desktop. "Cancel task" SHALL ask for confirmation. All SHALL update the page live when the run and task change.

#### Scenario: Stop on a phone
- **WHEN** a board member taps "Stop run" at 390 px width on a running task
- **THEN** the run shows as finalizing and then `cancelled` without a page reload

#### Scenario: Interrupt only during a turn
- **WHEN** the agent finishes its turn and waits for input while the task page is open
- **THEN** the "Interrupt" button disappears from the message box without a page reload

#### Scenario: Interrupt without a turn
- **WHEN** a board member presses "Interrupt" just after the turn ended
- **THEN** the page shows the notice "No turn is running"

#### Scenario: Cancel needs confirmation
- **WHEN** a board member clicks "Cancel task"
- **THEN** nothing changes until the confirmation is accepted

### Requirement: Resume information
The task detail SHALL show the resume time of a task that waits for one, and the resume count when it is above 0.

#### Scenario: Rate-limited task
- **WHEN** a board member opens a `rate_limited` task with resume time 04:30
- **THEN** the page shows that the task resumes at 04:30

### Requirement: Reset workspace action
The task header SHALL offer "Reset workspace" in the task menu (see "Task menu"), not in the status select, for tasks without an active run, with a confirmation that names what is lost (unpushed commits, uncommitted changes without a WIP snapshot).

#### Scenario: Reset needs confirmation
- **WHEN** a board member chooses "Reset workspace" in the task menu
- **THEN** nothing changes until the confirmation is accepted

#### Scenario: Not in the status select
- **WHEN** a board member opens the status select of a task
- **THEN** it does not list "Reset workspace"

### Requirement: Forge activity as transcript rows
A forge activity event SHALL be shown as one line in the transcript in the notice row layout, tinted with the accent color and with its own icon: a commit icon for a push, a draft pull request icon for an opened draft PR, a pull request icon for a non-draft PR opened or marked ready, a webhook icon for a received webhook event. A rejected or failed push SHALL be tinted as an error and show the reason code. PR rows SHALL link to the PR URL. A webhook row SHALL link to its PR, issue or CI URL.

#### Scenario: Accepted push row
- **WHEN** the transcript contains an accepted push of `factory/task/DF-1` from `abc1234` to `def5678`
- **THEN** one row with the commit icon shows the branch and `abc1234..def5678`

#### Scenario: Rejected push row
- **WHEN** the transcript contains a push rejected with `df:non-fast-forward`
- **THEN** the row is tinted as an error and shows `df:non-fast-forward`

#### Scenario: Draft PR row
- **WHEN** draft PR #12 is opened while the page is open
- **THEN** a row with the draft pull request icon and a link to PR #12 appears without a reload, in order with the agent's output

#### Scenario: PR ready row
- **WHEN** the transcript contains PR #12 marked ready
- **THEN** one row with the pull request icon says PR #12 is ready for review and links to it

#### Scenario: Review webhook row
- **WHEN** the transcript contains a received webhook event for `alice` requesting changes on PR #12
- **THEN** one row with the webhook icon reads that `alice` requested changes on PR #12, links to PR #12, and no message bubble for the wake-up text is shown

#### Scenario: CI failure webhook row
- **WHEN** the transcript contains a received webhook event for the failed check `test` with URL `https://ci.example/run/7`
- **THEN** one row with the webhook icon names the check `test` and links to `https://ci.example/run/7`

### Requirement: Forge activity links are safe
A link in a forge activity row (PR or webhook) SHALL only be rendered for an `http` or `https` URL; any other URL SHALL be shown as text without a link.

#### Scenario: Unexpected scheme
- **WHEN** a forge activity event carries the URL `javascript:alert(1)`
- **THEN** the row shows the PR number without a link

#### Scenario: Unexpected scheme in a webhook row
- **WHEN** a received webhook event carries the CI URL `javascript:alert(1)`
- **THEN** the row shows the check name without a link

### Requirement: Creator and parent in the task details
The task details SHALL show the task's creator (the board member's name, the creating task's key with its persona, or "Routine · " with the routine's name at firing time, linked to the routines page of its project while the routine exists) and, if the task has a parent, the parent's key and title as a link to the parent task. The creator and parent SHALL follow the branch in the properties.

#### Scenario: Created by an agent
- **WHEN** a board member opens `DF-21`, created by the agent of `DF-19` (persona "CEO")
- **THEN** the details show "DF-19 · CEO" as creator and `DF-19` with its title as parent link

#### Scenario: Created by a board member
- **WHEN** a board member opens a task they created
- **THEN** the details show their name as creator and no parent

#### Scenario: Created by a routine
- **WHEN** a board member opens `DF-41`, created by routine "Nightly deps"
- **THEN** the details show "Routine · Nightly deps" as creator, linked to `/routines?project=DF`, and no parent

#### Scenario: Routine deleted
- **WHEN** routine "Nightly deps" was deleted after creating `DF-41`
- **THEN** the details of `DF-41` still show "Routine · Nightly deps" as creator, without a link

### Requirement: Dependencies in the task details
A task with dependencies or dependants SHALL show a collapsible "Dependencies" section with its entry count between the properties (and description) and the runs; other tasks SHALL NOT. Group "Waits for" SHALL list each dependency: key (linked), title, kind ("completion" or "done") and whether it is satisfied. Group "Needed by" SHALL list each dependant: key (linked), title, kind and status.

#### Scenario: Dependants
- **WHEN** `DF-24` depends on `DF-23` (done) and a board member opens `DF-23`
- **THEN** "Needed by" lists `DF-24` with kind "done" and its status

#### Scenario: No dependencies
- **WHEN** a task has neither dependencies nor dependants
- **THEN** its details show no Dependencies section

### Requirement: Dependencies section while waiting
The Dependencies section SHALL be open when the page loads while the task is `awaiting_dependencies` and closed otherwise; live updates SHALL keep the reader's choice. A satisfied dependency SHALL be marked without a reload. The status SHALL be shown as "awaiting dependencies".

#### Scenario: One of two satisfied
- **WHEN** `DF-23` waits for `DF-20` (completion, satisfied) and `DF-22` (done, not satisfied)
- **THEN** the section is open and "Waits for" lists both, `DF-20` marked satisfied and `DF-22` not

#### Scenario: Released while viewing
- **WHEN** the last dependency of the open task is satisfied
- **THEN** the status changes to `queued` and the dependency is marked satisfied without a reload; the section stays

#### Scenario: After release
- **WHEN** a board member opens `DF-23` after it has started
- **THEN** the Dependencies section is collapsed and, expanded, lists `DF-20` and `DF-22` as satisfied

### Requirement: Artifacts tab on the task page
Once a task has at least one artifact, the task details column SHALL have an Artifacts tab with the number of the task's artifacts, listing them as artifact cards. A task without artifacts SHALL have no Artifacts tab; when no other tab remains besides Overview, the details column SHALL keep its "Details" header without a tab bar. On phones the tab SHALL be part of the details bottom sheet.

#### Scenario: Research task
- **WHEN** a board member opens `DF-22` with the artifacts `findings.md` and `sources.md`
- **THEN** the Artifacts tab shows the count 2 and both cards

#### Scenario: No artifacts
- **WHEN** a board member opens a task without artifacts and without other tabs
- **THEN** the details column shows its "Details" header and no Artifacts tab

### Requirement: Artifacts tab appears with the first artifact
When the live transcript of an open task receives the task's first artifact-written event, the Artifacts tab SHALL appear without a page reload, whatever harness the agent runs in.

#### Scenario: First artifact
- **WHEN** a board member has a task without artifacts open and the agent writes `findings.md`
- **THEN** the Artifacts tab appears with the count 1 without a page reload

#### Scenario: Harness wraps the tool
- **WHEN** a board member has a task without artifacts open and its OpenCode agent writes `findings.md` from inside its `execute` tool
- **THEN** the Artifacts tab appears with the count 1 without a page reload

### Requirement: Artifact split view on the task page
From 768 px, opening an artifact from its card or from an artifact row in the transcript SHALL show it in the artifact split view next to the transcript, with the message input staying below the transcript, and SHALL collapse the details column to its strip. Closing the artifact SHALL restore the details column to the state it had before. Below 768 px opening an artifact SHALL open the artifact page full-screen.

#### Scenario: Desktop
- **WHEN** a board member opens `findings.md` of `DF-22` at 1440 px width
- **THEN** the transcript and the rendered `findings.md` are side by side, next to the task list, and the details column is collapsed to its strip

#### Scenario: Close restores details
- **WHEN** the details column was expanded before `findings.md` was opened and the board member closes the artifact
- **THEN** the details column is expanded again

#### Scenario: Phone
- **WHEN** a board member opens `findings.md` at 390 px width
- **THEN** the artifact page of `findings.md` is shown full-screen with a way back to the task

### Requirement: Collapsible task list
From 768 px, the task list column SHALL have a control that collapses it to a narrow strip and a control in the strip that expands it again. The browser SHALL remember the choice across tasks and reloads; the page SHALL work when browser storage is unavailable.

#### Scenario: Room for an artifact
- **WHEN** a board member collapses the task list at 1280 px width while an artifact is open
- **THEN** the transcript and the artifact share the freed width

#### Scenario: Collapse and reload
- **WHEN** a board member collapses the task list and reloads the page
- **THEN** the task list is still collapsed

### Requirement: Artifact rows in the transcript
An artifact-written event SHALL be shown as a transcript row with an artifact icon, the artifact name and its type that opens the artifact's current version. The harness's tool row of the call SHALL stay visible as an ordinary tool row; a failed call SHALL be shown by that tool row only.

#### Scenario: Agent writes findings
- **WHEN** the agent of `DF-22` writes `findings.md`
- **THEN** the transcript shows the tool row of the call and a row "findings.md · Markdown" that opens the artifact

#### Scenario: Harness wraps the tool
- **WHEN** the OpenCode agent of `DF-22` writes `findings.md` from inside its `execute` tool
- **THEN** the transcript shows the `execute` tool row and a row "findings.md · Markdown" that opens the artifact

#### Scenario: Failed write
- **WHEN** a `write_artifact` call of the agent of `DF-22` is rejected
- **THEN** the transcript shows its tool row and no artifact row

#### Scenario: Replaced later
- **WHEN** a board member opens the row of a `findings.md` that has since been replaced
- **THEN** the current content of `findings.md` is shown

### Requirement: Interrupted turns in the transcript
A turn that ended because of an interrupt SHALL end in the transcript with a row "Interrupted by <name>", using the name the interrupt was sent with.

#### Scenario: Interrupted turn
- **WHEN** a board member opens a task whose last turn "Peter Kurfer" interrupted
- **THEN** the transcript shows "Interrupted by Peter Kurfer" after the agent's last output of that turn

### Requirement: Task list sort
The task list's title row SHALL offer a sort menu at every width with "Recently updated" (default), "Least recently updated" and "Newest created". The menu button SHALL name the current sort as its accessible name and tooltip. Ties SHALL be broken consistently, so that rows with the same time do not swap between updates.

#### Scenario: Default sort
- **WHEN** `/tasks` is opened
- **THEN** the tasks are ordered by last update, newest first, and the menu button reads "Recently updated"

#### Scenario: Sort by creation
- **WHEN** a board member picks "Newest created" in the sort menu
- **THEN** the tasks are ordered by creation time, newest first, and the URL contains `sort=created`

#### Scenario: Sort on a phone
- **WHEN** the task list is opened at 390 px width
- **THEN** the sort menu is shown in the title row, and choosing an option sorts the list without horizontal page scrolling

### Requirement: Task list sort in the URL
The sort SHALL be part of the URL as `sort=updated-asc` or `sort=created`, and left out for the default (`sort=updated`); an unknown value SHALL fall back to the default. Status chips, the project filter, task links and live updates SHALL keep the chosen sort.

#### Scenario: Sort kept with filters
- **WHEN** the list shows `sort=updated-asc` and the board member picks the Done chip
- **THEN** the URL contains `status=done` and `sort=updated-asc`, and the Done tasks are ordered by last update, oldest first

#### Scenario: Live update keeps the sort
- **WHEN** the list shows `sort=created` and an older task changes its status
- **THEN** the task keeps its position

#### Scenario: Unknown sort value
- **WHEN** `/tasks?sort=bogus` is opened
- **THEN** the list uses the default sort

### Requirement: Collapsible task description
The "Description" section of the task details SHALL be collapsible by its header, and the header SHALL start with a chevron like the Runs and Dependencies headers: pointing right while collapsed and down while expanded. The browser's default disclosure marker SHALL NOT be shown.

#### Scenario: Collapsed description
- **WHEN** a task with a description is opened
- **THEN** the "Description" header shows a chevron pointing right

#### Scenario: Expanded description
- **WHEN** a board member activates the "Description" header
- **THEN** the description is shown and the chevron points down

### Requirement: Project and persona links in the task details
In the task details (the details column and the bottom sheet on phones), the project value SHALL link to the project's settings page `/projects/{key}`, and the persona value SHALL link to the persona list `/personas`.

#### Scenario: Open the project from a task
- **WHEN** a board member on `DF-21` chooses the project "Dark Factory" in the task details
- **THEN** `/projects/DF` opens

#### Scenario: Open the personas from a task
- **WHEN** a board member on `DF-21` chooses the persona "Linus" in the task details
- **THEN** `/personas` opens

### Requirement: Details tabs
The task details column SHALL have two tabs: Overview, holding the details shown so far plus the base task as a link when set, and Subtasks, listing the task's direct subtasks with key, title, status and their own done/total chip, below a progress bar of done over total. The Subtasks tab SHALL be shown only for tasks with subtasks, and both tabs SHALL update live.

#### Scenario: Feature task
- **WHEN** a board member opens `DF-30` with subtasks `DF-31` (`completed`) and `DF-32` (`running`)
- **THEN** the Subtasks tab lists both with their status and shows 1 of 2 done

#### Scenario: Task without subtasks
- **WHEN** a board member opens a task without subtasks
- **THEN** no Subtasks tab is shown

#### Scenario: Base task link
- **WHEN** a board member opens `DF-21` with base task `DF-20`
- **THEN** the Overview shows `DF-20` with its title as a link

### Requirement: Subtask progress on task rows
A task row in the task list SHALL show a done/total chip when the task has subtasks that are not `cancelled`. Done SHALL count direct subtasks that are `in_review` or `completed`; total SHALL count direct subtasks that are not `cancelled`. The chip SHALL update live.

#### Scenario: Partial progress
- **WHEN** `DF-30` has subtasks `in_review`, `completed`, `failed` and `cancelled`
- **THEN** its row shows 2/3

#### Scenario: No subtasks
- **WHEN** a task has no subtasks
- **THEN** its row shows no chip

#### Scenario: Only cancelled subtasks
- **WHEN** every subtask of a task is `cancelled`
- **THEN** its row shows no chip

### Requirement: Task list without chats
The task list and its counts SHALL contain only tasks of kind `task`.

#### Scenario: Chat in the project
- **WHEN** project `DF` has `DF-12-CHAT` and `DF-20`
- **THEN** the task list shows `DF-20` and not `DF-12-CHAT`

### Requirement: Parent chat link
When a task's parent is a chat, the task details SHALL show it as `<CHAT KEY> · <persona> · <topic>` linked to the chat page.

#### Scenario: Task created in a chat
- **WHEN** a board member opens `DF-20`, created by `DF-12-CHAT` of Linus with topic "Task dependencies plan"
- **THEN** the parent reads "DF-12-CHAT · Linus · Task dependencies plan" and links to `/chats/DF-12-CHAT`

### Requirement: Thinking rows
An agent thought SHALL be shown as one collapsible row in the tool row layout: a brain icon, the label "Thinking", the thought's first line as a truncated preview and a chevron that turns when open. Opening it (touch and keyboard) SHALL show the whole thought, as plain text while it streams and as Markdown once its turn has ended.

#### Scenario: Collapsed thought
- **WHEN** the transcript contains a thought starting with "Check the failing test first"
- **THEN** one row shows the brain icon, "Thinking", "Check the failing test first" truncated, and a chevron

#### Scenario: Open a finished thought
- **WHEN** the reader opens a thought of an ended turn that contains a fenced `rust` block
- **THEN** the thought is shown as Markdown with the block highlighted

### Requirement: Tool call groups
Two or more consecutive tool calls SHALL be shown as one collapsed group row with a tool icon, "N tool calls", the number of failed calls when there are any, a running indicator while a call is in progress, and a chevron. Thoughts and notices after a call of the group SHALL be part of it. Any other transcript item SHALL end the group. A request card raised during the streak SHALL be shown after the group. A single tool call SHALL be shown as a plain tool row.

#### Scenario: Streak of tool calls
- **WHEN** the agent makes 12 tool calls in a row, with two thoughts between them, and then writes a message
- **THEN** one group row reads "12 tool calls" and is followed by the agent's message

#### Scenario: Failed calls
- **WHEN** two of the 12 calls failed
- **THEN** the group row also shows "2 failed", tinted as an error

#### Scenario: Single call
- **WHEN** a tool call is directly preceded and followed by agent messages
- **THEN** it is shown as a plain tool row, not as a group

#### Scenario: Interrupted by a message
- **WHEN** 3 tool calls are followed by an agent message and then 4 more tool calls
- **THEN** the transcript shows a group of 3, the message, and a group of 4

#### Scenario: Approval request during a streak
- **WHEN** a network-access request is raised after the 4th of 9 consecutive tool calls
- **THEN** one group of 9 is shown, followed by the request card, live and after a reload

### Requirement: Expanding a tool call group
Opening a group row (touch and keyboard) SHALL show its tool calls, thoughts and notices nested below it, in order, each collapsed and expandable on its own. The open state of the group and of its nested rows SHALL be kept while the group updates.

#### Scenario: Open a group
- **WHEN** the reader opens a group of 5 tool calls
- **THEN** 5 collapsed tool rows are shown, indented below the group row, and opening one shows its details

#### Scenario: Group grows while open
- **WHEN** the group is open, one nested tool row is open, and a new tool call arrives
- **THEN** the count increases, the new call appears at the end of the nested list, and the group and the nested row stay open

### Requirement: Live tool call groups
Groups SHALL form and grow live in the same way as they are shown after a reload. A second consecutive tool call SHALL turn the plain tool row of the first one into a group.

#### Scenario: Second call arrives
- **WHEN** the page is open, one tool call is shown as a plain row, and a second consecutive tool call arrives
- **THEN** both are shown in one group row "2 tool calls", without a reload

#### Scenario: Reload matches live view
- **WHEN** the reader reloads the page after watching a turn with several tool streaks
- **THEN** the same groups with the same counts are shown

### Requirement: Readable tool input and output
Opened tool details SHALL show the input as pretty-printed, highlighted JSON, preceded by a highlighted shell line when the input has a top-level `command` string, which the JSON leaves out. Text output of a finished call SHALL be rendered as Markdown, fences highlighted by language; output of a running call SHALL stay plain text. Diffs SHALL be shown as line diffs (see "Line diff of a file change"), raw results as pretty-printed JSON. Input that is not valid JSON SHALL be shown as plain text.

#### Scenario: Console output
- **WHEN** a finished tool call's output is a fence tagged `console` containing `$ cargo test`
- **THEN** the output is shown as a highlighted code block without the fence markers

#### Scenario: Shell command input
- **WHEN** a tool call's input is `{"command":"cargo test -p df-web","timeout":120000}`
- **THEN** the details start with `cargo test -p df-web` highlighted as shell, followed by `{"timeout": 120000}` as indented, highlighted JSON, without `command`

#### Scenario: Command only
- **WHEN** a tool call's input is `{"command":"sleep 1"}`
- **THEN** the details show `sleep 1` highlighted as shell and no JSON block

#### Scenario: Invalid JSON input
- **WHEN** a tool call's input is not valid JSON
- **THEN** it is shown as plain escaped text

#### Scenario: Script in output
- **WHEN** a finished tool call's output contains `<script>alert(1)</script>`
- **THEN** the text is shown literally and no script runs

#### Scenario: Script in a diff
- **WHEN** a diff's new text contains `<script>alert(1)</script>`
- **THEN** the line is shown literally as an added line and no script runs

### Requirement: Tool call content loads when its row is opened
The task page, the chat page and the archived chat SHALL send a tool call row collapsed and without the call's content: file locations, input, output, result, diffs and the note "Truncated". This also holds for a new row that the live update adds. Opening the row (touch, mouse and keyboard) SHALL load and show the content, with "Loading…" until it arrives. Closing and reopening a row SHALL NOT load its content again.

#### Scenario: Page without tool call content
- **WHEN** a board member opens the page of `DF-31`, which has a finished tool call "Run tests" with the output `41 passed`
- **THEN** the page has the collapsed row with "Run tests", its kind and "completed", and `41 passed` is nowhere in the page

#### Scenario: Open a row with the keyboard
- **WHEN** the reader focuses the row "Run tests" and presses Enter
- **THEN** the row opens and shows its input and output as described in "Readable tool input and output", and the focus stays on the row

#### Scenario: Slow answer
- **WHEN** the reader opens a row and the answer takes two seconds
- **THEN** the opened row shows "Loading…" until the content replaces it

#### Scenario: Reopen a row
- **WHEN** the reader closes a row whose content was loaded and opens it again
- **THEN** the content is shown at once, without a request

#### Scenario: Row that arrived live
- **WHEN** a new tool call arrives on an open page and the reader opens its row
- **THEN** its content is loaded and shown

#### Scenario: Archived chat
- **WHEN** a board member selects archived `DF-3-CHAT` in the archive modal and opens a tool call row in its transcript
- **THEN** the content of the call is loaded and shown in the modal

### Requirement: Failed load of tool call content
When the content of a tool call cannot be loaded, its row SHALL stay open and show the button "Load content", and the page SHALL show an error toast. Pressing the button, or closing and opening the row, SHALL load the content again.

#### Scenario: No connection
- **WHEN** the reader opens a tool call row while the browser is offline
- **THEN** the row is open with the button "Load content", and a toast says that the server could not be reached

#### Scenario: Server error
- **WHEN** the server answers the load with an error
- **THEN** the row is open with the button "Load content", and a toast shows the error

#### Scenario: Try again with the button
- **WHEN** the connection is back and the reader presses "Load content" with the keyboard
- **THEN** the content is shown and the focus is on the row

#### Scenario: Try again by reopening
- **WHEN** the connection is back and the reader closes and opens the row
- **THEN** the content is shown

### Requirement: Live updates of an opened tool call row
When a tool call changes, its opened row SHALL stay open and show the newest content without an action of the reader and without an empty or loading state in between, also when the change arrives after a reconnect. An answer to a load that started before the change SHALL NOT replace the newer content.

#### Scenario: Running call finishes
- **WHEN** the row of a running tool call is open and the call finishes with the output `41 passed`
- **THEN** the row stays open and shows "completed" and `41 passed`

#### Scenario: Call finishes while the page is disconnected
- **WHEN** the row of a running tool call is open, the page loses its connection, the call finishes, and the page reconnects
- **THEN** the row is still open and shows the output of the finished call

#### Scenario: Change while the content loads
- **WHEN** the reader opens the row of a running tool call, the call finishes before the answer arrives, and then the answer with the older content arrives
- **THEN** the row shows the content of the finished call

### Requirement: Access to tool call content
The content of a tool call SHALL be served under its task or chat, with the access rules of that page. For a deleted task or chat the answer SHALL be `410 Gone`, also before its data is purged. For an unknown item, an item of another task or chat, and an item that is not a tool call, the answer SHALL be `404`.

#### Scenario: Not signed in
- **WHEN** a visitor who is not signed in requests the content of a tool call of `DF-31`
- **THEN** the visitor is sent to the sign-in, as for the page of `DF-31`, and gets no content

#### Scenario: Deleted task
- **WHEN** a board member has the page of `DF-31` open, `DF-31` is deleted, and the board member opens a tool call row
- **THEN** the answer is `410 Gone` without content

#### Scenario: Tool call of another task
- **WHEN** a board member requests a tool call of `DF-32` under `DF-31`
- **THEN** the answer is `404`

#### Scenario: Item that is not a tool call
- **WHEN** a board member requests an agent message of `DF-31` as a tool call
- **THEN** the answer is `404`

### Requirement: Webhook messages in the queued stack
A queued webhook message SHALL be shown in the queued message stack as the one-line summary of its event, after the author prefix, not as its hidden text.

#### Scenario: Review waiting for the next turn
- **WHEN** `alice` requests changes on PR #12 while the agent of `DF-1` is in a turn
- **THEN** the stack shows a row "Forge events: alice requested changes on PR #12"

### Requirement: Persona on task rows and in the task details
Each task list row SHALL show the task persona's avatar before the time, with the display name as its label. In the task details, the persona value SHALL show the avatar, the display name and the `@handle`, and no longer the harness. The persona value keeps linking to `/personas`.

#### Scenario: Task row
- **WHEN** task `DF-21` with persona `linus` ("Linus") is listed
- **THEN** its row shows the avatar "L" labelled "Linus"

#### Scenario: Task details
- **WHEN** a board member opens `DF-21`
- **THEN** the persona value shows the avatar "L", "Linus" and "@linus" and links to `/personas`

### Requirement: Selected details tab marked
The selected tab of the details column, on the task page and on the chat page, SHALL be marked by a 2 px accent line below its label and medium weight, like the settings page tabs; the other tabs SHALL be muted and regular weight. A tab's count SHALL be a plain muted number after its label, except the Subtasks count, which SHALL be the `done/total` pill of the task list (a plain number while no subtask is counted), and a tab and its count SHALL stay on one line.

#### Scenario: Artifacts tab open
- **WHEN** a board member opens the Artifacts tab of `DF-12`, which has 2 subtasks and 3 artifacts
- **THEN** "Artifacts 3" has the accent line and medium weight, "Overview" and "Subtasks" with the pill "0/2" are muted without a line, and the Artifacts count is a plain number

### Requirement: Transcript is announced to screen readers
The transcript of a task or chat SHALL be a log live region: screen readers SHALL announce items that the live update adds, without moving focus and without interrupting the user. The content of a tool call row SHALL NOT be announced on its own, neither when it loads nor when it changes.

#### Scenario: New agent message
- **WHEN** a screen-reader user reads the details of DF-12 and the agent's new message arrives through the live update
- **THEN** the screen reader announces the message after it finishes its current output, and focus stays where it was

#### Scenario: Open a tool call row
- **WHEN** a screen-reader user opens a tool call row whose output has 500 lines
- **THEN** the screen reader says that the row is expanded and does not start to read the 500 lines

### Requirement: Composer remembers project and assignee
When a board member submits the new-task composer, the browser SHALL remember the chosen project and assignee. When the composer opens without a preselected project or assignee, it SHALL preselect the remembered ones if they are still offered. The composer SHALL work when browser storage is unavailable.

#### Scenario: Next task in the same project
- **WHEN** a board member created a task in project `DF` for Linus and then opens the composer again from the rail
- **THEN** the composer shows project `DF` and assignee Linus

#### Scenario: Explicit choice wins
- **WHEN** the composer opens while the task list is filtered to project `OPS`, which preselects `OPS`, and `DF` is remembered
- **THEN** the composer shows project `OPS`

#### Scenario: Remembered project removed
- **WHEN** the remembered project is no longer offered
- **THEN** the composer shows its default project

#### Scenario: Storage blocked
- **WHEN** the browser blocks storage
- **THEN** the composer opens with its defaults and submitting it creates the task

### Requirement: Top-level tasks in the task list
With a status chip selected (Active, Done or All), the task list SHALL list only top-level tasks, and the status and project filters SHALL select among them. Active SHALL also list a top-level task in a final status while a task below it needs you. The link-only status filters (`queued`, `running`, `waiting`) SHALL list every matching task, subtasks included, as rows without disclosure control.

#### Scenario: Default list
- **WHEN** `DF-30` (top-level) has subtask `DF-31`, and `DF-40` was created by chat `DF-12-CHAT`
- **THEN** the default list shows `DF-30` and `DF-40`, and not `DF-31`

#### Scenario: Done parent with a waiting subtask
- **WHEN** a board member marked `DF-30` done while its subtask `DF-31` was `running` with an open PR and so stayed open, and `DF-31` becomes `waiting`
- **THEN** Active lists `DF-30` with the needs-you dot, its struck-through title and the status line "1 subtask needs you" until `DF-31` no longer needs you

#### Scenario: Project counter link
- **WHEN** `/tasks?status=waiting` is opened and subtask `DF-31` is `waiting`
- **THEN** `DF-31` is listed as its own row

### Requirement: Opening a task's subtasks
A top-level task row with subtasks SHALL have a disclosure control that opens or closes it. An open row SHALL list its direct subtasks right below it, indented one level, in the list's sort order and regardless of the status filter. The open rows SHALL be part of the URL (`open`, comma-separated task keys) and SHALL stay open across live updates and reloads.

#### Scenario: Open a task
- **WHEN** a board member activates the disclosure control of `DF-12`, whose subtasks are `DF-13` (`completed`) and `DF-16` (`waiting`)
- **THEN** `DF-13` and `DF-16` are listed indented below `DF-12`, and the URL holds `open=DF-12`

#### Scenario: Live update keeps it open
- **WHEN** `DF-12` is open and `DF-16` changes to `running`
- **THEN** within 2 seconds `DF-16` shows the new cue and is still listed below `DF-12`

#### Scenario: Task without subtasks
- **WHEN** a top-level task has no subtasks
- **THEN** its row has no disclosure control

### Requirement: List scoped to a subtask
A row listed below an open task or in a scoped list, whose task has subtasks, SHALL have a control that scopes the task list to that task (`parent` in the URL): the task first, then its direct subtasks indented one level, and a breadcrumb of "Tasks", every ancestor and the task's key. The scoped list SHALL hide the status chips and the project filter and SHALL update live.

#### Scenario: Second level
- **WHEN** `DF-12` is open and a board member activates the control of its subtask `DF-17`, whose subtasks are `DF-21` and `DF-22`
- **THEN** the list shows `DF-17` with `DF-21` and `DF-22` below it and the breadcrumb "Tasks › DF-12 › DF-17", and the row of `DF-17` has no disclosure control

#### Scenario: Back up one level
- **WHEN** the list is scoped to `DF-22`, a subtask of `DF-17`, and a board member activates "DF-17" in the breadcrumb
- **THEN** the list is scoped to `DF-17`

#### Scenario: Back to the top-level task
- **WHEN** the list is scoped to `DF-17` and a board member activates "DF-12" in the breadcrumb
- **THEN** the list shows the top-level tasks with the previous status and project filters and `DF-12` open

### Requirement: Breadcrumb links
In the breadcrumb of a scoped list, "Tasks" SHALL link to the top-level list with the previous status, project and sort, the top-level task SHALL link to that list with the task open, every other ancestor SHALL link to the list scoped to it, and the scoped task's own key SHALL NOT be a link.

#### Scenario: Breadcrumb of a third-level task
- **WHEN** the list is scoped to `DF-22` under `DF-17` under `DF-12`, with status filter Done
- **THEN** "Tasks" leads to `/tasks?status=done`, "DF-12" to `/tasks?status=done&open=DF-12`, "DF-17" to the list scoped to `DF-17`, and "DF-22" is plain text

### Requirement: Needs you
A task SHALL need you when it is `waiting`, `blocked` or `limit_reached`, or when it is `in_review`, unless it has a parent task and no pull request or pending pull-request job, or its project has `subtask_merge: parent-agent`, its base task is its parent and the parent is not final.

#### Scenario: Subtask in review, humans merge
- **WHEN** project `DF` has `subtask_merge: human` and subtask `DF-16` of `DF-12` is `in_review` with a PR
- **THEN** `DF-16` needs you

#### Scenario: Subtask in review, parent agent merges
- **WHEN** project `DF` has `subtask_merge: parent-agent` and subtask `DF-31` of the running `DF-30`, with base task `DF-30`, is `in_review` with a PR
- **THEN** `DF-31` does not need you

#### Scenario: Parent agent gone
- **WHEN** the same `DF-31` is `in_review` with a PR and `DF-30` was cancelled
- **THEN** `DF-31` needs you

#### Scenario: Research subtask without PR
- **WHEN** subtask `DF-22` of `DF-20` is `in_review` without PR and without pending PR job
- **THEN** `DF-22` does not need you

#### Scenario: Limit reached
- **WHEN** `DF-14` is `limit_reached`
- **THEN** `DF-14` needs you

### Requirement: Status cues on task rows
A task row SHALL show no status badge for `running` and for `completed`; a `completed` task's title SHALL be struck through. A task that needs you SHALL show the needs-you dot in place of its badge. Every other status SHALL keep its badge.

#### Scenario: Running task
- **WHEN** `DF-14` is `running`
- **THEN** its row shows no badge

#### Scenario: Done task
- **WHEN** `DF-10` is `completed`
- **THEN** its row shows no badge and its title is struck through

#### Scenario: Failed task
- **WHEN** `DF-8` is `failed`
- **THEN** its row shows the failed badge

### Requirement: Needs-you dot
A row SHALL show the needs-you dot when its task or any task below it needs you, next to the task's own cue (badge or struck-through title). When only tasks below it need you, its status line SHALL read "1 subtask needs you" or "N subtasks need you", unless the row shows a resume time. The dot SHALL update live.

#### Scenario: Running parent
- **WHEN** `DF-12` is `running` and one task below it needs you
- **THEN** `DF-12` shows the dot before its key, no badge, and the status line "1 subtask needs you"

#### Scenario: Failed parent
- **WHEN** `DF-8` is `failed` and two tasks below it need you
- **THEN** `DF-8` shows the failed badge, the dot and "2 subtasks need you"

#### Scenario: Two levels down
- **WHEN** `DF-22`, a subtask of `DF-17`, which is a subtask of `DF-12`, becomes `blocked`
- **THEN** within 2 seconds the rows of `DF-17` and `DF-12` show the dot

#### Scenario: Running parent without waiting subtasks
- **WHEN** `DF-14` is `running` and none of the tasks below it needs you
- **THEN** its row shows no dot and its own status line

### Requirement: Generate a task title
The inline title rename of the transcript header SHALL have a button at the right end of the title input, labeled "Generate title from the description" (wand icon), that runs a `task-title` minion call with the task description. The answer SHALL replace the text in the title input without storing it; the board member saves it with the rename controls (source `user`) or cancels.

#### Scenario: Title after a failed job
- **WHEN** the minion is on, the `task-title` job of DF-15 was given up, and a board member opens the rename and presses the button
- **THEN** the title input shows a generated title, and saving it stores it with source `user`

#### Scenario: Cancel the suggestion
- **WHEN** a board member presses the button and then chooses cancel
- **THEN** the header shows the previous title and nothing is stored

### Requirement: Generate title button states
While its call runs, the generate title button SHALL show progress and be disabled, and the title input SHALL be read-only. A failed call SHALL show "The factory minion could not write a title. Try again." under the input and keep the input unchanged. The button SHALL be disabled with an explanation as its tooltip while the minion is off or the task description is empty.

#### Scenario: Empty description
- **WHEN** the minion is on and a board member opens the rename of a task with an empty description
- **THEN** the button is disabled and its tooltip is "The task has no description to make a title from."

#### Scenario: Call fails
- **WHEN** the minion's provider is down and a board member presses the button
- **THEN** the error text is shown under the title input and the input keeps its text

#### Scenario: Minion off
- **WHEN** the minion is off and a board member opens the rename of DF-15
- **THEN** the button is disabled and its tooltip is "The factory minion is off. Turn it on in Settings → Model providers."

### Requirement: Read-only marker
The Overview of a task of kind `task` with a read-only workspace SHALL show a neutral chip "Read-only" in its Now section, right-aligned on the row of the "Now" label. The marker SHALL NOT name a purpose such as a review. The Overview SHALL leave out the Branch row of a task without a branch. The new-task composer SHALL NOT offer a read-only option.

#### Scenario: Read-only subtask
- **WHEN** a board member opens read-only subtask `DF-21` with base task `DF-20`
- **THEN** the Now section shows the "Read-only" chip on the row of the "Now" label, the properties show `DF-20` as the base task link and no Branch row

#### Scenario: Writable task
- **WHEN** a board member opens writable task `DF-22` with base task `DF-20`
- **THEN** the Overview shows `DF-20` as the base task link and its Branch row, without a "Read-only" chip

#### Scenario: Composer
- **WHEN** a board member opens the options menu of the new-task composer
- **THEN** it offers no read-only option

### Requirement: Line diff of a file change
An opened tool call SHALL show each diff as a block with the file path, the number of added and removed lines, and a unified line diff: changed lines with up to 3 unchanged lines around them, added lines marked `+` on a green tint, removed lines marked `-` on a red tint, and the unchanged lines between two hunks as one row with their count. A tool call with a diff SHALL show its diffs and text output but not its input and raw result: the diff shows the change, the row its status.

#### Scenario: Input and raw result left out
- **WHEN** a board member opens a tool call with input `{"path":"src/money.rs"}`, a raw result and a diff of `src/money.rs`
- **THEN** the details show the diff block and no Input or Result block

#### Scenario: One line changed
- **WHEN** a board member opens a tool call with a diff of `src/cart/total.ts` from `a\nb\nc\nd\ne\nf\ng\nh\ni` to `a\nb\nc\nd\nE\nf\ng\nh\ni`
- **THEN** the block shows `src/cart/total.ts`, "+1 −1", the unchanged lines `b` to `d` without a tint, `- e` on the red tint, `+ E` on the green tint and the unchanged lines `f` to `h` without a tint; `a` and `i` are not shown

#### Scenario: Two changes far apart
- **WHEN** a diff changes line 2 and line 20 of a 25-line file
- **THEN** the block shows two hunks with a row "⋯ 11 unchanged lines" between them

### Requirement: Changed words within a line
In a run of removed lines followed by added lines, the n-th removed line SHALL be paired with the n-th added line, and the changed words of a pair SHALL be shown on a stronger tint of the line's colour. A pair sharing less than half of its text, leading indentation not counted, and a line without a partner SHALL show line tints only. The emphasis SHALL keep the syntax colours and the text.

#### Scenario: One word changed
- **WHEN** a board member opens a tool call with a diff of `src/money.rs` that changes the line `let total = 0;` to `let total = 1;`
- **THEN** `0` in the removed line is on the stronger red, `1` in the added line on the stronger green, the rest of both lines on their line tints, and `let` keeps the keyword colour

#### Scenario: Line rewritten
- **WHEN** a diff changes the line `let total = 0;` to `return sum(items.map(round));`
- **THEN** both lines show their line tints and no word on a stronger tint

#### Scenario: Unpaired lines
- **WHEN** a diff replaces three consecutive lines by one line that differs from the first of them in one word
- **THEN** that word is emphasised in the first removed line and in the added line, and the second and third removed lines show their line tint only

#### Scenario: Unknown extension
- **WHEN** a diff of `data/notes.unknownext` changes the line `count 3` to `count 4`
- **THEN** `3` and `4` are emphasised on plain escaped lines

### Requirement: Syntax highlighting in diffs
The code in diff lines SHALL be highlighted by the file extension of the diff's path, in the configured code theme, as fenced code in agent messages is. A line SHALL be highlighted in the context of its whole text, so a line inside a multi-line comment or string keeps that colour. A path whose extension the highlighter does not know SHALL show plain lines.

#### Scenario: Rust file
- **WHEN** a board member opens a tool call with a diff of `src/money.rs` that adds the line `let total = 0;`
- **THEN** the added line shows `let` in the keyword colour of the code theme

#### Scenario: Line inside a block comment
- **WHEN** a diff of `src/lib.rs` changes the second line of a three-line `/* … */` comment
- **THEN** the removed and the added line are shown in the comment colour

#### Scenario: Markdown file
- **WHEN** a diff of `docs/setup.md` adds the line `## Install`
- **THEN** the added line shows `Install` in the function colour of the code theme, and the `##` marker in the text colour

#### Scenario: Unknown extension
- **WHEN** a diff's path is `data/notes.unknownext`
- **THEN** its lines are shown as plain escaped text with their tints

#### Scenario: Readable in both themes
- **WHEN** no code themes are configured and a board member opens a tool call with a diff in the light and in the dark theme
- **THEN** every text of the diff block, highlighted code and emphasised words included, meets the minimum contrast of the page contrast check

### Requirement: New file in a diff
A diff without old text SHALL be shown as a new file: a "New file" badge next to the path and every line of the new text as an added line.

#### Scenario: File created
- **WHEN** a board member opens a tool call whose diff for `docs/setup.md` has no old text and a new text of 3 lines
- **THEN** the block shows "New file", "+3" and the 3 lines as added lines

### Requirement: Diffs of the same file in one block
Consecutive diffs of a tool call for the same path SHALL be shown in one block under one path, their hunks separated by a gap row without a count (the distance is unknown) and their counts added up.

#### Scenario: Edit in two places
- **WHEN** a tool call has two consecutive diffs for `src/money.rs`, each changing one line
- **THEN** the details show one block for `src/money.rs` with "+2 −2" and two hunks separated by a gap row "⋯" without a count

### Requirement: Shortened and omitted diffs
A diff marked truncated SHALL say so in its block: with text, the block SHALL show the kept lines and state that parts of the file are not shown; without text, the block SHALL show the path and state that the change is too large to show. A block that merges several diffs and shows lines SHALL state that part of the change is too large to show when one of them holds no text, instead of the note for shortened diffs.

#### Scenario: Large file with a small change
- **WHEN** a board member opens a tool call whose diff is marked truncated and holds the changed line with its shared lines
- **THEN** the block shows the hunk and the note "Shortened: parts of the file are not shown"

#### Scenario: Change too large
- **WHEN** a diff is marked truncated and holds no text
- **THEN** the block shows the path and "This change is too large to show", no line counts and no diff lines

#### Scenario: Merged block with a part too large
- **WHEN** consecutive diffs of one path are merged and one of them is marked truncated and holds no text
- **THEN** the block shows the lines of the other diffs and the note "Part of this change is too large to show", which replaces "Shortened: parts of the file are not shown"

### Requirement: Edit calls without a diff
An edit tool call without diff content SHALL show its input, output and raw result as other tool calls do.

#### Scenario: Harness without diffs
- **WHEN** a board member opens an edit tool call with input `{"path":"src/money.rs"}`, the output "derive(Deserialize) added" and no diff
- **THEN** the details show the Input and Output blocks and no diff block

### Requirement: Diff lines do not widen the page
A long diff line SHALL scroll inside its block; the page SHALL not scroll sideways, on a phone and on a desktop.

#### Scenario: Long line on a phone
- **WHEN** a board member opens a tool call with a diff line of 400 characters at a width of 390 px
- **THEN** the diff block scrolls sideways and the page does not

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

### Requirement: Context usage bar in the run card
A run card SHALL show, below the token table (after the "requests without usage" line, before the memory part), a line with the label "Context" and the text "used / size, percent" above a bar when the run has a stored context usage: `used` and `size` in the compact k and M format (exact values as tooltip) and the percent of `used` in `size`, rounded and capped at 100. A run without a stored value SHALL show no bar.

#### Scenario: Value shown
- **WHEN** the run has 142000 used of 200000
- **THEN** the run card shows "142k / 200k, 71%" with a bar filled to 71%, and the tooltip shows `142000 / 200000`

#### Scenario: No value
- **WHEN** the harness of the run never reported a context usage
- **THEN** the run card shows no context bar

#### Scenario: Window exceeded
- **WHEN** the run has 210000 used of 200000
- **THEN** the bar is full and the text shows "210k / 200k, 100%"

#### Scenario: Ended run
- **WHEN** a run ended with 90% context usage
- **THEN** its card still shows the bar at 90%

### Requirement: Context bar accessibility and refresh
The context bar SHALL expose its values as a meter for assistive technology and SHALL update without a reload when the stored value changes.

#### Scenario: Meter for assistive technology
- **WHEN** the run has 142000 used of 200000
- **THEN** the bar has role `meter` with minimum 0, maximum 200000 and current value 142000

#### Scenario: Live update
- **WHEN** the harness of a running run reports a new value while the page is open
- **THEN** the bar shows it without a reload

### Requirement: Bar colour
The context bar SHALL be in the neutral colour below 50%, in the warning colour from 50% and in the danger colour from 95%. From 50% the "used / size, percent" text SHALL take the colour of the bar; below 50% it stays in the muted text colour.

#### Scenario: Below 50%
- **WHEN** the run is at 49%
- **THEN** the bar is neutral and the text is muted

#### Scenario: From 50%
- **WHEN** the run is at 50%
- **THEN** the bar and the text are in the warning colour

#### Scenario: From 95%
- **WHEN** the run is at 95%
- **THEN** the bar and the text are in the danger colour

### Requirement: Factory tool call titles alike for every harness
A transcript view (task and chat) SHALL show a tool call of origin `FACTORY` with the title `factory: <tool>`, where `<tool>` is the factory tool's name, whatever title the harness sent, unless another requirement gives that call its own title (the delegation row of `create_task`). This holds for transcript events stored before the change too. A tool call of origin `HARNESS` SHALL keep the title the harness sent.

#### Scenario: Mistral Vibe factory tool
- **WHEN** the transcript shows a Vibe tool call of origin `FACTORY` titled `mcp_factory.ask_question`
- **THEN** its title reads `factory: ask_question`

#### Scenario: Claude Code factory tool
- **WHEN** the transcript shows a Claude Code tool call of origin `FACTORY` titled `factory: ask_question`
- **THEN** its title reads `factory: ask_question`

#### Scenario: Tool of another MCP server
- **WHEN** the transcript shows a tool call of origin `HARNESS` titled `mcp_ext.kaneo_search`
- **THEN** its title reads `mcp_ext.kaneo_search`

### Requirement: Task menu
The task header SHALL end with a borderless three-dot button that opens the task menu with the items "Export", "Reset workspace" and "Delete" (danger tone), in this order. "Delete" is disabled with a tooltip naming the blocking subtask when the task is not deletable.

#### Scenario: Deleted task has no menu
- **WHEN** a board member opens deleted `DF-1`
- **THEN** the header shows no task menu button and no pull request button

#### Scenario: Menu of a completed task
- **WHEN** a board member opens the task menu of completed `DF-10`
- **THEN** it lists "Export", "Reset workspace" and "Delete", and "Delete" is enabled

#### Scenario: Delete disabled in the menu
- **WHEN** a board member opens the task menu of `DF-19` whose subtask `DF-21` is running
- **THEN** "Delete" is disabled and its tooltip says "DF-21 is still running"

### Requirement: Deleted tasks only under the Deleted filter
The task list filters Active, Done and All and the link-only filters SHALL NOT list deleted tasks; the Deleted filter SHALL list only deleted tasks, top-level tasks and subtasks alike, each subtask as its own row.

#### Scenario: Deleted subtask in the Deleted filter
- **WHEN** `DF-21` was deleted with its parent `DF-19` and a board member opens `/tasks?status=deleted`
- **THEN** both `DF-19` and `DF-21` are listed

#### Scenario: All filter
- **WHEN** `DF-1` is deleted and a board member opens the task list with the All filter
- **THEN** `DF-1` is not listed

### Requirement: Deleted subtasks in open rows
An open task row and a list scoped to a task SHALL NOT list deleted subtasks. The task page SHALL still link them with the "deleted" marker.

#### Scenario: Open a task with a deleted subtask
- **WHEN** `DF-12` has subtasks `DF-13` (deleted) and `DF-16` (`waiting`) and a board member opens the row of `DF-12`
- **THEN** only `DF-16` is listed below `DF-12`, and the page of `DF-12` still links `DF-13` with the "deleted" marker

### Requirement: Deleted tasks in the project counters
The project counters (Queued, Running, Waiting, Done) SHALL NOT count deleted tasks.

#### Scenario: Done counter after a deletion
- **WHEN** project `DF` has 10 done tasks and one of them is deleted
- **THEN** the Done counter of `DF` shows 9

### Requirement: Delete action
The task menu SHALL offer Delete to board members on every instance, whether or not a retention period is set; it SHALL be enabled when the task is deletable (`task-retention`). The confirmation "Delete <key>?" SHALL name what is removed ("Removed") and what stays ("Stays"), as the tombstone rules of `task-retention` define them, list the subtasks deleted with the task, say that it cannot be undone, and offer "Export first". Its buttons SHALL be "Export first" (left), "Cancel" and "Delete".

#### Scenario: Confirmation layout
- **WHEN** a board member clicks Delete on `DF-19`
- **THEN** the dialog reads "Deletes DF-19 and its subtasks. This cannot be undone.", has the blocks "Removed", "Stays" and "Deleted with it" (a row per subtask: key, title, links "Open" and "Export"; on a phone one link to the subtask page), and the hint "“Export first” exports DF-19 only, not its subtasks."

#### Scenario: Export running
- **WHEN** "Export first" is running for `DF-1`
- **THEN** the button reads "Exporting…" and the hint reads "Preparing DF-1.zip. Delete is enabled when the download is complete."

#### Scenario: Export failed text
- **WHEN** the export of `DF-1` failed
- **THEN** the hint reads "Export failed. Nothing was deleted. Press “Export first” to try again." and Delete is enabled

#### Scenario: Confirm delete
- **WHEN** a board member clicks Delete on completed `DF-1` and confirms
- **THEN** the page reloads as the deleted task page

#### Scenario: Confirmation names removed and kept data
- **WHEN** a board member clicks Delete on completed `DF-1`
- **THEN** the confirmation names as removed the transcript, messages, artifacts, workspace, description, completion summary, status line, PR body and each run's detail text and summary, and as kept the title, status, PR link, run numbers, outcomes and times, and usage

#### Scenario: Delete without retention
- **WHEN** the instance has no retention period and a board member opens completed `DF-1`
- **THEN** the Delete action is offered and enabled

#### Scenario: Export first
- **WHEN** a board member clicks "Export first" in the delete confirmation of `DF-1`
- **THEN** `DF-1.zip` downloads, the confirmation stays open with its Delete button disabled until the control plane has sent the complete archive, and `DF-1` is not deleted until the board member confirms

#### Scenario: Export first fails
- **WHEN** the export started by "Export first" for `DF-1` ends with an error
- **THEN** the confirmation says that the export failed, offers "Export first" again, and `DF-1` is not deleted

#### Scenario: Confirm names the subtasks
- **WHEN** a board member clicks Delete on completed `DF-19` with completed subtasks `DF-21` and `DF-22`
- **THEN** the confirmation lists `DF-21` and `DF-22` as deleted too, each linked to its own page and Export, and says that "Export first" exports `DF-19` only

#### Scenario: Not deletable
- **WHEN** a board member opens `DF-19` whose subtask `DF-21` is running
- **THEN** the Delete action is disabled with a tooltip naming `DF-21`

### Requirement: Export action
The task menu SHALL offer Export to board members for every task that is not deleted, in any status (`task-export`). The export warning dialog "Export <key>?" SHALL say "The archive contains everything the transcript and artifacts contain, including secrets that were pasted or printed. No import is promised: the format is versioned, but there is no way to read an archive back into Dark Factory." and offer "Cancel" and "Download".

#### Scenario: Export a running task
- **WHEN** a board member clicks Export on running `DF-3`
- **THEN** the export warning is shown and confirming downloads `DF-3.zip`

### Requirement: Deleted task page
A deleted task's page SHALL show its key, title, final status, PR link, parent, creator, runs (number, outcome, times) and usage, and a banner "Deleted on <date> by <deleter>; transcript, messages and artifacts were removed". It SHALL show no transcript, no message input, no artifacts, no task menu and no actions; the details show no run detail text. In the Deleted filter each row shows the final status badge and the deletion date.

#### Scenario: Open a deleted task
- **WHEN** a board member opens deleted `DF-1`
- **THEN** the page shows the banner, the title, the PR link and the runs, and no transcript or message input

### Requirement: Links to deleted tasks
Every link to a deleted task (parent, subtasks, dependencies, memory provenance, related tasks) SHALL stay and SHALL show the key and title with a grey "deleted" marker after the title. The Memory section of a deleted task's run lists the changed memories ("Created m57") and "Open in Memory tab".

#### Scenario: Dependency deleted
- **WHEN** a board member opens `DF-24`, which depends on deleted `DF-23`
- **THEN** the details show `DF-23` with its title and a "deleted" marker, linked to the deleted task page

### Requirement: Deletion date on the task page
When automatic retention applies to a task, the details SHALL have a block "Retention" below Properties that offers the action Keep (a button on the same row as the state text, vertically aligned with it), and when its due date is at most 7 days away it SHALL also show "Will be deleted on <date>". A kept task SHALL show "Kept; not deleted automatically" with the action to remove the exemption.

#### Scenario: Keep a task
- **WHEN** `DF-1` shows "Will be deleted on 2026-12-01" and a board member clicks Keep
- **THEN** the page shows "Kept; not deleted automatically" and `DF-1` leaves the project's retention list

### Requirement: Retention settings of a project
The General tab of the project settings SHALL have a group "Task retention" with the select "Delete closed tasks after" (Instance default, Own period, Never; a days field with Own period) showing the effective retention period, and list the tasks due in the next 7 days with their due dates and the action Keep. Only an admin SHALL change the period; before saving a shorter period, the confirmation SHALL name how many tasks become due and when.

#### Scenario: Project sets its own period
- **WHEN** an admin sets 30 days for project `DF` while the instance default is 180 days
- **THEN** the confirmation names the number of tasks that become due 7 days from now, and after saving the settings show 30 days and the tasks of `DF` due in the next 7 days

#### Scenario: Board member without admin
- **WHEN** a board member without the role `admin` opens the project settings of `DF`
- **THEN** the retention period is shown read-only and the list with Keep is available

### Requirement: Mark done asks before it cancels subtasks
If "Mark done" would cancel subtasks, or if the forge gives no answer about the PR of a subtask, the page SHALL show a confirmation that lists both kinds, the cancelled ones with the reason (unfinished, or PR closed without a merge), and nothing SHALL change until it is accepted. Once accepted, the subtasks SHALL be closed by their state at that moment, without another question. Otherwise "Mark done" SHALL work without a confirmation.

#### Scenario: Confirmation lists the subtasks
- **WHEN** `DF-30` is `waiting`, its subtask `DF-33` is `running` without a PR, the PR of `DF-34` was closed without a merge, and a board member presses "Mark done"
- **THEN** a dialog with the title "Mark DF-30 done?" says "Cancels DF-33 (unfinished) and DF-34 (its pull request was closed without a merge). Runs stop and queued messages are discarded.", offers "Keep task" and "Mark done", and no status has changed

#### Scenario: Confirmed
- **WHEN** the board member accepts that confirmation
- **THEN** `DF-30` shows "Completed" without a reload and `DF-33` is `cancelled`

#### Scenario: Unknown state
- **WHEN** the forge can't be reached, the only subtask `DF-31` of `DF-30` is `in_review` with a PR, and a board member presses "Mark done"
- **THEN** a dialog with the title "Mark DF-30 done?" says only "DF-31 stays open, the forge did not answer. Try again later, or mark it done by hand."; with several such subtasks it says "DF-31 and DF-35 stay open, the forge did not answer. Try again later, or mark them done by hand."

#### Scenario: Nothing to cancel
- **WHEN** the subtasks of `DF-30` are `DF-32`, `in_review` without a PR, and `DF-31` with a PR that was merged on the forge, and a board member presses "Mark done"
- **THEN** `DF-30` and both subtasks are `completed` without a dialog

#### Scenario: Live update while the dialog is open
- **WHEN** the dialog is open and a live update of the details pane arrives
- **THEN** the dialog stays open

#### Scenario: Subtask changed while the dialog is open
- **WHEN** the dialog listed only `DF-33` (unfinished), `DF-33` became `in_review` without a PR and the PR of `DF-31` was closed without a merge meanwhile, and the board member accepts
- **THEN** `DF-30` and `DF-33` are `completed` and `DF-31` is `cancelled`, without another dialog

### Requirement: Run state labels
The run badges of the task and chat details SHALL show a readable label for the run state: `pending` "Pending", `provisioning` "Provisioning", `connecting` "Connecting", `preparing` "Preparing", `running` "Running", `awaiting_input` "Waiting for input", `awaiting_job` "Waiting for job", `finalizing` "Finalizing", `succeeded` "Succeeded", `failed` "Failed", `cancelled` "Cancelled". A run in `awaiting_job` SHALL have the tone of a running run.

#### Scenario: Run waiting for input
- **WHEN** a board member opens a task whose run is `awaiting_input`
- **THEN** the run's badge reads "Waiting for input"

#### Scenario: Run waiting for a job
- **WHEN** a board member opens `DF-7` while its run is `awaiting_job`
- **THEN** the run's badge reads "Waiting for job" in the tone of a running run, and the message box offers no Interrupt button

### Requirement: Highlighting a part of a file in a diff
When a diff holds only a part of a file, that part SHALL be highlighted on its own. Code that cannot be recognized in it SHALL be shown without colour, never left out.

#### Scenario: Part of a file
- **WHEN** a diff of `src/lib.rs` holds only three lines from the middle of a function, with a closing brace that has no opening brace
- **THEN** all three lines are shown complete, and their keywords and strings are coloured

### Requirement: Agent messages without text
An agent message whose text is only whitespace SHALL NOT be shown, neither after a reload nor live, and SHALL NOT split the tool calls before and after it into two groups.

#### Scenario: Blank message between tool calls
- **WHEN** a turn has three tool calls, an agent message `\n\n`, two tool calls and then an agent message "Done"
- **THEN** one group row reads "5 tool calls", followed by the message "Done", and no empty message bubble is shown

#### Scenario: Blank message live
- **WHEN** the page is open while that turn runs
- **THEN** no empty message bubble appears at any point, and after the last call the page shows the same as after a reload
