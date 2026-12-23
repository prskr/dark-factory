# Spec Delta

## ADDED Requirements

### Requirement: create_task explains a refused dependency
If `create_task` is refused because a dependency can never be satisfied (`task-dependencies`), the error result SHALL name the target, say why it can never be satisfied, and say what the agent can do instead. Nothing SHALL be created.

#### Scenario: Own task
- **WHEN** the agent of `DF-20`, which never completed, calls `create_task` with `depends_on: [{task: "DF-20", kind: "completion"}]`
- **THEN** the result has `is_error: true`, names `DF-20` as the caller's own task that can't complete before the new task finished, and says to leave the dependency out and that a task with `base_task: "DF-20"` starts after the caller's turn; no task is created

#### Scenario: Task that waits for the caller
- **WHEN** `DF-22` awaits `DF-20`, and the agent of `DF-20` calls `create_task` with a dependency on `DF-22`
- **THEN** the result has `is_error: true`, says that `DF-22` waits for the caller's task or a task above it, and says to leave the dependency out or to leave the work to the parent; no task is created

#### Scenario: Chat
- **WHEN** the agent of `DF-12-CHAT` calls `create_task` with a dependency on `DF-12-CHAT`
- **THEN** the result has `is_error: true` saying that a chat never completes, and no task is created

### Requirement: create_task describes which dependencies are refused
The description of `create_task` SHALL say that a dependency on the caller's own task, a task above it, a task that waits for one of them, or a chat is refused. Its advice to add the base task of a read-only subtask to `depends_on` SHALL exclude the caller's own task. It SHALL say that a task based on the caller's own task starts when the caller's turn has ended and its commits are pushed.

#### Scenario: Read-only subtask on the caller's own branch
- **WHEN** an agent reads the `create_task` description to create a read-only subtask with its own task as `base_task`
- **THEN** the description says to commit, not to add its own task to `depends_on`, and to end the turn, after which the subtask starts

### Requirement: create_task describes a review of the agent's own work
The description of `create_task` SHALL contain the steps for a review of the caller's own work: commit, create a read-only subtask with the caller's own task as base task and without `depends_on`, end the turn, fix the findings, ask for the next round with `send_message`, and call `complete_task` only when no findings are left.

#### Scenario: Steps in the description
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names `base_task` with the caller's own key, `read_only`, leaving out `depends_on`, ending the turn, `send_message` for the next round, and that `complete_task` fails while the review is open

### Requirement: send_message describes the wait for the push
The description of `send_message` SHALL say that a message to a subtask based on the caller's own task is delivered after the caller's turn, once its commits are pushed.

#### Scenario: Delivery in the send_message description
- **WHEN** the tool set is listed
- **THEN** the description of `send_message` says when a message to a subtask on the caller's own branch is delivered

### Requirement: Results name the wait for the push
If a subtask waits for the caller's push (`task-tree`), the results of `create_task` and `send_message` SHALL say that it goes on when the caller's turn has ended and its commits are pushed.

#### Scenario: Subtask created on the own branch
- **WHEN** the agent of `DF-20` calls `create_task` with `base_task: "DF-20"`
- **THEN** the result names the new key and status `queued`, and says that the task starts after the caller's turn, once its commits are pushed

#### Scenario: Message to a subtask on the own branch
- **WHEN** the agent of `DF-20` calls `send_message` for `DF-21`, whose base task is `DF-20`
- **THEN** the result says that the message is delivered after the caller's turn, once its commits are pushed

#### Scenario: Subtask without the wait
- **WHEN** the agent of `DF-20` calls `create_task` without `base_task`
- **THEN** the result does not mention a push
