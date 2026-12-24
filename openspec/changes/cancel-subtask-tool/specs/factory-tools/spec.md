# Spec Delta

## ADDED Requirements

### Requirement: cancel_subtask
`cancel_subtask` SHALL take `task` (key of a subtask of the run's task) and `reason` (1 to 500 characters) and cancel that subtask under the rules of `task-delegation` ("Parent cancels its own subtask"). A refused cancel SHALL produce an error result that names the key and why. The result SHALL hold what a child-ended message about this cancel would hold (`task-delegation`, "Content of the child-ended message"). Task runs, read-only subtasks and chats SHALL be offered the tool.

#### Scenario: Result names what is left
- **WHEN** the agent of `DF-30` calls `cancel_subtask` for `DF-31`, which has PR #14, while `DF-32` awaits `DF-31`
- **THEN** the result says that `DF-31` was cancelled, links PR #14 and names `DF-32` as still waiting on `DF-31`

#### Scenario: Not a subtask
- **WHEN** the agent of `DF-30` calls `cancel_subtask` for `DF-5`, which is not its subtask
- **THEN** the result has `is_error: true`, names `DF-5`, and nothing is cancelled

#### Scenario: Already cancelled
- **WHEN** a new call of `cancel_subtask` names `DF-31`, which is `cancelled`
- **THEN** the result has `is_error: true` and says that `DF-31` is `cancelled`

#### Scenario: Missing reason
- **WHEN** `cancel_subtask` is called without `reason`
- **THEN** the result has `is_error: true` naming the missing field, and nothing is cancelled

#### Scenario: Offered to every kind of run
- **WHEN** a run of a task, of a read-only subtask and of a chat connects
- **THEN** `Assign.tools` contains `cancel_subtask` in all three

### Requirement: Agents learn when to cancel a subtask
The description of `cancel_subtask` SHALL say that it is for a subtask whose work is not needed any more, that pull requests stay open, that tasks waiting for the subtask do not start, and that no message follows. The error of `complete_task` about open subtasks SHALL name `cancel_subtask` for those that are not needed any more.

#### Scenario: Description
- **WHEN** the tool set is listed
- **THEN** the description of `cancel_subtask` names these four points

#### Scenario: Completion with an open subtask
- **WHEN** the agent of `DF-30` calls `complete_task` while its subtask `DF-31` is `waiting`
- **THEN** the error names `DF-31` and `cancel_subtask`

## MODIFIED Requirements

### Requirement: merge_subtask_pr
`merge_subtask_pr` SHALL take `task` (key of one of the run's task's subtasks), merge that subtask's PR under the rules of `task-tree` ("Merging subtask PRs", "Merge outcome") and return the merged PR's URL.

#### Scenario: Not a subtask
- **WHEN** the agent of `DF-30` calls `merge_subtask_pr` for `DF-5`, which is not its subtask
- **THEN** the result has `is_error: true` and nothing is merged

#### Scenario: Retried call
- **WHEN** the runtime re-sends `merge_subtask_pr` with the same `call_id` after a reconnect
- **THEN** the forge is asked to merge once and both requests get the same result

### Requirement: Tools acting beyond the run's task
`create_task` SHALL create tasks in the run's project, `send_message` SHALL act on children of the run's task, `merge_subtask_pr` and `cancel_subtask` on its subtasks, `list_artifacts` and `read_artifact` on related tasks, `remember`, `recall` and `forget` on the run's memory scopes (`agent-memory`), `search_history` SHALL read the tasks and transcripts of the run's project, and `read_pull_request_feedback` and `comment_on_pull_request` of a read-only subtask act on its base task's PR.

#### Scenario: History of another task
- **WHEN** the agent of `DF-40` calls `search_history` and `DF-31` has a matching message
- **THEN** the result contains the hit from `DF-31`

#### Scenario: PR of the base task
- **WHEN** the agent of read-only subtask `DF-21` (base task `DF-20` with PR #12) calls `read_pull_request_feedback`
- **THEN** the result is the feedback of PR #12
