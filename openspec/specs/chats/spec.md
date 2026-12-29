# chats Specification

## Purpose
Defines chats: conversations of a board member with one persona in one project, stored as tasks of kind `chat`. Covers how a chat starts, its topic, what its runs may do, how it is archived and unarchived, and how chat runs share the instance's capacity.

## Requirements

### Requirement: Starting a chat
A board member SHALL be able to start a chat in a project by choosing a persona and writing a first message. The chat SHALL be a task of kind `chat` without a parent, created by that board member. The first message SHALL be queued as an ordinary message from the board member, followed, while the minion is off, by the hidden `set_task_title` instruction. Agents SHALL NOT be able to start chats.

#### Scenario: New chat
- **WHEN** a board member starts a chat in project `DF` with persona Grace and the message "Plan the Helm chart release"
- **THEN** a chat `DF-25-CHAT` exists with persona Grace, its transcript starts with that message authored by the board member, and the chat becomes `queued`

#### Scenario: Several chats with one persona
- **WHEN** persona Linus already has a chat in project `DF` and a board member starts another chat with Linus in `DF`
- **THEN** both chats exist side by side

#### Scenario: Empty first message
- **WHEN** a board member starts a chat with an empty message
- **THEN** it is rejected with a validation error and no chat is created

#### Scenario: Chat started with the minion on
- **WHEN** the minion is on and a board member starts a chat with the message "Plan the Helm chart release"
- **THEN** the first message has no hidden `set_task_title` instruction and a `task-title` job is enqueued

### Requirement: Topic
The topic of a chat SHALL be its task title. While the minion is off, the agent SHALL set it with `set_task_title` in the first run; while the minion is on, the minion SHALL generate it like a task title. Until then the placeholder derived from the first message SHALL be shown. A board member SHALL be able to rename a chat like a task.

#### Scenario: Topic set by the agent
- **WHEN** the minion is off and the agent of `DF-25-CHAT` calls `set_task_title` with "Helm chart for iteration 3"
- **THEN** the chat's topic is "Helm chart for iteration 3"

#### Scenario: Topic from the minion
- **WHEN** the minion is on and the `task-title` job of `DF-25-CHAT` returns "Helm chart release plan"
- **THEN** the chat's topic is "Helm chart release plan" with source `generated`

#### Scenario: Renamed by a board member
- **WHEN** a board member renames `DF-25-CHAT` to "CRD migration"
- **THEN** the topic is "CRD migration" and a later `set_task_title` call does not change it

### Requirement: Chat instructions
Every run of a chat SHALL receive the persona's system prompt followed by fixed chat instructions from the control plane. The instructions SHALL state that the agent talks to a board member, that the checkout is read-only, that work needing a branch goes into tasks created with `create_task`, that what later runs need belongs in memory (`remember`) unless memory was off for the project at the run's first `Assign`, and that the chat is never completed.

#### Scenario: System prompt of a chat run
- **WHEN** a run of `DF-25-CHAT` with persona Grace connects
- **THEN** its system prompt is Grace's system prompt followed by the chat instructions

#### Scenario: Task runs unchanged
- **WHEN** a run of task `DF-20` with persona Grace connects
- **THEN** its system prompt contains no chat instructions

#### Scenario: Memory named in the instructions
- **WHEN** memory is on for `DF` when a run of `DF-25-CHAT` gets its first `Assign`
- **THEN** the chat instructions name `remember` for facts that later runs need, also in every later `Assign` of that run

#### Scenario: Memory off
- **WHEN** memory is off for `DF` when a run of `DF-25-CHAT` gets its first `Assign`
- **THEN** the chat instructions do not name `remember`, also when memory is switched on before a reconnect of that run

### Requirement: Tools of a chat run
A chat run SHALL be offered `set_task_title`, `create_task`, `list_personas`, `send_message`, `report_progress`, `ask_question`, `request_approval`, `write_artifact`, `list_artifacts`, `read_artifact`, `list_issues`, `create_issue` and `search_history`, plus `remember`, `recall` and `forget` if the project had memory on at the run's first `Assign`, and SHALL NOT be offered `complete_task`, `update_pull_request` or `comment_on_issue`. Other tool calls SHALL get a tool error and change nothing.

#### Scenario: Delegation from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `create_task` for persona Linus
- **THEN** a task is created whose parent is `DF-12-CHAT`

#### Scenario: Completing a chat
- **WHEN** the agent of `DF-12-CHAT` calls `complete_task`
- **THEN** the call returns a tool error and the chat's status is unchanged

#### Scenario: Issues from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `list_issues`
- **THEN** the call returns the open issues of the project's repository

#### Scenario: Question from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `ask_question` with kind `single_choice` and two options
- **THEN** a pending question of `DF-12-CHAT` exists, its card is on the chat timeline and the inbox lists it with a link to `/chats/DF-12-CHAT`

