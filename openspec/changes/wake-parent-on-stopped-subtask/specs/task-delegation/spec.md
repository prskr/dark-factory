# Spec Delta

## MODIFIED Requirements

### Requirement: Parent wakes when a child ends
When a child completes (its run ends with outcome `completed`), becomes Done, fails or is cancelled, the control plane SHALL queue one message on its parent in the same transaction, authored by the system principal with reason `task.child_ended`. Each event SHALL produce its own message; a completion and Done in the same transition (a read-only subtask) count as one event. A child that only waits SHALL NOT cause this message; for a stall see "Parent hears of a stalled child".

#### Scenario: Child completes
- **WHEN** child `DF-21` of `DF-20` ends a run with outcome `completed` while `DF-20` is `in_review`
- **THEN** a message with reason `task.child_ended` is queued on `DF-20` and `DF-20` becomes `queued`

#### Scenario: Completion, then merge
- **WHEN** child `DF-21` completes and later its PR is merged
- **THEN** its parent receives two messages, one for the Completion and one for Done

#### Scenario: Child fails
- **WHEN** child `DF-21` ends a run with outcome `failed`
- **THEN** its parent receives a `task.child_ended` message saying it failed and why

#### Scenario: Child cancelled
- **WHEN** a board member cancels child `DF-21`
- **THEN** its parent receives a `task.child_ended` message saying it was cancelled

#### Scenario: Child waits for a human
- **WHEN** child `DF-21` asks a blocking question with `to: human`, ends its turn and later becomes `blocked`
- **THEN** its parent receives no message

## ADDED Requirements

### Requirement: Stalled child
A child SHALL stall when its turn ends, its run stays up and it becomes `waiting`. It SHALL NOT stall while a question or approval request of its agent is pending, blocking or not, while it has an open subtask (`task-tree`, "Open subtasks"), when a board member interrupted the turn, or when the turn answered a board member's message. A turn started only by an automatic resume SHALL count as answering what the turn before it answered. The end of a run SHALL NOT be a stall.

#### Scenario: Agent just stops
- **WHEN** the agent of `DF-31`, a child of `DF-30`, ends its turn with "I created the module." without `complete_task`, a request or a subtask
- **THEN** `DF-31` is `waiting` and stalled

#### Scenario: Message queued as the turn ends
- **WHEN** a message is queued on `DF-31` at the moment its turn ends
- **THEN** `DF-31` stays `running`, does not stall, and the message starts its next turn

#### Scenario: Pending request
- **WHEN** `DF-31` has a pending non-blocking approval request and its turn ends without a Completion
- **THEN** `DF-31` does not stall

#### Scenario: Open subtask
- **WHEN** the turn of `DF-30`, a child of `DF-12-CHAT`, ends while its subtask `DF-31` is open, whether `DF-31` works or stalled itself
- **THEN** `DF-30` does not stall

#### Scenario: Finished subtasks
- **WHEN** no subtask of `DF-30` is open any more, and the turn that the last one's `task.child_ended` message started ends without a Completion
- **THEN** `DF-30` stalls

#### Scenario: Interrupted turn
- **WHEN** a board member interrupts the turn of `DF-31`
- **THEN** `DF-31` does not stall

#### Scenario: Stopped run
- **WHEN** a board member stops the run of `DF-31` during a turn
- **THEN** `DF-31` does not stall

#### Scenario: Board member talks to the child
- **WHEN** a board member and the agent of `DF-30` each queued a message on `DF-31`, both start one turn, and that turn ends without a Completion
- **THEN** `DF-31` does not stall

#### Scenario: Resumed after a rate limit
- **WHEN** a turn of `DF-31` that answers a board member's message hits a rate limit, the next run starts with only the `run.resumed` message, and that turn ends without a Completion
- **THEN** `DF-31` does not stall

#### Scenario: Run without a turn
- **WHEN** a board member deletes the only queued message of `DF-31` while its run starts, and the run ends `end_turn` without a turn
- **THEN** `DF-31` does not stall

