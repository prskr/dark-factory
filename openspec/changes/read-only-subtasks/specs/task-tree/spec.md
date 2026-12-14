# Spec Delta

## MODIFIED Requirements

### Requirement: Effective base branch
A task's base branch SHALL be the task branch of its base task, or the project's base branch if it has none. If the base task is Done, the base task's own base branch SHALL be used instead, applied recursively; for a task with a read-only workspace, a Done task in the chain SHALL be skipped only if its pull request was merged. The base branch SHALL be the same for the runtime's workspace, the Git proxy's route and the task's PR.

#### Scenario: Based on a task
- **WHEN** a run of `DF-21` (base task `DF-20`, project base `main`) starts
- **THEN** `Workspace.base_branch` and the Git route's base branch are `factory/task/DF-20`

#### Scenario: No base task
- **WHEN** a run of `DF-20` without base task starts
- **THEN** its base branch is `main`

#### Scenario: Base task merged
- **WHEN** `DF-21`'s base task `DF-20` is Done, `DF-21` has a writable workspace or the PR of `DF-20` was merged, and `DF-21` runs again
- **THEN** `DF-21`'s base branch is `main`

#### Scenario: Read-only subtask, base task marked Done without a merge
- **WHEN** a board member marked `DF-20` Done without merging its PR, and read-only subtask `DF-22` (base task `DF-20`) runs again
- **THEN** `Workspace.base_branch` and the Git route's base branch of `DF-22` are `factory/task/DF-20`

#### Scenario: Read-only subtask after a nested merge
- **WHEN** the PR of `DF-23` (base task `DF-20`) was merged into `factory/task/DF-20`, a board member then marked `DF-20` Done without a merge, and read-only subtask `DF-24` (base task `DF-23`) runs
- **THEN** `Workspace.base_branch` and the Git route's base branch of `DF-24` are `factory/task/DF-20`

## ADDED Requirements

### Requirement: Read-only subtasks need a base task and are none
A task of kind `task` with a read-only workspace SHALL have a base task. A task with a read-only workspace, chats included, SHALL NOT be the base task of another task: `create_task` naming one as `base_task` SHALL produce the invalid base task error, naming the read-only workspace as a possible reason, and create nothing. A read-only subtask's own base task MAY be the caller's task.

#### Scenario: Read-only subtask as base task
- **WHEN** an agent calls `create_task` with `base_task: "DF-21"` and `DF-21` is a read-only subtask
- **THEN** the result has `is_error: true` naming `DF-21` and a read-only workspace as a reason, and no task is created

#### Scenario: Read-only subtask on the caller's own branch
- **WHEN** the agent of `DF-30` calls `create_task` with `base_task: "DF-30"` and `read_only: true`
- **THEN** a read-only subtask with parent `DF-30` and base task `DF-30` exists

### Requirement: Children of a read-only subtask
A task with a read-only workspace SHALL be able to create tasks with a writable workspace, as a chat can. The read-only property SHALL NOT pass to them: they are ordinary tasks with their own branch, and their effective base branch follows their own base task, never the read-only parent.

#### Scenario: Writable child
- **WHEN** the agent of read-only subtask `DF-21` calls `create_task` without `base_task` and without `read_only`
- **THEN** a writable task `DF-22` with parent `DF-21`, base branch `main` and task branch `factory/task/DF-22` exists
