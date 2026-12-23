# Spec Delta

## MODIFIED Requirements

### Requirement: send_message
`send_message` SHALL queue `text` as a message on the task given by key, which SHALL be a child of the run's task, authored by the run's agent, and SHALL return the prompt id and the child's resulting status. An empty text, and a message refused by "Subtasks on the caller's branch need its commits", SHALL produce an error result.

#### Scenario: Next review round
- **WHEN** the agent of `DF-19` calls `send_message` for its child `DF-21` (`in_review`) with "DF-20 addressed your findings, review again"
- **THEN** the result contains a prompt id and status `queued`, and the message's author is the agent of `DF-19`

#### Scenario: Empty text
- **WHEN** `send_message` is called with only whitespace as text
- **THEN** the result has `is_error: true` and nothing is queued

### Requirement: Tools acting beyond the run's task
`create_task` and `create_subtask_on_my_branch` SHALL create tasks in the run's project, `send_message` SHALL act on the children of the run's task, `list_artifacts` and `read_artifact` SHALL act on related tasks, `remember`, `recall` and `forget` SHALL act on the run's memory scopes, `search_history` SHALL read the tasks and transcripts of the run's project, and `read_pull_request_feedback` and `comment_on_pull_request` of a read-only subtask SHALL act on its base task's pull request.

#### Scenario: History of another task
- **WHEN** the agent of `DF-40` calls `search_history` and `DF-31` has a matching message
- **THEN** the result contains the hit from `DF-31`