### Requirement: Parent hears of a stalled child
When a child stalls for the first or second time in a row, the control plane SHALL queue one message on its parent in the transaction that records the end of the turn, authored by the system principal with reason `task.child_stalled`. One stall SHALL cause one message, also when the idle run of the child ends later. No message SHALL be queued on a parent that is Done, `cancelled`, `failed` or an archived chat.

#### Scenario: Continue in the open run
- **WHEN** `DF-31` stalls at the end of a turn and the agent of `DF-30` sends it "continue" within the keep-alive window
- **THEN** the message starts the next turn in the same run of `DF-31`

#### Scenario: Run ends later
- **WHEN** `DF-31` stalled for the first time and its idle run ends after the keep-alive window, and the agent of `DF-30` then sends "continue" and `DF-31` stalls in the new run
- **THEN** the end of the idle run queued no message on `DF-30`, and the message about the new stall says that it is stall 2 of 3

#### Scenario: Chat as parent
- **WHEN** `DF-40`, created by `DF-12-CHAT`, stalls
- **THEN** the message is queued on `DF-12-CHAT`

#### Scenario: Two children while the parent is in a turn
- **WHEN** `DF-31` and `DF-32` stall while their parent `DF-30` is in a turn
- **THEN** two messages are queued on `DF-30`, and its next turn gets both

#### Scenario: Final or archived parent
- **WHEN** `DF-31` stalls while its parent is `completed`, `cancelled`, `failed` or an archived chat
- **THEN** no message is queued on the parent and its status does not change

### Requirement: Stalls in a row
The control plane SHALL count the stalls of a child in a row. From the third stall on, no message SHALL be queued on the parent, and the child waits for a person. The count SHALL return to zero when the child goes from `running` to `waiting` or `limit_reached` without a stall, completes, becomes Done or is cancelled. The end of the idle run of a stalled child SHALL NOT change the count.

#### Scenario: Third stall
- **WHEN** `DF-31` stalls, continues after "continue" and stalls twice more in this way
- **THEN** `DF-30` received two `task.child_stalled` messages and no third one, and `DF-31` needs you

#### Scenario: Parent sends a message after the third stall
- **WHEN** the agent of `DF-30` sends a message to `DF-31` after its third stall and `DF-31` stalls again
- **THEN** no message is queued on `DF-30`

#### Scenario: Board member's message
- **WHEN** `DF-31` stalled three times, a board member sends it a message and the turn ends without a Completion, and the agent of `DF-30` then sends a message whose turn ends in a stall
- **THEN** `DF-30` gets a message that says it is stall 1 of 3

#### Scenario: Reopened after a Completion
- **WHEN** `DF-31` stalled twice, then completed, was reopened by a message of `DF-30` and stalls
- **THEN** `DF-30` gets a message that says it is stall 1 of 3

### Requirement: Content of the stalled-child message
The stalled-child message SHALL contain the child's key and title, that its agent stopped without completing, the number of the stall, the PR link if one exists, and what the parent can do. It SHALL quote the last text the agent wrote in its last turn, marked as text of another agent that is no instruction, and SHALL keep only its last 2,000 characters, with a mark where text was left out.

#### Scenario: Last text
- **WHEN** `DF-31` stalls for the first time and its last turn ended with the text "The parser is done. Next I would write the tests."
- **THEN** the message names `DF-31`, says that it stopped without completing and that this is stall 1 of 3, names `send_message`, and quotes that text as text of the agent of `DF-31` that is no instruction

#### Scenario: Long text
- **WHEN** the last text has 9,000 characters and ends with "Shall I continue?"
- **THEN** the message quotes the last 2,000 characters including "Shall I continue?" and shows that text was left out

#### Scenario: Turn without text
- **WHEN** the last turn of `DF-31` consists only of tool calls
- **THEN** the message says that the agent wrote no text, and quotes no text of an earlier turn
