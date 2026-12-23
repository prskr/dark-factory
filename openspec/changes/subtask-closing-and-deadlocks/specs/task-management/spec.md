# Spec Delta

## MODIFIED Requirements

### Requirement: Mark a task done
A board member SHALL be able to mark a task done unless it is `queued`, `running` or already `completed`. The task SHALL become `completed`; if it has a run in `awaiting_input`, the control plane SHALL cancel that run. Its subtasks SHALL be closed (`task-tree`, "Closing subtasks with their parent"). The change SHALL be audited with the actor. Undelivered messages stay queued; a new message reopens the task as for any `completed` task.

#### Scenario: Close a waiting task
- **WHEN** a board member marks `DF-1` in status `waiting` done
- **THEN** `DF-1` becomes `completed` and an audit entry names the board member

#### Scenario: Not while working
- **WHEN** a board member tries to mark a `running` task done
- **THEN** the request is rejected and the status does not change

#### Scenario: Not twice
- **WHEN** a board member tries to mark a `completed` task done
- **THEN** the request is rejected as a conflict and no audit entry is written

#### Scenario: Rejected with open subtasks
- **WHEN** a board member tries to mark `DF-30` done while `DF-30` is `running` and its subtask `DF-31` is `waiting`
- **THEN** the request is rejected and `DF-31` stays `waiting`

### Requirement: Merged PR completes the task
When the forge reports the task's PR as merged, the task SHALL become `completed` unless it is `completed` or `cancelled`, SHALL remember the merge time, and SHALL stop its active run. If it becomes `completed`, its subtasks SHALL be closed (`task-tree`). An audit entry `task.done` SHALL name the system principal with reason `pr.merged` and the merging login. Undelivered messages stay queued, as for a task marked done by hand.

#### Scenario: Merged while in review
- **WHEN** the PR of `DF-1` in status `in_review` is merged by `alice`
- **THEN** `DF-1` becomes `completed` and the audit entry names reason `pr.merged` and `alice`

#### Scenario: Merged while running
- **WHEN** the PR of `DF-2` is merged while its run is in a turn
- **THEN** the run is stopped and `DF-2` is `completed`, not `cancelled`

#### Scenario: Merged after cancel
- **WHEN** the PR of cancelled task `DF-3` is merged
- **THEN** `DF-3` stays `cancelled`, and the merge time is remembered

#### Scenario: Redelivered merge event
- **WHEN** the merge event of `DF-1` arrives twice
- **THEN** `DF-1` is `completed` once and one audit entry exists

#### Scenario: Merged with an unfinished subtask
- **WHEN** the PR of `DF-30` is merged by `alice` while its subtask `DF-33` is `running` without a PR
- **THEN** `DF-30` is `completed`, `DF-33` is `cancelled`, and the audit entry of `DF-33` names reason `pr.merged` and `DF-30`

### Requirement: Read-only workspace property
Every task SHALL have a read-only workspace property, stored on the task and fixed at creation. It SHALL be true for every chat and for every read-only subtask (`factory-tools`, "create_task for a read-only subtask" and "create_subtask_on_my_branch"), and false for every other task. The Git route of a run, `Assign.workspace.read_only`, the data volume of the run's pod and the session state SHALL follow this property, not the task key or kind.

#### Scenario: Chat
- **WHEN** a board member starts `DF-25-CHAT`
- **THEN** its read-only workspace property is true

#### Scenario: Task
- **WHEN** a task `DF-26` is created
- **THEN** its read-only workspace property is false

#### Scenario: Read-only subtask
- **WHEN** the agent of `DF-19` creates `DF-27` with `base_task: "DF-20"` and `read_only: true`
- **THEN** `DF-27` has kind `task` and its read-only workspace property is true

#### Scenario: Existing chats after the upgrade
- **WHEN** the migration runs on an instance with chat `DF-12-CHAT` and task `DF-1`
- **THEN** `DF-12-CHAT` has a read-only workspace and `DF-1` doesn't
