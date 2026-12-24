# Spec Delta

## MODIFIED Requirements

### Requirement: Cancelling a task
A board member, or the agent of its parent task (`task-delegation`, "Parent cancels its own subtask"), SHALL be able to cancel a task in any status except `completed` and `cancelled` (including `in_review`). Cancelling SHALL set the status `cancelled`, stop its active run, mark its undelivered messages as discarded and write an audit entry `task.cancel`. The task's PR and linked issue SHALL NOT be changed.

#### Scenario: Cancel a running task
- **WHEN** a board member cancels `DF-9` while its run is active and one message is undelivered
- **THEN** the run is stopped, the message is discarded, `DF-9` is `cancelled` and its draft PR is still open

#### Scenario: Cancel a completed task
- **WHEN** a board member tries to cancel a completed task
- **THEN** the action is rejected and nothing changes
