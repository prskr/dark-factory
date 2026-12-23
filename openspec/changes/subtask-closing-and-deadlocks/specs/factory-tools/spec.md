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

## ADDED Requirements

### Requirement: Subtasks on the caller's branch need its commits
If a call says that not all commits of the caller's task branch are on the remote (`factory-mcp-server`), `create_task` with the caller's own task as `base_task`, and `send_message` to a subtask whose base task is the caller's task, SHALL produce an error result. It SHALL say that nothing was created or sent, name the reason and say what to do. All other calls SHALL work as without the failed push.

#### Scenario: Review with a rejected push
- **WHEN** the agent of `DF-20` calls `create_task` with `base_task: "DF-20"`, and the push before the call was rejected with a `df:secret-scan` finding
- **THEN** the result has `is_error: true`, says that nothing was created, names the finding and says to remove it from the unpushed commits and call again; no task exists

#### Scenario: Next round with a failed push
- **WHEN** the agent of `DF-20` calls `send_message` for `DF-21`, whose base task is `DF-20`, and the forge could not be reached for the push
- **THEN** the result has `is_error: true`, says that nothing was sent and names the reason; no message is queued on `DF-21`

#### Scenario: Reason that is no finding
- **WHEN** the agent of `DF-20` calls `create_task` with `base_task: "DF-20"`, and the push before the call was rejected with `df:audit-unavailable`
- **THEN** the result has `is_error: true`, says that this is no finding in the commits and says to call again in a moment

#### Scenario: Diverged workspace
- **WHEN** the workspace of `DF-20` is diverged, and its agent calls `create_task` with `base_task: "DF-20"`
- **THEN** the result has `is_error: true`, says that a push is possible again only in a new run and points to `ask_question`

#### Scenario: Unrelated subtask
- **WHEN** the workspace of `DF-20` is diverged, and its agent calls `send_message` for `DF-22`, which has no base task
- **THEN** the message is queued on `DF-22`

#### Scenario: Other base task
- **WHEN** the push before the call failed, and the agent of `DF-19` calls `create_task` with `base_task: "DF-20"`
- **THEN** the task is created

### Requirement: Results name uncommitted changes
If a call says that the caller's workspace has uncommitted changes, the result of a successful `create_task` or `send_message` for a subtask on the caller's branch SHALL say that the subtask does not see them.

#### Scenario: Forgotten commit
- **WHEN** the agent of `DF-20` calls `create_task` with `base_task: "DF-20"` while its workspace has uncommitted changes
- **THEN** the task is created, and the result says that the workspace has uncommitted changes that the new task does not see

#### Scenario: Unrelated task
- **WHEN** the agent of `DF-20` calls `create_task` without `base_task` while its workspace has uncommitted changes
- **THEN** the result does not mention them

### Requirement: create_task explains a refused dependency
If `create_task` is refused because a dependency can never be satisfied (`task-dependencies`), the error result SHALL name the target, say why it can never be satisfied, and say what the agent can do instead. Nothing SHALL be created.

#### Scenario: Own task
- **WHEN** the agent of `DF-20`, which never completed, calls `create_task` with `depends_on: [{task: "DF-20", kind: "completion"}]`
- **THEN** the result has `is_error: true`, names `DF-20` as the caller's own task that can't complete before the new task finished, and says to leave the dependency out and that with `base_task: "DF-20"` the new task starts from the caller's commits at once; no task is created

#### Scenario: Task that waits for the caller
- **WHEN** `DF-22` awaits `DF-20`, and the agent of `DF-20` calls `create_task` with a dependency on `DF-22`
- **THEN** the result has `is_error: true`, says that `DF-22` waits for the caller's task or a task above it, and says to leave the dependency out or to leave the work to the parent; no task is created

#### Scenario: Chat
- **WHEN** the agent of `DF-12-CHAT` calls `create_task` with a dependency on `DF-12-CHAT`
- **THEN** the result has `is_error: true` saying that a chat never completes, and no task is created

### Requirement: create_task describes its dependencies
The description of `create_task` SHALL say that a dependency on the caller's own task, a task above it, a task that waits for one of them, or a chat is refused. Its advice to add the base task of a read-only subtask to `depends_on` SHALL exclude the caller's own task. It SHALL name every way in which a task becomes done: its pull request merged, marked done by a board member, or closed with its parent task.

#### Scenario: Read-only subtask on the caller's own branch
- **WHEN** an agent reads the `create_task` description to create a read-only subtask with its own task as `base_task`
- **THEN** the description says to commit first and not to add its own task to `depends_on`

#### Scenario: Meaning of kind done
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names closing with the parent task as a way in which a `done` dependency is satisfied

### Requirement: create_task describes a review of the agent's own work
The description of `create_task` SHALL contain the steps for a review of the caller's own work: commit, create a read-only subtask with the caller's own task as base task and without `depends_on`, which pushes the commits, end the turn, fix the findings, ask for the next round with `send_message`, and call `complete_task` only when no findings are left.

#### Scenario: Steps in the description
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names `base_task` with the caller's own key, `read_only`, leaving out `depends_on`, that the call pushes the commits, ending the turn, `send_message` for the next round, and that `complete_task` fails while the review is open

### Requirement: send_message describes the push
The description of `send_message` SHALL say that the call pushes the caller's commits first, and that a message to a subtask on the caller's own branch is not sent if the push fails.

#### Scenario: Push in the send_message description
- **WHEN** the tool set is listed
- **THEN** the description of `send_message` says that commits are pushed first and what happens if that fails
