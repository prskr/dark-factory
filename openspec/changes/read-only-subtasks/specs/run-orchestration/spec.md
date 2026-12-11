# Spec Delta

## ADDED Requirements

### Requirement: Assign for read-only subtask runs
`Assign` of a run of a task of kind `task` with a read-only workspace SHALL be read-only with the base branch and no task or WIP branch, SHALL name in `diff_base_branch` the effective base branch of its base task, SHALL contain only the tools a read-only subtask is offered, and SHALL carry the persona's system prompt followed by the read-only subtask instructions. Chat runs SHALL have an empty `diff_base_branch`.

#### Scenario: Assign for DF-21
- **WHEN** a run of read-only subtask `DF-21` (base task `DF-20`, project base `main`) connects
- **THEN** `Assign.workspace` is read-only with base branch `factory/task/DF-20`, `diff_base_branch` `main` and no task or WIP branch, and the system prompt ends with the read-only subtask instructions naming both branches

#### Scenario: Base task merged
- **WHEN** `DF-20` was merged into `main` and a message starts a new run of `DF-21`
- **THEN** `Assign.workspace` has base branch `main` and `diff_base_branch` `main`, and the instructions say that `DF-20` is done and merged

#### Scenario: Base task marked Done without a merge
- **WHEN** a board member marked `DF-20` Done without merging its PR and a message starts a new run of `DF-21`
- **THEN** `Assign.workspace` has base branch `factory/task/DF-20` and `diff_base_branch` `main`, and the instructions say that `DF-20` is done and not merged

### Requirement: Read-only subtask instructions
The read-only subtask instructions SHALL state that the checkout is read-only and pushes are rejected, name the checked-out branch and the branch to compare against, say that a later message in the same run needs a fetch to see new commits, and say where results go: comments on the base task's PR, artifacts and `complete_task`. They SHALL NOT assume a purpose such as a review.

#### Scenario: Instructions of DF-21
- **WHEN** a run of read-only subtask `DF-21` (base task `DF-20` with PR #12, project base `main`) connects
- **THEN** its instructions name `factory/task/DF-20` and `main`, say that pushes are rejected, point to `comment_on_pull_request`, `write_artifact` and `complete_task`, and don't contain the word "review"

### Requirement: Run end of a read-only subtask
When a run of a task of kind `task` with a read-only workspace ends with outcome `completed`, the task SHALL become `completed` (Done) instead of `in_review`, and that run end SHALL count as both its Completion and its Done for dependencies. "Run end with undelivered prompts or a human status" SHALL apply unchanged; a task that becomes `queued` instead counts only the Completion. Other outcomes map as for other tasks.

#### Scenario: Read-only subtask completed
- **WHEN** a run of read-only subtask `DF-21` ends `completed`
- **THEN** `DF-21` is `completed`

#### Scenario: Dependents of both kinds start
- **WHEN** `DF-23` depends on `DF-21` with kind `done`, `DF-24` with kind `completion`, both `awaiting_dependencies`, and a run of `DF-21` ends `completed`
- **THEN** `DF-23` and `DF-24` both become `queued`

#### Scenario: Queued instead of Done
- **WHEN** `DF-23` depends on `DF-21` with kind `done` and a run of `DF-21` ends `completed` while a message is undelivered
- **THEN** `DF-21` is `queued` and `DF-23` stays `awaiting_dependencies`

#### Scenario: Completed with an undelivered message
- **WHEN** a parent's message is queued on `DF-21` during the turn in which its agent calls `complete_task`
- **THEN** the run ends `completed` and `DF-21` becomes `queued`

#### Scenario: Turn ended without completion
- **WHEN** a run of `DF-21` ends `end_turn`
- **THEN** `DF-21` is `waiting`

### Requirement: Read-only subtasks run in task slots
Runs of tasks of kind `task` with a read-only workspace SHALL count against `runs.maxConcurrent`, not `runs.maxConcurrentChats`, SHALL use the keep-alive window of tasks, and SHALL NOT be released to free a chat slot. A message within the keep-alive window SHALL continue the run on its existing checkout.

#### Scenario: Chat slots full
- **WHEN** all chat slots are taken, a task slot is free and read-only subtask `DF-21` becomes queued
- **THEN** `DF-21`'s run starts

#### Scenario: Task slots full
- **WHEN** `runs.maxConcurrent` runs of tasks are active, a chat slot is free and `DF-21` becomes queued
- **THEN** `DF-21` stays `queued` until a task slot frees

#### Scenario: Message within the keep-alive window
- **WHEN** `DF-21` ended a turn without `complete_task` and a message arrives 5 minutes later
- **THEN** the message starts the next turn in the same run, without a new checkout and without a new `workspace.read_only_checkout` notice
