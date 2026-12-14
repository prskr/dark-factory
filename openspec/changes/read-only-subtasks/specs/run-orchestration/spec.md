# Spec Delta

## MODIFIED Requirements

### Requirement: Run end maps to task status
On `RunReport` the control plane SHALL store outcome, detail, retry time, session id and workspace state, delete the sandbox, reset the task's resume count, and set the task status: `completed`→`in_review` (Done for a read-only subtask), `end_turn`→`waiting`, `blocked`→`blocked`, `limit_reached`→`limit_reached`, `rate_limited`→`rate_limited` with the resume time set to the reported retry time or one hour ahead when none was reported, `cancelled`→`waiting`, `failed`→`failed`.

#### Scenario: Rate limit
- **WHEN** a run reports `RUN_OUTCOME_RATE_LIMITED` with retry time 04:30
- **THEN** the run is `succeeded` with outcome `rate_limited`, the task is `rate_limited` with resume time 04:30, and the next run starts at 04:30 without a message

#### Scenario: Unknown retry time
- **WHEN** a run reports `RUN_OUTCOME_RATE_LIMITED` without a retry time at 02:00
- **THEN** the task's resume time is 03:00

#### Scenario: Report resets the counter
- **WHEN** a task resumed twice automatically ends a run with `RUN_OUTCOME_END_TURN`
- **THEN** its resume count is 0

#### Scenario: Agent completes
- **WHEN** a run of a task with a writable workspace ends with outcome `completed`
- **THEN** the task becomes `in_review`

#### Scenario: Read-only subtask completes
- **WHEN** a run of read-only subtask `DF-21` ends with outcome `completed` and no message for `DF-21` is undelivered
- **THEN** `DF-21` becomes `completed` (Done)

#### Scenario: Blocked run
- **WHEN** a run reports `RUN_OUTCOME_BLOCKED`
- **THEN** the task becomes `blocked` and no new run starts until a message is queued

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
- **THEN** `Assign.workspace` has base branch `factory/task/DF-20` and `diff_base_branch` `main`, the Git route's base branch is `factory/task/DF-20` too, and the instructions say that `DF-20` is done and not merged

### Requirement: Read-only subtask instructions
The read-only subtask instructions SHALL state that the checkout is read-only and pushes are rejected, name the checked-out branch, the branch to compare against and the base task's status when it is not active, say that a later message in the same run needs a fetch, and say that results and needed changes are reported (base task's PR, artifacts, `complete_task`), not made. They SHALL NOT assume a purpose such as a review.

#### Scenario: Instructions of DF-21
- **WHEN** a run of read-only subtask `DF-21` (base task `DF-20` with PR #12, project base `main`) connects
- **THEN** its instructions name `factory/task/DF-20` and `main`, say that pushes are rejected, point to `comment_on_pull_request`, `write_artifact` and `complete_task`, and don't contain the word "review"

#### Scenario: Cancelled base task
- **WHEN** `DF-20` is cancelled and a message starts a new run of `DF-21`
- **THEN** the instructions say that `DF-20` is cancelled and that a base task change the prompt needs but the checkout lacks is to be reported

### Requirement: Run end of a read-only subtask
When a run of a task of kind `task` with a read-only workspace ends `completed` and the task becomes Done, that run end SHALL count as both its Completion and its Done for dependencies, and SHALL close its open questions and approval requests as marking it done does. A task that becomes `queued` instead ("Run end with undelivered prompts or a human status") counts only the Completion.

#### Scenario: Dependents of both kinds start
- **WHEN** `DF-23` depends on `DF-21` with kind `done`, `DF-24` with kind `completion`, both `awaiting_dependencies`, and a run of `DF-21` ends `completed`
- **THEN** `DF-23` and `DF-24` both become `queued`

#### Scenario: Queued instead of Done
- **WHEN** `DF-23` depends on `DF-21` with kind `done` and a run of `DF-21` ends `completed` while a message is undelivered
- **THEN** `DF-21` is `queued` and `DF-23` stays `awaiting_dependencies`

#### Scenario: Open approval closed
- **WHEN** the agent of `DF-21` raised a non-blocking approval request and then its run ends `completed`
- **THEN** `DF-21` is `completed` and the request is closed with reason `task-completed`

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
