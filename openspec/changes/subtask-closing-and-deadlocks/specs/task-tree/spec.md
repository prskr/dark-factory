# Spec Delta

## MODIFIED Requirements

### Requirement: Completion blocked by open subtasks
`complete_task` SHALL produce an error result listing the keys of the task's open subtasks, with their PR links where they exist, and SHALL leave the task and its run unchanged while any subtask is open. A board member SHALL still be able to mark the task done, which closes its subtasks ("Closing subtasks with their parent").

#### Scenario: Iteration not merged yet
- **WHEN** the agent of `DF-30` calls `complete_task` while subtask `DF-31` has an unmerged PR into `factory/task/DF-30`
- **THEN** the result has `is_error: true` naming `DF-31` and its PR, and the run doesn't end after the turn

#### Scenario: All subtasks finished
- **WHEN** the agent of `DF-20` calls `complete_task` and its only subtask `DF-22` is `in_review` without a PR
- **THEN** the call succeeds as without subtasks

#### Scenario: Board member marks done
- **WHEN** a board member marks `DF-30` done and confirms it while `DF-31` is open, `waiting` and without a PR
- **THEN** `DF-30` becomes `completed` and `DF-31` becomes `cancelled`

### Requirement: Base task at creation
`create_task` SHALL accept an optional `base_task` (task key): a task of the run's project, other than the caller's own, that is not Done (`completed`), `failed` or `cancelled`. Any other value SHALL produce an error result naming the key and create nothing. A subtask on the caller's own branch is created with `create_subtask_on_my_branch` (`factory-tools`). The base task SHALL NOT change after creation. `base_task` and `branch` together SHALL produce an error result and create nothing.

#### Scenario: Reviewer based on the implementation
- **WHEN** the agent of `DF-19` creates `DF-21` with `base_task: "DF-20"`
- **THEN** `DF-21` has base task `DF-20`

#### Scenario: Iteration on the feature branch
- **WHEN** the agent of `DF-30` creates `DF-31` with `create_subtask_on_my_branch`
- **THEN** `DF-31` has parent `DF-30` and base task `DF-30`

#### Scenario: Base task already done
- **WHEN** `create_task` names `base_task: "DF-5"` and `DF-5` is `completed`
- **THEN** the result has `is_error: true` naming `DF-5` and no task is created

#### Scenario: Unknown base task
- **WHEN** `create_task` names `base_task: "DF-999"`, which doesn't exist in the project
- **THEN** the result has `is_error: true` naming `DF-999` and no task is created

### Requirement: Read-only subtasks need a base task and are none
A task of kind `task` with a read-only workspace SHALL have a base task. A task with a read-only workspace, chats included, SHALL NOT be the base task of another task: `create_task` naming one as `base_task` SHALL produce the invalid base task error, naming the read-only workspace as a possible reason, and create nothing. A read-only subtask created with `create_subtask_on_my_branch` SHALL have the caller's task as base task.

#### Scenario: Read-only subtask as base task
- **WHEN** an agent calls `create_task` with `base_task: "DF-21"` and `DF-21` is a read-only subtask
- **THEN** the result has `is_error: true` naming `DF-21` and a read-only workspace as a reason, and no task is created

#### Scenario: Read-only subtask on the caller's own branch
- **WHEN** the agent of `DF-30` calls `create_subtask_on_my_branch` without `writable`
- **THEN** a read-only subtask with parent `DF-30` and base task `DF-30` exists

## ADDED Requirements

### Requirement: Closing subtasks with their parent
When a task becomes Done because a board member marked it done or its PR was merged, by the forge's report or through `merge_subtask_pr`, each of its subtasks that is not `completed`, `failed` or `cancelled` SHALL be closed in the same transaction. A subtask without a PR SHALL become Done if it is `in_review` and SHALL be cancelled otherwise. A subtask with a PR follows "Closing a subtask with a pull request". Final subtasks SHALL NOT change.

#### Scenario: Finished review
- **WHEN** a board member marks `DF-30` done while its subtask `DF-32` is `in_review` without a PR
- **THEN** `DF-32` becomes `completed`

#### Scenario: Unfinished subtasks
- **WHEN** the PR of `DF-30` is merged while its subtasks without a PR are `running`, `queued`, `waiting`, `blocked`, `awaiting_dependencies`, `rate_limited` and `limit_reached`
- **THEN** all of them are `cancelled` and the active run of the running one is stopped

#### Scenario: Already final subtasks
- **WHEN** `DF-30` is marked done while its subtasks are `completed`, `failed` and `cancelled`, each with a PR that is not recorded as merged
- **THEN** none of them changes, the forge is not asked about their PRs and no audit entry is written for them

