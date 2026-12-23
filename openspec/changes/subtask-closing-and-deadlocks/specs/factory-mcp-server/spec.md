# Spec Delta

## ADDED Requirements

### Requirement: Commits pushed before two factory tools
Before it sends a `create_subtask_on_my_branch` or `send_message` call from a writable workspace, the runtime SHALL push the commits of the task branch that are not pushed, by the rules of the push after a turn, and SHALL send the `PushReport` before the call. The request SHALL say whether all commits are on the remote, or why not, and whether the workspace has uncommitted changes. A failed push SHALL NOT keep the runtime from sending the call.

#### Scenario: New commits
- **WHEN** the agent of `DF-20` has 2 unpushed commits and calls `create_subtask_on_my_branch`
- **THEN** the control plane receives a `PushReport` with status `OK` and then the call, which says that all commits are on the remote

#### Scenario: Nothing to push
- **WHEN** the agent has no unpushed commits and calls `send_message`
- **THEN** nothing is pushed, no `PushReport` is sent, and the call says that all commits are on the remote

#### Scenario: Rejected push
- **WHEN** the Git proxy rejects the push before `create_subtask_on_my_branch` with a `df:secret-scan` finding
- **THEN** the call is sent with that finding as the reason

#### Scenario: Diverged workspace
- **WHEN** the workspace was found diverged when the run prepared it, and the agent calls `send_message`
- **THEN** nothing is pushed, and the call is sent with the divergence as the reason

#### Scenario: Uncommitted changes
- **WHEN** the workspace has a new file that is neither committed nor ignored, and the agent calls `create_subtask_on_my_branch`
- **THEN** the call says that the workspace has uncommitted changes

#### Scenario: Read-only workspace
- **WHEN** the agent of read-only subtask `DF-21` calls `send_message`
- **THEN** nothing is pushed and the call says nothing about a task branch

#### Scenario: Other tools
- **WHEN** the agent of `DF-20` has unpushed commits and calls `create_task`
- **THEN** the call is sent without a push, and the commits are pushed after the turn

#### Scenario: Reconnect after the push
- **WHEN** the stream drops after the push and before the result of `create_subtask_on_my_branch` arrives
- **THEN** the call is sent again with the same `call_id`, nothing is pushed again and exactly one task exists

### Requirement: One push of the task branch at a time
Pushes of the task branch before a call, after a turn and at the end of the run SHALL run one after the other and SHALL share the last pushed commit.

#### Scenario: Two calls at once
- **WHEN** the harness calls `create_subtask_on_my_branch` twice at the same time with one unpushed commit
- **THEN** the branch is pushed once, and both calls say that all commits are on the remote

#### Scenario: Push after an ended one
- **WHEN** the push before a call was ended at the limit, had reached the remote, and the turn ends without a newer commit
- **THEN** the push after the turn finds the remote up to date and reports status `OK`

### Requirement: A push before a call is limited
A call SHALL wait at most 30 seconds for the push before it, including the wait for another push. At the limit the runtime SHALL end the push and send the call with that reason. When the turn is interrupted, the run is stopped, or the turn ends for another reason, the runtime SHALL end the push before a call that was not sent yet, SHALL answer that call with an error and SHALL NOT send it. Calls that were sent SHALL NOT be affected.

#### Scenario: Slow push
- **WHEN** the push before `create_subtask_on_my_branch` has not finished after 30 seconds
- **THEN** the push is ended without a `PushReport`, and the call is sent with the reason that the push did not finish within 30 seconds

#### Scenario: Interrupt during the push
- **WHEN** a board member interrupts the turn while the push before `create_subtask_on_my_branch` is running
- **THEN** the harness gets "Interrupted by" with the board member's name at once, the push is ended, the control plane does not receive the call, and the commits are pushed after the turn

#### Scenario: Stop during the push
- **WHEN** a board member stops the run while the push before `create_subtask_on_my_branch` is running
- **THEN** the push is ended, the control plane does not receive the call, and finalize pushes the commits without waiting for the ended push

#### Scenario: Turn ends during the push
- **WHEN** the wall-clock budget is used up, or the harness crashes, while the push before `create_subtask_on_my_branch` is running
- **THEN** the push is ended and the control plane does not receive the call
