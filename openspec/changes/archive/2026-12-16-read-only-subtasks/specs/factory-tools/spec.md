# Spec Delta

## MODIFIED Requirements

### Requirement: Tools acting beyond the run's task
`create_task` SHALL create tasks in the run's project, `send_message` SHALL act on the children of the run's task, `list_artifacts` and `read_artifact` SHALL act on related tasks, `remember`, `recall` and `forget` SHALL act on the run's memory scopes (`agent-memory`), `search_history` SHALL read the tasks and transcripts of the run's project, and `read_pull_request_feedback` and `comment_on_pull_request` of a read-only subtask SHALL act on its base task's pull request.

#### Scenario: History of another task
- **WHEN** the agent of `DF-40` calls `search_history` and `DF-31` has a matching message
- **THEN** the result contains the hit from `DF-31`

#### Scenario: PR of the base task
- **WHEN** the agent of read-only subtask `DF-21` (base task `DF-20` with PR #12) calls `read_pull_request_feedback`
- **THEN** the result is the feedback of PR #12

### Requirement: Pull request feedback needs an opened pull request
`read_pull_request_feedback` and `comment_on_pull_request` SHALL fail with an error result saying no pull request was opened yet if the task has no pull request. For a read-only subtask they SHALL fail if its base task has no pull request, with an error naming the base task and not mentioning pushes.

#### Scenario: Before the first push
- **WHEN** the agent calls `read_pull_request_feedback` before the draft PR was opened
- **THEN** the result has `is_error: true` with "no pull request opened yet"

#### Scenario: Base task without a PR
- **WHEN** the agent of read-only subtask `DF-21` calls `comment_on_pull_request` and its base task `DF-20` has no PR yet
- **THEN** the result has `is_error: true` with "base task `DF-20` has no pull request yet" and nothing is posted

## ADDED Requirements

### Requirement: create_task for a read-only subtask
`create_task` SHALL accept an optional boolean `read_only` (default false). With `read_only: true` it SHALL create a task of kind `task` with a read-only workspace. `read_only: true` without `base_task` SHALL produce an error result saying that a read-only subtask needs a base task, and create nothing. A board member SHALL NOT be able to create a read-only subtask in the UI.

#### Scenario: Review subtask
- **WHEN** the agent of `DF-19` calls `create_task` with persona "Grace Hopper", a review prompt, `base_task: "DF-20"` and `read_only: true`
- **THEN** a task `DF-21` of kind `task` exists with parent `DF-19`, base task `DF-20` and a read-only workspace

#### Scenario: Research subtask
- **WHEN** the agent of `DF-19` calls `create_task` with a prompt asking for a performance analysis of `DF-20`'s branch, `base_task: "DF-20"` and `read_only: true`
- **THEN** a read-only subtask with base task `DF-20` exists, created the same way as a review subtask

#### Scenario: Without a base task
- **WHEN** `create_task` names `read_only: true` and no `base_task`
- **THEN** the result has `is_error: true` saying a read-only subtask needs a base task, and no task is created

#### Scenario: Default
- **WHEN** `create_task` names `base_task: "DF-20"` and no `read_only`
- **THEN** the new task has a writable workspace and its own task branch

### Requirement: Tools of a read-only subtask
A run of a task of kind `task` with a read-only workspace SHALL be offered the tools of a task run except `update_pull_request` and `merge_subtask_pr`. A call to one of these two SHALL be answered with a tool error saying the tool is not available in a read-only subtask, and SHALL change nothing.

#### Scenario: Tools listed
- **WHEN** a run of read-only subtask `DF-21` connects
- **THEN** `Assign.tools` contains `complete_task`, `comment_on_pull_request`, `read_pull_request_feedback`, `read_ci_status`, `create_task` and `write_artifact`, and contains neither `update_pull_request`, `merge_subtask_pr` nor the chat-only `list_issues`

#### Scenario: Memory off
- **WHEN** a run of read-only subtask `DF-21` connects in a project with memory off
- **THEN** `Assign.tools` contains no memory tool

#### Scenario: Update a PR
- **WHEN** the agent of read-only subtask `DF-21` calls `update_pull_request`
- **THEN** the result has `is_error: true` and no title or body is stored on any task

#### Scenario: Merge a subtask PR
- **WHEN** the agent of read-only subtask `DF-21` calls `merge_subtask_pr`
- **THEN** the result has `is_error: true` and no PR is merged

### Requirement: Pull request of a read-only subtask
For a task with a read-only workspace, `comment_on_pull_request` SHALL post on its base task's pull request, and `read_pull_request_feedback` SHALL read it with the same `since` and `next_since` contract as for any task.

#### Scenario: Comment on the base task's PR
- **WHEN** the agent of read-only subtask `DF-21` (base task `DF-20` with PR #12) calls `comment_on_pull_request` with body "Two findings"
- **THEN** a PR comment "Two findings" exists on PR #12

#### Scenario: Reply in a review thread
- **WHEN** the agent of `DF-21` passes the id of a review thread on PR #12
- **THEN** the reply appears in that thread

#### Scenario: Earlier feedback on a second run
- **WHEN** the agent of `DF-21` calls `read_pull_request_feedback` while PR #12 has its own earlier comment and the base task's replies
- **THEN** the result contains both, its own comment with role `bot`