#### Scenario: Merge by the parent's agent
- **WHEN** `merge_subtask_pr` merges the PR of `DF-31` while `DF-33`, a subtask of `DF-31`, is `waiting` without a PR
- **THEN** `DF-31` is `completed` and `DF-33` is `cancelled`

#### Scenario: Merge on a cancelled task
- **WHEN** the PR of cancelled task `DF-30` is merged while its subtask `DF-31`, reopened by a message, is `running`
- **THEN** `DF-30` stays `cancelled` and `DF-31` stays `running`

### Requirement: Closing a subtask with a pull request
Before subtasks are closed, the control plane SHALL read from the forge the state of each PR, attached ones included, that is not recorded as merged. Whatever its status, a subtask that is not final SHALL become Done if its PR is merged, SHALL be cancelled if its PR is closed without a merge, and SHALL stay open if its PR is open or the forge gives no answer. A pending job that opens a PR SHALL count as an open PR. A PR recorded as merged SHALL count as no PR.

#### Scenario: Open pull request
- **WHEN** `DF-30` is marked done while its subtask `DF-31` is `running` and its draft PR is open on the forge
- **THEN** `DF-31` stays `running` and its run goes on

#### Scenario: Merged without a webhook
- **WHEN** a project has no webhook, a human merged the PR of `DF-31`, `DF-31` is `in_review`, and its parent `DF-30` is marked done
- **THEN** `DF-31` is `completed`, its merge time is set, and a later merge webhook for the PR changes nothing

#### Scenario: Merged while the subtask runs
- **WHEN** the PR of `DF-31` is merged on the forge but not recorded, `DF-31` is `running`, and its parent `DF-30` is marked done
- **THEN** `DF-31` is `completed` and its run is stopped

#### Scenario: Closed without a merge
- **WHEN** the PR of `DF-31` was closed without a merge, `DF-31` is `in_review`, `DF-40` awaits it with kind `done`, and its parent `DF-30` is marked done
- **THEN** `DF-31` is `cancelled` and `DF-40` stays `awaiting_dependencies`

#### Scenario: Forge gives no answer
- **WHEN** the forge can't be reached and the PR of `DF-30` is merged by a webhook that still arrives, while its subtask `DF-31` is `in_review` with a PR
- **THEN** `DF-30` is `completed` and `DF-31` stays `in_review`

#### Scenario: Attached pull request
- **WHEN** `DF-34` works on `renovate/serde-1.x` with attached PR #40, #40 was closed by its author, and its parent `DF-30` is marked done
- **THEN** `DF-34` is `cancelled`

#### Scenario: Pull request about to open
- **WHEN** `DF-30` is marked done while its subtask `DF-31` is `in_review` and the job that opens its draft PR is pending
- **THEN** `DF-31` stays `in_review`

#### Scenario: Pull request never opened
- **WHEN** `DF-31` pushed its branch, the job that opens its PR has given up, `DF-31` is `in_review`, and its parent `DF-30` is marked done
- **THEN** `DF-31` becomes `completed` and its branch stays on the forge

#### Scenario: Reopened after a recorded merge
- **WHEN** the merge of the PR of `DF-31` is recorded, a message reopened `DF-31`, it is `running`, and its parent `DF-30` is marked done
- **THEN** `DF-31` becomes `cancelled`

### Requirement: Reading pull request states
The forge SHALL be asked before any task is locked, for all subtasks at once, for at most 3 seconds, and for at most 2 seconds over all closings of one webhook delivery. A PR without an answer by then, and a PR that the task got after the read, SHALL count as without an answer. Statuses and recorded merges SHALL be read again under the locks and SHALL win over the forge's answer.

#### Scenario: Slow forge
- **WHEN** `DF-30` is marked done, the forge answers for `DF-31` (merged) at once and not within 3 seconds for `DF-32`
- **THEN** `DF-31` is `completed`, `DF-32` stays open, and `DF-30` is `completed`

#### Scenario: Two closings in one webhook delivery
- **WHEN** one merge delivery completes `DF-30` and `OPS-7`, two projects on the same repository, and the forge doesn't answer about the PRs of their subtasks
- **THEN** both are `completed`, their subtasks with a PR stay open, and the delivery is answered after at most 2 seconds of waiting for the forge

#### Scenario: Pull request appears in between
- **WHEN** the PR of `DF-31` is recorded after the states were read and before `DF-30` becomes Done
- **THEN** `DF-31` stays open

#### Scenario: Subtask finishes in between
- **WHEN** the forge answered that the PR of `DF-31` is open, and a merge webhook makes `DF-31` `completed` before `DF-30` becomes Done
- **THEN** `DF-31` stays `completed`, and what is below it is closed