#### Scenario: Memory in a chat
- **WHEN** memory is on for `DF` both at the run's first `Assign` and at the call, and the agent of `DF-12-CHAT` calls `remember` with scope `project`
- **THEN** the memory is stored with `DF-12-CHAT` and its run as author

#### Scenario: History search in a chat
- **WHEN** a run of `DF-12-CHAT` connects and its agent calls `search_history`
- **THEN** `Assign.tools` contains `search_history` and the call returns hits of project `DF`

### Requirement: Read-only checkout
A chat run SHALL work in a checkout of the project's base branch, reset to the remote base branch at the start of every run, discarding local changes. A chat SHALL have no task branch, no WIP branch and no pull request, and SHALL NOT be the base task of another task.

#### Scenario: Chat as base task
- **WHEN** an agent calls `create_task` with `base_task: DF-12-CHAT`
- **THEN** the call returns a tool error and no task is created

#### Scenario: Base branch moved between runs
- **WHEN** `main` gained a commit after the previous run of `DF-12-CHAT`, which had left an edited file
- **THEN** the next run starts at the new `origin/main` without the edit

#### Scenario: No branch for a chat
- **WHEN** runs of `DF-12-CHAT` have ended
- **THEN** no branch `factory/task/DF-12-CHAT` or `factory/wip/DF-12-CHAT` exists on the forge

### Requirement: Actions on a chat
A board member SHALL be able to stop a chat's run and to archive and unarchive a chat. Cancelling a chat and marking it done SHALL be rejected.

#### Scenario: Stop
- **WHEN** a board member stops `DF-12-CHAT` while its run is active
- **THEN** the run is stopped as for a task

#### Scenario: Cancel rejected
- **WHEN** a board member tries to cancel `DF-12-CHAT`
- **THEN** the request is rejected and nothing changes

### Requirement: Archiving a chat
Archiving SHALL record when and by whom a chat was archived, keep its status, and be rejected while the chat is `queued` or `running` or has an open approval request. It SHALL close the chat's own pending questions with reason `chat-archived`. Archiving SHALL release a run of the chat that waits in its keep-alive window. Archiving SHALL NOT change the chat's subtasks.

#### Scenario: Archive an idle chat
- **WHEN** a board member archives `DF-12-CHAT` in status `waiting`
- **THEN** the chat is archived, its status stays `waiting` and an audit entry `chat.archive` names the board member

#### Scenario: Archive with an idle run
- **WHEN** a board member archives `DF-12-CHAT` in status `waiting` while its run waits in its keep-alive window after a turn
- **THEN** the run is released and the chat's status stays `waiting`

#### Scenario: Archive while running
- **WHEN** a board member archives `DF-12-CHAT` while its run is active
- **THEN** the request is rejected and the chat is not archived

#### Scenario: Archive with an open approval request
- **WHEN** `DF-12-CHAT` has a pending approval request and a board member archives it
- **THEN** the request is rejected with a reason naming the open request

#### Scenario: Archive with a pending question
- **WHEN** `DF-12-CHAT` has a pending question and a board member archives it
- **THEN** the chat is archived, the question is `closed` with reason `chat-archived` and the inbox no longer lists it

#### Scenario: Running subtask
- **WHEN** a board member archives `DF-12-CHAT` while its subtask `DF-20` is running
- **THEN** the chat is archived and `DF-20` keeps running

### Requirement: Archived chats are read-only
An archived chat SHALL take no messages from board members and SHALL NOT start runs. A subtask that ends SHALL still queue its child-ended message on an archived chat.

#### Scenario: Message to an archived chat
- **WHEN** a board member sends a message to archived `DF-12-CHAT`
- **THEN** the request is rejected and nothing is queued

#### Scenario: Subtask ends while archived
- **WHEN** subtask `DF-20` of archived `DF-12-CHAT` completes
- **THEN** a child-ended message is queued on `DF-12-CHAT`, the chat stays archived and becomes `queued`, and no run starts

### Requirement: Unarchiving a chat
Unarchiving SHALL clear the archive record and write an audit entry `chat.unarchive`. If messages are queued on the chat, it SHALL become `queued` and start a run under the chat concurrency limit.

#### Scenario: Unarchive with waiting messages
- **WHEN** a board member unarchives `DF-12-CHAT` with one queued child-ended message
- **THEN** the chat is no longer archived and a run starts that delivers the message

#### Scenario: Unarchive without messages
- **WHEN** a board member unarchives `DF-12-CHAT` with no queued messages
- **THEN** the chat is no longer archived, keeps its status and no run starts

### Requirement: Chat concurrency limit
Active chat runs SHALL count against `runs.maxConcurrentChats` (instance-wide, default 2, at least 1) and not against `runs.maxConcurrent`. A queued chat SHALL start only while fewer chat runs than the limit are active.

