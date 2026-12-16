# Spec Delta

## MODIFIED Requirements

### Requirement: send_message
`send_message` SHALL queue `text` as a message on the task given by key, which SHALL be a child of the run's task, in its project or a delegated task in another, authored by the run's agent, and SHALL return the prompt id and the child's resulting status. An empty text SHALL produce an error result.

#### Scenario: Next review round
- **WHEN** the agent of `DF-19` calls `send_message` for its child `DF-21` (`in_review`) with "DF-20 addressed your findings, review again"
- **THEN** the result contains a prompt id and status `queued`, and the message's author is the agent of `DF-19`

#### Scenario: Empty text
- **WHEN** `send_message` is called with only whitespace as text
- **THEN** the result has `is_error: true` and nothing is queued

#### Scenario: Delegated task
- **WHEN** the agent of `HOME-12` calls `send_message` for its delegated task `WEB-7` (`in_review`) with "Also update the sitemap"
- **THEN** the result contains a prompt id and status `queued`

### Requirement: merge_subtask_pr
`merge_subtask_pr` SHALL take `task` (key of one of the run's task's subtasks), merge that subtask's PR under the rules of `task-tree` ("Merging subtask PRs", "Merge outcome") and return the merged PR's URL. It is the only tool besides `send_message` that acts on another task than the run's own. A delegated task SHALL be refused as not a subtask.

#### Scenario: Not a subtask
- **WHEN** the agent of `DF-30` calls `merge_subtask_pr` for `DF-5`, which is not its subtask
- **THEN** the result has `is_error: true` and nothing is merged

#### Scenario: Retried call
- **WHEN** the runtime re-sends `merge_subtask_pr` with the same `call_id` after a reconnect
- **THEN** the forge is asked to merge once and both requests get the same result

#### Scenario: Delegated task
- **WHEN** the agent of `HOME-12` calls `merge_subtask_pr` for its delegated task `WEB-7`, which is `in_review` with a PR
- **THEN** the result has `is_error: true` saying `WEB-7` is a delegated task whose PR is merged in `WEB`, and nothing is merged

### Requirement: Tools acting beyond the run's task
`create_task` SHALL create tasks in the run's project or raise `create-task` requests for delegate links of it, `send_message` SHALL act on the children of the run's task, `list_artifacts` and `read_artifact` on related tasks, `remember`, `recall` and `forget` on the run's memory scopes (`agent-memory`), `search_history` on the tasks and transcripts of the run's project, and the pull request tools of a read-only subtask on its base task's pull request.

#### Scenario: History of another task
- **WHEN** the agent of `DF-40` calls `search_history` and `DF-31` has a matching message
- **THEN** the result contains the hit from `DF-31`

#### Scenario: PR of the base task
- **WHEN** the agent of read-only subtask `DF-21` (base task `DF-20` with PR #12) calls `read_pull_request_feedback`
- **THEN** the result is the feedback of PR #12

#### Scenario: History of a delegated task
- **WHEN** the agent of `HOME-12` calls `search_history` and only its delegated task `WEB-7` has a matching message
- **THEN** the result contains no hit