### Requirement: Closing at every depth
Closing SHALL apply the same rules to the subtasks of each subtask, at any depth, also below one that becomes Done or cancelled and below one that was `completed`, `failed` or `cancelled` before. Below a subtask that stays open nothing SHALL change.

#### Scenario: Below a subtask that becomes done
- **WHEN** `DF-30` is marked done, its subtask `DF-32` is `in_review` without a PR, and `DF-34`, a subtask of `DF-32`, is `waiting` without a PR
- **THEN** `DF-32` is `completed` and `DF-34` is `cancelled`

#### Scenario: Pull request below a cancelled subtask
- **WHEN** `DF-30` is marked done, its subtask `DF-32` is `waiting` without a PR, and `DF-34`, a subtask of `DF-32`, is `in_review` with an open PR
- **THEN** `DF-32` is `cancelled` and `DF-34` stays `in_review`

#### Scenario: Below a subtask that stays open
- **WHEN** `DF-30` is marked done, its subtask `DF-31` has an open PR, and `DF-35`, a subtask of `DF-31`, is `running` without a PR
- **THEN** `DF-31` and `DF-35` keep their status

#### Scenario: Below a subtask that was done before
- **WHEN** `DF-30` is marked done, its subtask `DF-32` was `completed` before, and `DF-34`, a subtask of `DF-32`, is `running` without a PR
- **THEN** `DF-34` is `cancelled`

### Requirement: Effects of closing subtasks
A subtask closed with its parent SHALL get the effects of a merge or a cancellation, and its own audit entry with the actor and the key of the task that became Done. No child-ended message SHALL be queued on a task inside the closed tree; the parent of the task that became Done SHALL be woken as for any Done. A subtask that becomes Done SHALL satisfy dependencies on it, but no task cancelled in the same transaction SHALL start.

#### Scenario: Audit entries
- **WHEN** a board member marks `DF-30` done, which completes `DF-32` and cancels `DF-33`
- **THEN** a `task.done` entry for `DF-32` and a `task.cancel` entry for `DF-33` exist, both naming the board member and `DF-30`

#### Scenario: Waiting sibling
- **WHEN** `DF-30` is marked done, its subtask `DF-32` is `in_review` without a PR, and its subtask `DF-33` is `awaiting_dependencies` on `DF-32` with kind `done`
- **THEN** `DF-32` is `completed`, `DF-33` is `cancelled` and no run of `DF-33` starts

#### Scenario: Dependent outside the tree
- **WHEN** `DF-40`, not below `DF-30`, is `awaiting_dependencies` on `DF-32` with kind `done`, and closing the subtasks of `DF-30` makes `DF-32` Done
- **THEN** `DF-40` becomes `queued`

#### Scenario: Wake-ups
- **WHEN** `DF-30`, a subtask of `DF-19`, is marked done and three tasks below `DF-30` are closed with it
- **THEN** `DF-19` gets one `task.child_ended` message, for `DF-30`, and no task below `DF-19` gets one

### Requirement: Events that do not close subtasks
A Completion SHALL NOT close subtasks, also when it makes a read-only subtask Done. Archiving a chat SHALL NOT close them either. A message that reopens a Done task SHALL NOT reopen the subtasks closed with it.

#### Scenario: Read-only subtask completes
- **WHEN** read-only subtask `DF-21` completes while its own subtask `DF-23` is `in_review` without a PR
- **THEN** `DF-21` is `completed` and `DF-23` stays `in_review`

#### Scenario: Chat archived
- **WHEN** a board member archives `DF-12-CHAT` while its subtask `DF-13` is `running`
- **THEN** `DF-13` stays `running`

#### Scenario: Parent reopened
- **WHEN** marking `DF-30` done cancelled `DF-33`, and a message then reopens `DF-30`
- **THEN** `DF-30` is `queued` and `DF-33` stays `cancelled`

### Requirement: Subtasks on the parent's branch see its commits
When an agent creates a subtask on its own branch, or sends a message to such a subtask, every commit it made on its task branch before the call SHALL be on the forge before the subtask starts or gets the message.

#### Scenario: Review of the agent's own work
- **WHEN** the agent of `DF-20` commits and, in the same turn, creates `DF-21` with `create_subtask_on_my_branch`
- **THEN** `DF-21` starts without waiting for the end of the turn, and its first checkout contains the commit

#### Scenario: Second review round
- **WHEN** `DF-21` is `completed` without an open run, and the agent of `DF-20` commits a fix and sends "please look again" to `DF-21`
- **THEN** a new run of `DF-21` starts, and its checkout contains the fix
