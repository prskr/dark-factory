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
The forge SHALL be asked before any task is locked, for all subtasks at once and for at most 3 seconds in total. A PR without an answer by then, and a PR that the task got after the read, SHALL count as without an answer. Statuses and recorded merges SHALL be read again under the locks and SHALL win over the forge's answer.

#### Scenario: Slow forge
- **WHEN** `DF-30` is marked done, the forge answers for `DF-31` (merged) at once and not within 3 seconds for `DF-32`
- **THEN** `DF-31` is `completed`, `DF-32` stays open, and `DF-30` is `completed`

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

### Requirement: Subtasks on the parent's branch wait for its push
A subtask that an agent creates during a turn with its own task as base task SHALL NOT start a run before that turn has ended and all commits of the parent's task branch are on the forge. Meanwhile it SHALL have the status it would have without this wait. A subtask with another base task, or none, SHALL NOT wait.

#### Scenario: Review of the agent's own work
- **WHEN** the agent of `DF-20` commits, creates read-only subtask `DF-21` with `base_task: "DF-20"`, commits again and ends its turn
- **THEN** `DF-21` is `queued` without a run until both commits are pushed, and its first checkout contains both

#### Scenario: Turn without new commits
- **WHEN** the agent of `DF-30` has no unpushed commits, creates `DF-31` with `base_task: "DF-30"` and ends its turn
- **THEN** a run of `DF-31` starts after the turn, although nothing was pushed

#### Scenario: Next turn follows at once
- **WHEN** a message for `DF-20` is queued during the turn that created `DF-21`, so that the next turn starts right after it
- **THEN** a run of `DF-21` starts after the push of the first turn, while the next turn is running

#### Scenario: Dependency as well
- **WHEN** the agent of `DF-30` creates `DF-32` with `base_task: "DF-30"` and a `done` dependency on `DF-31`, and `DF-31` is merged three turns later
- **THEN** `DF-32` is `awaiting_dependencies` until the merge and then starts without a further wait

#### Scenario: Other base task
- **WHEN** the agent of `DF-19` creates `DF-21` with `base_task: "DF-20"`
- **THEN** `DF-21` starts during the turn of `DF-19`

### Requirement: Messages to subtasks on the parent's branch wait for its push
A message that an agent sends during a turn to a subtask based on its own task SHALL NOT reach that subtask's agent before the turn has ended and all commits of the parent's task branch are on the forge, neither in a new run nor in an open one. Other messages queued on the subtask meanwhile SHALL wait with it. Answers to questions SHALL NOT wait.

#### Scenario: Second review round
- **WHEN** `DF-21` is `completed` without an open run, and the agent of `DF-20` commits a fix, sends "please look again" to `DF-21` and ends its turn
- **THEN** `DF-21` is `queued`, its next run starts after the push, and its checkout contains the fix

#### Scenario: Open run
- **WHEN** the run of `DF-21` waits for input in its keep-alive window, and the agent of `DF-20` commits a fix and sends "please look again"
- **THEN** the message reaches that run only after the push, so that a `git fetch` gets the fix, and the control plane does not refresh the checkout

#### Scenario: Answer to a blocking question
- **WHEN** the agent of `DF-20` answers a blocking question of `DF-21` during a turn
- **THEN** `DF-21` gets the answer at once

### Requirement: End of the wait for the parent's push
A failed or rejected push, and a run that ends with unpushed commits, SHALL NOT end the wait; the next time all commits are pushed, at a turn end or a run end, SHALL. The wait SHALL also end when the parent becomes `completed`, `failed` or `cancelled`, and when a board member sends the subtask a message. The subtask then starts from what is on the forge.

#### Scenario: Rejected push
- **WHEN** the Git proxy rejects the push after the turn that created `DF-21`, and the push after the next turn is accepted
- **THEN** no run of `DF-21` starts before the second push

#### Scenario: Run stopped by a board member
- **WHEN** a board member stops the run of `DF-20` during the turn that created `DF-21`, and the run's final push succeeds
- **THEN** a run of `DF-21` starts

#### Scenario: Sandbox lost
- **WHEN** the sandbox of `DF-20` is lost during the turn that created `DF-21`, and `DF-20` resumes automatically
- **THEN** `DF-21` waits until the resumed run has ended a turn with all commits pushed

#### Scenario: Parent failed
- **WHEN** the sandbox of `DF-20` is lost during the turn that created `DF-21`, and `DF-20` becomes `failed` after its last automatic resume
- **THEN** a run of `DF-21` starts from the state of `factory/task/DF-20` on the forge

#### Scenario: Diverged workspace
- **WHEN** the workspace of `DF-20` is diverged, so that nothing is pushed, and its run ends
- **THEN** `DF-21` stays `queued`, and a board member's message to `DF-21` starts its run