#### Scenario: PR of the base task
- **WHEN** the agent of read-only subtask `DF-21` (base task `DF-20` with PR #12) calls `read_pull_request_feedback`
- **THEN** the result is the feedback of PR #12

### Requirement: Tools of a read-only subtask
A run of a task of kind `task` with a read-only workspace SHALL be offered the tools of a task run except `update_pull_request`, `merge_subtask_pr` and `create_subtask_on_my_branch`. A call to one of these three SHALL be answered with a tool error saying the tool is not available in a read-only subtask, and SHALL change nothing.

#### Scenario: Tools listed
- **WHEN** a run of read-only subtask `DF-21` connects
- **THEN** `Assign.tools` contains `complete_task`, `comment_on_pull_request`, `read_pull_request_feedback`, `read_ci_status`, `create_task` and `write_artifact`, and contains neither `update_pull_request`, `merge_subtask_pr`, `create_subtask_on_my_branch` nor the chat-only `list_issues`

#### Scenario: Memory off
- **WHEN** a run of read-only subtask `DF-21` connects in a project with memory off
- **THEN** `Assign.tools` contains no memory tool

#### Scenario: Update a PR
- **WHEN** the agent of read-only subtask `DF-21` calls `update_pull_request`
- **THEN** the result has `is_error: true` and no title or body is stored on any task

#### Scenario: Merge a subtask PR
- **WHEN** the agent of read-only subtask `DF-21` calls `merge_subtask_pr`
- **THEN** the result has `is_error: true` and no PR is merged

#### Scenario: Subtask on a branch it doesn't have
- **WHEN** the agent of read-only subtask `DF-21` calls `create_subtask_on_my_branch`
- **THEN** the result has `is_error: true` and no task is created

## ADDED Requirements

### Requirement: create_subtask_on_my_branch
`create_subtask_on_my_branch` SHALL create a subtask whose parent and base task are the run's task, with `persona` (handle), `title` and `prompt`. The subtask SHALL be read-only, or writable with `writable: true`. An optional `depends_on` SHALL work as in `create_task`. All checks, limits and errors of `create_task`, and its result, SHALL apply. The base task SHALL NOT be an argument.

#### Scenario: Review
- **WHEN** the agent of `DF-20` calls `create_subtask_on_my_branch` with persona `reviewer`, a title and a prompt
- **THEN** a read-only subtask `DF-21` with parent `DF-20` and base task `DF-20` exists, and the result contains its key and status `queued`

#### Scenario: Iteration of a feature
- **WHEN** the agent of `DF-30` calls `create_subtask_on_my_branch` with `writable: true`
- **THEN** a subtask `DF-31` with a writable workspace, base task `DF-30` and task branch `factory/task/DF-31` exists

#### Scenario: Chained iteration
- **WHEN** the agent of `DF-30` calls it with `writable: true` and `depends_on: [{task: "DF-31", kind: "done"}]`, and `DF-31` was never Done
- **THEN** the new subtask is `awaiting_dependencies`

#### Scenario: Own task as dependency
- **WHEN** the agent of `DF-20`, which never completed, calls it with `depends_on: [{task: "DF-20", kind: "completion"}]`
- **THEN** the result has `is_error: true`, names `DF-20`, says to leave the dependency out, and no task is created

#### Scenario: Limit reached
- **WHEN** `DF-30` has 10 open subtasks and its agent calls it with default limits
- **THEN** the result has `is_error: true` naming `tasks.maxOpenSubtasks` and no task is created

#### Scenario: Base task given
- **WHEN** the agent calls it with `base_task: "DF-19"`
- **THEN** the result has `is_error: true` naming `base_task` as an unknown argument, and no task is created

#### Scenario: Retried call
- **WHEN** the runtime re-sends the call with the same `call_id` after a reconnect
- **THEN** exactly one task exists and both requests get the same key

### Requirement: Who is offered create_subtask_on_my_branch
Runs of tasks with a writable workspace SHALL be offered `create_subtask_on_my_branch`, also when the task works on an existing branch. Chats and read-only subtasks have no branch of their own and SHALL NOT be offered it.

#### Scenario: Task run
- **WHEN** a run of `DF-20`, which has a writable workspace, connects
- **THEN** `Assign.tools` contains `create_subtask_on_my_branch`

#### Scenario: Chat run
- **WHEN** a run of `DF-12-CHAT` connects, and its agent calls `create_subtask_on_my_branch` anyway
- **THEN** `Assign.tools` does not contain the tool, the call gets an error result, and no task is created

### Requirement: create_task refuses the caller's own branch
`create_task` with the caller's own task as `base_task` SHALL produce an error result and create nothing. If the caller is offered `create_subtask_on_my_branch`, the error SHALL name that tool.

#### Scenario: Own key as base task
- **WHEN** the agent of `DF-20` calls `create_task` with `base_task: "DF-20"` and `read_only: true`
- **THEN** the result has `is_error: true`, says to use `create_subtask_on_my_branch`, and no task is created

#### Scenario: Read-only caller
- **WHEN** the agent of read-only subtask `DF-21` calls `create_task` with `base_task: "DF-21"`
- **THEN** the result has `is_error: true` with a read-only workspace as a reason, does not name `create_subtask_on_my_branch`, and no task is created

### Requirement: Subtasks on the caller's branch need its commits
If a call says that not all commits of the caller's task branch are on the remote (`factory-mcp-server`), `create_subtask_on_my_branch`, and `send_message` to a subtask whose base task is the caller's task, SHALL produce an error result. It SHALL say that nothing was created or sent, name the reason and say what to do. `send_message` to any other subtask SHALL work as without the failed push.

#### Scenario: Review with a rejected push
- **WHEN** the agent of `DF-20` calls `create_subtask_on_my_branch`, and the push before the call was rejected with a `df:secret-scan` finding
- **THEN** the result has `is_error: true`, says that nothing was created, names the finding and says to remove it from the unpushed commits and call again; no task exists

#### Scenario: Next round with a failed push
- **WHEN** the agent of `DF-20` calls `send_message` for `DF-21`, whose base task is `DF-20`, and the forge could not be reached for the push
- **THEN** the result has `is_error: true`, says that nothing was sent and names the reason; no message is queued on `DF-21`

#### Scenario: Reason that is no finding
- **WHEN** the agent of `DF-20` calls `create_subtask_on_my_branch`, and the push before the call was rejected with `df:audit-unavailable`
- **THEN** the result has `is_error: true`, says that this is no finding in the commits and says to call again in a moment

#### Scenario: Diverged workspace
- **WHEN** the workspace of `DF-20` is diverged, and its agent calls `create_subtask_on_my_branch`
- **THEN** the result has `is_error: true`, says that a push is possible again only in a new run and points to `ask_question`

#### Scenario: Unrelated subtask
- **WHEN** the workspace of `DF-20` is diverged, and its agent calls `send_message` for `DF-22`, which has no base task
- **THEN** the message is queued on `DF-22`

### Requirement: Results name uncommitted changes
If a call says that the caller's workspace has uncommitted changes, the result of a successful `create_subtask_on_my_branch`, or of a successful `send_message` to a subtask on the caller's branch, SHALL say that the subtask does not see them.

#### Scenario: Forgotten commit
- **WHEN** the agent of `DF-20` calls `create_subtask_on_my_branch` while its workspace has uncommitted changes
- **THEN** the task is created, and the result says that the workspace has uncommitted changes that the new task does not see

#### Scenario: Message to an unrelated subtask
- **WHEN** the agent of `DF-20` calls `send_message` for `DF-22`, which has no base task, while its workspace has uncommitted changes
- **THEN** the result does not mention them

### Requirement: create_task explains a refused dependency
If `create_task` is refused because a dependency can never be satisfied (`task-dependencies`), the error result SHALL name the target, say why it can never be satisfied, and say what the agent can do instead. Nothing SHALL be created.

#### Scenario: Own task
- **WHEN** the agent of `DF-20`, which never completed, calls `create_task` with `depends_on: [{task: "DF-20", kind: "completion"}]`
- **THEN** the result has `is_error: true`, names `DF-20` as the caller's own task that can't complete before the new task finished, and says to leave the dependency out, or to use `create_subtask_on_my_branch` if the new task needs the caller's commits; no task is created

#### Scenario: Task that waits for the caller
- **WHEN** `DF-22` awaits `DF-20`, and the agent of `DF-20` calls `create_task` with a dependency on `DF-22`
- **THEN** the result has `is_error: true`, says that `DF-22` waits for the caller's task or a task above it, and says to leave the dependency out or to leave the work to the parent; no task is created

#### Scenario: Chat
- **WHEN** the agent of `DF-12-CHAT` calls `create_task` with a dependency on `DF-12-CHAT`
- **THEN** the result has `is_error: true` saying that a chat never completes, and no task is created

### Requirement: create_task describes its dependencies
The description of `create_task` SHALL say that a dependency on the caller's own task, a task above it, a task that waits for one of them, or a chat is refused. It SHALL name every way in which a task becomes done: its pull request merged, marked done by a board member, or closed with its parent task.

#### Scenario: Refused targets
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names the four kinds of targets that are refused

#### Scenario: Meaning of kind done
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names closing with the parent task as a way in which a `done` dependency is satisfied

### Requirement: Descriptions tell the two creating tools apart
The descriptions of `create_task` and `create_subtask_on_my_branch` SHALL each say in one sentence when to use the tool, and SHALL each name the other. The description of `create_subtask_on_my_branch` SHALL contain the steps for a review of the caller's own work: commit, call the tool, which pushes the commits, end the turn, fix the findings, ask for the next round with `send_message`, and call `complete_task` only when no findings are left.

#### Scenario: Which tool
- **WHEN** the tool set of a task run is listed
- **THEN** the description of `create_task` points to `create_subtask_on_my_branch` for a review of the own work and an iteration on the own branch, and does not offer the caller's own key for `base_task`

#### Scenario: Steps in the description
- **WHEN** the tool set of a task run is listed
- **THEN** the description of `create_subtask_on_my_branch` says that the call pushes the commits and creates nothing if that fails, and names `writable`, ending the turn, `send_message` for the next round, and that `complete_task` fails while the review is open

### Requirement: send_message describes the push
The description of `send_message` SHALL say that the call pushes the caller's commits first, and that a message to a subtask on the caller's own branch is not sent if the push fails.

#### Scenario: Push in the send_message description
- **WHEN** the tool set is listed
- **THEN** the description of `send_message` says that commits are pushed first and what happens if that fails
