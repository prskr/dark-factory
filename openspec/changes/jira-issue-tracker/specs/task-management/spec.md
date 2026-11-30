## MODIFIED Requirements

### Requirement: Task creation queues the assignment prompt
Creating a task SHALL store description, project, assigned persona, optional linked issue (issue key and the tracker's fixed id), creator (a principal), optional parent, dependencies and an optional title, and SHALL queue, in the same transaction, one prompt from the system principal (reason `task.assigned`) with the description. Without a title from its creator, the prompt SHALL ask the persona to call `set_task_title` in a separate `hidden` content block; the description SHALL be visible.

#### Scenario: Task created
- **WHEN** a board member creates a task with description "Fix login" assigned to persona "Linus"
- **THEN** the task exists with status `queued` and one undelivered prompt with author reason `task.assigned`

#### Scenario: Prompt asks for a title
- **WHEN** a task is created without a title
- **THEN** its assignment prompt contains the description in a visible block and, in a block with `hidden` set, the request to call `set_task_title`

#### Scenario: Title given by a person
- **WHEN** a task is created with a title
- **THEN** the assignment prompt contains no hidden block

#### Scenario: Task created by an agent
- **WHEN** the agent of `DF-20` creates a task with a title and a prompt
- **THEN** the task's creator is the agent of `DF-20`, its parent is `DF-20`, and its assignment prompt contains the prompt and no hidden block

#### Scenario: Task created by a mention
- **WHEN** a mention on `KAN-2` starts a task of `WEB`
- **THEN** the task's creator is the system principal with reason `issue.mention`, it has no parent, and its linked issue is `KAN-2` with Jira's fixed id

#### Scenario: Existing linked issues migrated
- **WHEN** a task linked to issue number 7 existed before this change
- **THEN** after migrating its linked issue has key `7` and id `7`

### Requirement: Cancelling a task
A board member SHALL be able to cancel a task in any status except `completed` and `cancelled` (including `in_review`). Cancelling SHALL set the status `cancelled`, stop its active run, mark its undelivered messages as discarded and write an audit entry `task.cancel`. The task's PR SHALL NOT be changed; its linked issue SHALL only get the progress comment of `issue-trackers`.

#### Scenario: Cancel a running task
- **WHEN** a board member cancels `DF-9` while its run is active and one message is undelivered
- **THEN** the run is stopped, the message is discarded, `DF-9` is `cancelled` and its draft PR is still open

#### Scenario: Cancel a completed task
- **WHEN** a board member tries to cancel a completed task
- **THEN** the action is rejected and nothing changes

#### Scenario: Cancel a task with a Jira issue
- **WHEN** a board member cancels `WEB-3`, linked to `KAN-1`
- **THEN** `KAN-1` gets one comment saying `WEB-3` was cancelled, and its status, assignee and fields are unchanged
