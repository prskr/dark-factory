# Spec Delta

## MODIFIED Requirements

### Requirement: Requests closed with their task
When a task completes, its pending requests SHALL be closed with reason `task-completed` and SHALL no longer appear as pending, except `create-task` requests (see `project-delegation`), which SHALL be closed with that reason when the task becomes Done or fails.

#### Scenario: Completed with an open question
- **WHEN** the agent calls `complete_task` while a question of the task is pending
- **THEN** the question is `closed` with reason `task-completed`

#### Scenario: Completed with a pending delegation
- **WHEN** the agent calls `complete_task` while a `create-task` request of the task is pending
- **THEN** the request stays `pending` and still appears in the inbox

#### Scenario: Failed with a pending delegation
- **WHEN** a task with a pending `create-task` request fails
- **THEN** the request is `closed` with reason `task-completed`
