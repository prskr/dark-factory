# Spec Delta

## MODIFIED Requirements

### Requirement: Open subtasks
A subtask SHALL count as open if its status is not `in_review`, `completed`, `failed` or `cancelled`, or if its base task is its parent, it is neither `completed` nor `cancelled`, and it either has a PR or the job that opens its PR is still pending. A delegated task, a child in another project than its parent, SHALL never count as open.

#### Scenario: PR about to open
- **WHEN** subtask `DF-31` of `DF-30` has base task `DF-30`, is `in_review` and its draft PR has not been opened yet
- **THEN** `DF-31` is open

#### Scenario: Research subtask finished
- **WHEN** subtask `DF-22` of `DF-20` has no PR and is `in_review`
- **THEN** `DF-22` is not open

#### Scenario: Iteration with an unmerged PR
- **WHEN** subtask `DF-31` of `DF-30` has base task `DF-30`, a PR and is `in_review`
- **THEN** `DF-31` is open

#### Scenario: Subtask waiting for a human
- **WHEN** subtask `DF-22` of `DF-20` is `waiting`
- **THEN** `DF-22` is open

#### Scenario: Delegated task running
- **WHEN** delegated task `WEB-7` of `HOME-12` is `running`
- **THEN** `WEB-7` is not an open subtask of `HOME-12`

### Requirement: Delegation limits
`create_task` SHALL produce an error result naming the limit and create nothing if the new task would have more ancestors than `tasks.maxDepth` (instance setting, default 5), or if the caller's task already has `tasks.maxOpenSubtasks` open subtasks (instance setting, default 10). Both settings SHALL be at least 1; the instance configuration SHALL refuse 0 at load. Ancestors SHALL be counted across projects; a delegation SHALL check only `tasks.maxDepth`.

#### Scenario: Too deep
- **WHEN** a task with 5 ancestors calls `create_task` with default limits
- **THEN** the result has `is_error: true` naming `tasks.maxDepth`

#### Scenario: Too many open subtasks
- **WHEN** `DF-30` has 10 open subtasks and calls `create_task` with default limits
- **THEN** the result has `is_error: true` naming `tasks.maxOpenSubtasks`

#### Scenario: Finished subtasks don't count
- **WHEN** `DF-30` has 10 subtasks that are all `in_review` without a PR and calls `create_task`
- **THEN** the task is created

#### Scenario: Delegation with many open subtasks
- **WHEN** `HOME-12` has 10 open subtasks and calls `create_task` with `project: "WEB"`, a delegate link
- **THEN** a `create-task` request is raised

#### Scenario: Delegation too deep
- **WHEN** a task with 5 ancestors calls `create_task` with `project: "WEB"` with default limits
- **THEN** the result has `is_error: true` naming `tasks.maxDepth` and no request is stored

### Requirement: Cancelling a subtree
Cancelling a task SHALL also cancel each of its descendants that is not `completed`, `failed` or `cancelled`, in the same transaction and with the same effects as cancelling it alone, each with its own audit entry. The cascade SHALL NOT enter a delegated task: it and its descendants go on. No child-ended message SHALL be queued on a task cancelled in the same transaction; the parent of the cancelled task SHALL be woken as for any cancel.

#### Scenario: Feature cancelled
- **WHEN** a board member cancels `DF-30`, whose subtask `DF-31` is `running` and `DF-32` is `awaiting_dependencies`
- **THEN** `DF-30`, `DF-31` and `DF-32` are `cancelled`, `DF-31`'s run is stopped, and no `task.child_ended` message is queued on `DF-30`

#### Scenario: Done subtask stays done
- **WHEN** a board member cancels `DF-30`, whose subtask `DF-31` is `completed`
- **THEN** `DF-31` stays `completed`

#### Scenario: Dependent outside the subtree
- **WHEN** `DF-40`, not a descendant of `DF-30`, depends on `DF-31` and `DF-30` is cancelled
- **THEN** `DF-40` stays `awaiting_dependencies`

#### Scenario: Delegated task goes on
- **WHEN** a board member cancels `HOME-12`, whose delegated task `WEB-7` is `running` and has subtask `WEB-8`
- **THEN** `HOME-12` is `cancelled`, and `WEB-7` and `WEB-8` keep their status
