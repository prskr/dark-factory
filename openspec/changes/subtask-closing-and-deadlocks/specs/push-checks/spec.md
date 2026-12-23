# Spec Delta

## ADDED Requirements

### Requirement: Obsolete rejection messages
When a task-branch push of a task is accepted, a `push.rejected` message of that task that was not forwarded to the agent yet SHALL be discarded.

#### Scenario: Fixed in the same turn
- **WHEN** the push before a `create_subtask_on_my_branch` call is rejected with `df:secret-scan`, the agent rewrites the commit in the same turn, calls the tool again and that push is accepted
- **THEN** the agent gets no `push.rejected` message at the start of its next turn

#### Scenario: Not fixed
- **WHEN** the push before a `create_subtask_on_my_branch` call is rejected, and the push after the turn is rejected as well
- **THEN** the agent gets one `push.rejected` message with the findings at the start of its next turn
