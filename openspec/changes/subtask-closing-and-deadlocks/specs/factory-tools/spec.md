# Spec Delta

## ADDED Requirements

### Requirement: create_task explains a refused dependency
If `create_task` is refused because a dependency can never be satisfied (`task-dependencies`), the error result SHALL name the target, say why it can never be satisfied, and say what the agent can do instead. Nothing SHALL be created.

#### Scenario: Own task
- **WHEN** the agent of `DF-20`, which never completed, calls `create_task` with `depends_on: [{task: "DF-20", kind: "completion"}]`
- **THEN** the result has `is_error: true`, names `DF-20` as the caller's own task that can't complete before the new task finished, and says to leave the dependency out and to set `base_task` to the own key if the new task needs the caller's commits, because it then starts after the caller's turn; no task is created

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

### Requirement: Descriptions teach the review of the own work
The description of `create_task` SHALL say how an agent has its own work reviewed: create the review as the last step, when all work is committed, with the own key as `base_task` and `read_only: true`, end the turn, fix the findings, ask for the next round with `send_message`, and complete when no findings are left. The descriptions of `create_task` and `send_message` SHALL say that a subtask on the own branch starts, or gets the message, after the caller's turn.

#### Scenario: Steps in the description
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names these steps in this order, and that such a subtask starts after the turn

#### Scenario: Timing in the send_message description
- **WHEN** the tool set is listed
- **THEN** the description of `send_message` says that a message to a subtask on the own branch is delivered after the turn
