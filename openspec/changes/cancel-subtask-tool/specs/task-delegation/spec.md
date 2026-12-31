# Spec Delta

## MODIFIED Requirements

### Requirement: Parent wakes when a child ends
When a child completes (its run ends with outcome `completed`), becomes Done, fails or is cancelled not by the parent's own agent, the control plane SHALL queue one message on its parent in the same transaction, authored by the system principal with reason `task.child_ended`. Each event SHALL produce its own message; a completion and Done in the same transition (a read-only subtask) count as one event. A waiting child SHALL NOT cause it; for a stall see "Parent hears of a stalled child".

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

### Requirement: Parent cancels its own subtask
The agent of a task SHALL be able to cancel a subtask that its own task created, in every status in which a board member can cancel it, and no other task. The cancel SHALL have the effects of a board member's cancel, descendants included (`task-tree`, "Cancelling a subtree"), except that the parent is not woken. The audit entry `task.cancel` of the subtask SHALL name the agent as actor and hold the agent's reason, with secrets masked.

#### Scenario: Subtask not needed any more
- **WHEN** the agent of `DF-30` cancels its subtask `DF-31`, which is `running`, with the reason "DF-32 covers this"
- **THEN** `DF-31` is `cancelled`, its run is stopped, and its `task.cancel` entry names the agent of `DF-30` and the reason

#### Scenario: Pull request and descendants
- **WHEN** the agent of `DF-30` cancels its subtask `DF-31`, which is `in_review` with an open PR and has the subtask `DF-33` in status `waiting`
- **THEN** `DF-31` and `DF-33` are `cancelled`, the PR is still open on the forge, and the `task.cancel` entry of `DF-33` names `DF-31`

#### Scenario: Dependent task does not start
- **WHEN** `DF-32` awaits `DF-31` with kind `done`, and the agent of `DF-30` cancels its subtask `DF-31`
- **THEN** `DF-32` stays `awaiting_dependencies`

#### Scenario: Not an own subtask
- **WHEN** the agent of `DF-20` tries to cancel its parent, a sibling or a subtask of its own subtask
- **THEN** each call is refused and no status changes

#### Scenario: Subtask already ended
- **WHEN** the agent of `DF-30` tries to cancel a subtask that is `completed` or `cancelled`
- **THEN** the call is refused, the status does not change and no `task.cancel` entry is written

#### Scenario: Secret in the reason
- **WHEN** the agent of `DF-30` cancels `DF-31` with a reason that contains a GitHub token
- **THEN** `DF-31` is `cancelled` and its `task.cancel` entry holds the reason with the token masked

### Requirement: No wake-up for the parent's own cancel
When the agent of the parent cancelled the child, no `task.child_ended` message SHALL be queued on the parent. Every other cancel of the child SHALL wake the parent as described in "Parent wakes when a child ends".

#### Scenario: Cancel, then complete
- **WHEN** the agent of `DF-30` cancels its only open subtask `DF-31` and calls `complete_task` in the same turn
- **THEN** `complete_task` succeeds, no message is queued on `DF-30`, and `DF-30` is `in_review` after the run ended

#### Scenario: Chat cancels a task
- **WHEN** the agent of `DF-12-CHAT` cancels `DF-40`, which the chat created
- **THEN** `DF-40` is `cancelled` and no message is queued on `DF-12-CHAT`

### Requirement: Stalled-child message names the cancel
The message about a stalled subtask SHALL name `cancel_subtask` as the way to end a subtask whose work is not needed any more, and SHALL NOT tell the agent to ask a person for it.

#### Scenario: Stalled subtask
- **WHEN** `DF-31`, a subtask of `DF-30`, stalls for the first time
- **THEN** the message on `DF-30` names `send_message` to continue `DF-31` and `cancel_subtask` to cancel it
