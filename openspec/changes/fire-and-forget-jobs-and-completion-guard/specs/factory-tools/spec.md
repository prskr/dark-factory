# Spec Delta

## ADDED Requirements

### Requirement: Completion blocked by undelivered messages
While a message of the task is undelivered, whoever wrote it, `complete_task` SHALL produce an error result and SHALL leave the task, its pending requests and its run unchanged. The error SHALL name the number of messages and tell the agent to end its turn to get them and then to call `complete_task` again. Open subtasks SHALL be reported first (`task-tree`, "Completion blocked by open subtasks"). The description of `complete_task` SHALL name this condition.

#### Scenario: Board member wrote during the turn
- **WHEN** a board member queues a message for `DF-7` during a turn and the agent then calls `complete_task`
- **THEN** the result has `is_error: true`, says that 1 message is waiting and to end the turn, no summary is stored, pending questions stay open, and the run doesn't end after the turn

#### Scenario: Completed after reading the message
- **WHEN** the agent ends that turn, the message starts the next turn of the same run, and the agent calls `complete_task` again
- **THEN** the call succeeds and the run ends `completed` after the turn

#### Scenario: Ended job not read yet
- **WHEN** `job-1` of `DF-7` exits during a turn, its `job.ended` message is held back and the agent calls `complete_task`
- **THEN** the result has `is_error: true` and says that 1 message is waiting

#### Scenario: Message of the parent's agent
- **WHEN** the agent of `DF-30` sends a message to its subtask `DF-31`, which is based on its branch, and keeps working, and the agent of `DF-31` then calls `complete_task` and ends its turn after the error
- **THEN** the run of `DF-31` stays open, gets the message when the turn of `DF-30` has ended, and `complete_task` succeeds in the turn that the message starts

#### Scenario: Last subtask merged in the same turn
- **WHEN** the agent of `DF-30` merges the pull request of its last open subtask with `merge_subtask_pr` and calls `complete_task` in the same turn
- **THEN** the call fails because of the message that the subtask is done, and succeeds in the turn that this message starts

#### Scenario: Open subtask and a message
- **WHEN** the agent of `DF-30` calls `complete_task` while subtask `DF-31` is open and a message is undelivered
- **THEN** the error names `DF-31`

#### Scenario: Description
- **WHEN** a run receives the factory tools
- **THEN** the `complete_task` description says that the call fails while messages are waiting, and what to do then