#### Scenario: Tasks don't block chats
- **WHEN** `runs.maxConcurrent` runs of tasks are active and a chat becomes queued while no chat run is active
- **THEN** the chat's run starts

#### Scenario: Chat limit reached
- **WHEN** `runs.maxConcurrentChats` is 2, two chat runs are in a turn and a third chat becomes queued
- **THEN** the third chat stays `queued` until one of the runs ends

### Requirement: Idle chat runs give up their slot
When a chat is queued and no chat slot is free, the control plane SHALL release the chat run that has waited longest in its keep-alive window after a turn; a chat run that waits for a job SHALL NOT be released. Its chat SHALL keep its status, and the queued chat SHALL start in the freed slot.

#### Scenario: Release the longest idle chat
- **WHEN** both chat slots hold runs waiting after a turn, idle for 2 and 8 minutes, and a third chat becomes queued
- **THEN** the run idle for 8 minutes is released and the third chat's run starts

#### Scenario: No idle run
- **WHEN** both chat slots hold runs in a turn and a third chat becomes queued
- **THEN** no run is released and the third chat waits

#### Scenario: Chat waiting for a job
- **WHEN** both chat slots hold runs, one `awaiting_job` for 20 minutes and one in a turn, and a third chat becomes queued
- **THEN** no run is released and the third chat waits

### Requirement: Chat audit
Starting a chat SHALL write an audit entry `chat.create` with the board member, project, persona and chat key.

#### Scenario: Audit on start
- **WHEN** a board member starts `DF-25-CHAT`
- **THEN** an audit entry `chat.create` names the board member, `DF`, the persona and `DF-25-CHAT`

### Requirement: A message leaves a chat question open
A board member's message on a chat with a pending question SHALL be delivered as usual and SHALL NOT answer or close the question; the question SHALL stay answerable.

#### Scenario: Reply instead of answer
- **WHEN** `DF-12-CHAT` has a pending single-choice question and the board member writes "Let me think about it" in the message box
- **THEN** the message is delivered to the agent and the question card still offers its options and "Answer"

### Requirement: Generate a chat topic
The inline topic rename of a chat SHALL have a button at the right end of the topic input, labeled "Generate topic from the first message" (wand icon), that runs a `task-title` minion call with the chat's first message. The answer SHALL replace the text in the topic input without storing it; the board member saves it with the rename controls (source `user`, audit entry `task.rename`) or leaves the rename. Only board members SHALL be able to call it.

#### Scenario: Topic on demand
- **WHEN** the minion is on and a board member opens the rename of the topic of `DF-25-CHAT` and presses the button
- **THEN** the topic input shows a generated topic, and nothing is stored until the board member saves it

### Requirement: Generate topic button states
While its call runs, the generate topic button SHALL show progress and be disabled, and the topic input SHALL be read-only. A failed call SHALL show "The factory minion could not write a topic. Try again." under the input and keep the input unchanged. The button SHALL be disabled with an explanation as its tooltip while the minion is off.

#### Scenario: Call fails
- **WHEN** the minion's provider is down and a board member presses the button
- **THEN** the error text is shown under the topic input and the input keeps its text

#### Scenario: Minion off
- **WHEN** the minion is off and a board member opens the rename of the topic
- **THEN** the button is disabled and its tooltip is "The factory minion is off. Turn it on in Settings → Model providers."

### Requirement: Chat state between runs
A chat SHALL have a read-only workspace. It SHALL keep only its transcript, its artifacts and its harness session state between runs. Files of a run below `/data` outside the declared session state directories SHALL be gone at the next run that starts in a new pod. A chat SHALL stay read-only through the gateway's rejection of every ref update and the reset of its checkout, without a file-system write block.

#### Scenario: File in home
- **WHEN** the agent of `DF-12-CHAT` writes `/data/home/notes.md`, the run is released, and the next message starts a new run
- **THEN** `/data/home/notes.md` doesn't exist in the new run

#### Scenario: Write in the checkout
- **WHEN** the agent of `DF-12-CHAT` edits a file below `/data/repo`
- **THEN** the write succeeds, and the edit is gone at the next run and is never pushed

#### Scenario: Session continues in a new pod
- **WHEN** the run of `DF-12-CHAT` with a `claude-code` persona is released after its keep-alive window and a board member sends a message
- **THEN** the new run loads the earlier harness session and writes no `context_compacted` notice

### Requirement: Job tools in a chat run
A chat run SHALL also be offered `run_job` and `cancel_job`, in addition to the tools of requirement "Tools of a chat run"; their calls SHALL NOT get the tool error that other tools outside that list get.

#### Scenario: Job from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `run_job` with `command: "cargo test -p df-core"`
- **THEN** the job starts in the read-only checkout and the chat gets a `job.ended` message when it ends
