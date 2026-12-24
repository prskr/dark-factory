## ADDED Requirements

### Requirement: Subtask without a pull request
A task of kind `task` SHALL count as a subtask without a pull request when it has a read-only workspace, or when its parent is a task of the same project, it has no PR, it was not started on an existing branch, no push of its task branch was ever recorded, the ending run included, and no other task has it as base task. When its run ends `completed`, it SHALL become Done instead of `in_review`, and the control plane SHALL enqueue no pull request job for that run end.

#### Scenario: Reviewer subtask completes without a push
- **WHEN** subtask `DF-77` of `DF-76`, with a writable workspace and no PR, ends a run `completed`, no run of `DF-77` recorded a push of `factory/task/DF-77`, no other task has `DF-77` as base task, and no message for `DF-77` is undelivered
- **THEN** `DF-77` becomes `completed` (Done) and no `pr.sync` job is enqueued for it

#### Scenario: Subtask pushed in an earlier run
- **WHEN** run 1 of subtask `DF-31` pushed `factory/task/DF-31` and was accepted, and run 2 ends `completed` while `DF-31` has no PR yet
- **THEN** `DF-31` becomes `in_review`

#### Scenario: Subtask pushes in the ending run
- **WHEN** subtask `DF-31` without a PR ends its first run `completed` and that run pushed `factory/task/DF-31`
- **THEN** `DF-31` becomes `in_review` and a `pr.sync` job that opens its PR is enqueued

#### Scenario: Top-level task without a push
- **WHEN** run 1 of `DF-1`, which has no parent, ends `completed` and `factory/task/DF-1` was never pushed
- **THEN** `DF-1` becomes `in_review`

#### Scenario: Writable subtask of a chat
- **WHEN** `DF-40`, with a writable workspace and a chat as parent, ends a run `completed` without a PR and without a push
- **THEN** `DF-40` becomes `in_review`

#### Scenario: Delegated task
- **WHEN** `LIB-5`, whose parent `DF-76` is in another project, ends a run `completed` without a PR and without a push
- **THEN** `LIB-5` becomes `in_review`

#### Scenario: Subtask on an existing branch
- **WHEN** subtask `DF-32` on the existing branch `fix/login`, without a PR, ends a run `completed`
- **THEN** `DF-32` becomes `in_review`

#### Scenario: Base task of another task
- **WHEN** subtask `DF-77` of `DF-76`, with a writable workspace, no PR and no push of `factory/task/DF-77`, is the base task of `DF-78`, and its run ends `completed`
- **THEN** `DF-77` becomes `in_review` and a `pr.sync` job is enqueued for it

#### Scenario: Message waiting
- **WHEN** subtask `DF-77` without a PR and without a push ends a run `completed` while a message for `DF-77` is undelivered
- **THEN** `DF-77` becomes `queued`

### Requirement: Recorded pushes decide whether a branch was pushed
For "Subtask without a pull request", only the push records of the task's runs SHALL decide whether its task branch was pushed, not the runtime's report. Every recorded push of the task branch SHALL count as pushed, whatever the verdict of the ref or of the push: a refused push can have reached the forge and can leave a pending exception request that a Done must not close.

#### Scenario: Unchanged branch reported as pushed
- **WHEN** a run of subtask `DF-77` ends `completed` without a commit or a push, and the runtime reports the task branch as pushed because its head is unchanged
- **THEN** `DF-77` becomes `completed` (Done) and no `pr.sync` job is enqueued for it

#### Scenario: Rejected push only
- **WHEN** every push of `factory/task/DF-77` by runs of subtask `DF-77` was rejected, and its run ends `completed`
- **THEN** `DF-77` becomes `in_review` and its pending requests stay open

#### Scenario: Push without a known result
- **WHEN** a push of `factory/task/DF-31` was forwarded, its final verdict was never recorded, and the run of subtask `DF-31` ends `completed` without a PR
- **THEN** `DF-31` becomes `in_review`

#### Scenario: Forge answer lost
- **WHEN** the forge's answer to a push of `factory/task/DF-31` was lost or timed out, so the ref is recorded `upstream-failed`, and the run of subtask `DF-31` ends `completed` without a PR
- **THEN** `DF-31` becomes `in_review`

## MODIFIED Requirements

### Requirement: Run end maps to task status
On `RunReport` the control plane SHALL store outcome, detail, retry time, session id and workspace state, delete the sandbox, reset the task's resume count, and set the task status: `completed`→`in_review` (Done for a subtask without a pull request), `end_turn`→`waiting`, `blocked`→`blocked`, `limit_reached`→`limit_reached`, `rate_limited`→`rate_limited` with the resume time set to the reported retry time or one hour ahead when none was reported, `cancelled`→`waiting`, `failed`→`failed`.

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
- **WHEN** a run of a task with a writable workspace and a PR ends with outcome `completed`
- **THEN** the task becomes `in_review`

#### Scenario: Read-only subtask completes
- **WHEN** a run of read-only subtask `DF-21` ends with outcome `completed` and no message for `DF-21` is undelivered
- **THEN** `DF-21` becomes `completed` (Done)

#### Scenario: Blocked run
- **WHEN** a run reports `RUN_OUTCOME_BLOCKED`
- **THEN** the task becomes `blocked` and no new run starts until a message is queued

### Requirement: Run end of a read-only subtask
When a run of a subtask without a pull request ends `completed` and the task becomes Done, that run end SHALL count as both its Completion and its Done for dependencies, and SHALL close its open questions and approval requests as marking it done does. A task that becomes `queued` instead ("Run end with undelivered prompts or a human status") counts only the Completion.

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

#### Scenario: Writable subtask without a push unblocks a done dependency
- **WHEN** `DF-78` depends on `DF-77` with kind `done`, and subtask `DF-77` of `DF-76` (same project), with a writable workspace, no PR, not on an existing branch, no recorded push of `factory/task/DF-77`, no other task has `DF-77` as base task, and no message for `DF-77` undelivered, ends a run `completed`
- **THEN** `DF-78` becomes `queued`
