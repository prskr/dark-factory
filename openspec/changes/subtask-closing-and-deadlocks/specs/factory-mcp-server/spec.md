# Spec Delta

## ADDED Requirements

### Requirement: Commits pushed before create_task and send_message
Before it sends a `create_task` or `send_message` call from a writable workspace, the runtime SHALL push the task branch if it has commits that are not pushed, by the rules of the push after a turn, and SHALL send the `PushReport` before the call. The request SHALL say whether all commits are on the remote, or why not, and whether the workspace has uncommitted changes. A failed push SHALL NOT keep the runtime from sending the call. A read-only workspace SHALL push nothing and say nothing.

#### Scenario: New commits
- **WHEN** the agent of `DF-20` has 2 unpushed commits and calls `create_task`
- **THEN** the control plane receives a `PushReport` with status `OK` and then the call, which says that all commits are on the remote

#### Scenario: Nothing to push
- **WHEN** the agent has no unpushed commits and calls `send_message`
- **THEN** nothing is pushed, no `PushReport` is sent, and the call says that all commits are on the remote

#### Scenario: Rejected push
- **WHEN** the Git proxy rejects the push before `create_task` with a `df:secret-scan` finding
- **THEN** the call is sent with that finding as the reason

#### Scenario: Diverged workspace
- **WHEN** the workspace was found diverged when the run prepared it, and the agent calls `send_message`
- **THEN** nothing is pushed, and the call is sent with the divergence as the reason

#### Scenario: Uncommitted changes
- **WHEN** the workspace has a new file that is neither committed nor ignored, and the agent calls `create_task`
- **THEN** the call says that the workspace has uncommitted changes

#### Scenario: Read-only workspace
- **WHEN** the agent of read-only subtask `DF-21` calls `create_task`
- **THEN** nothing is pushed and the call says nothing about a task branch

#### Scenario: Reconnect after the push
- **WHEN** the stream drops after the push and before the result of `create_task` arrives
- **THEN** the call is sent again with the same `call_id`, nothing is pushed again and exactly one task exists

### Requirement: One push of the task branch at a time
Pushes of the task branch before a call, after a turn and at the end of the run SHALL run one after the other and SHALL share the last pushed commit.

#### Scenario: Two calls at once
- **WHEN** the harness calls `create_task` twice at the same time with one unpushed commit
- **THEN** the branch is pushed once, and both calls say that all commits are on the remote

#### Scenario: Turn ends during the push
- **WHEN** a turn ends while the push before a call is still running
- **THEN** the push after the turn starts only when the first one has ended, and pushes nothing if there is no newer commit

### Requirement: A push does not block a call for good
A call SHALL wait at most 2 minutes for the push before it. After that it SHALL be sent with the reason that the push did not finish, while the push goes on. An interrupt or a stop of the run during the push SHALL answer the call as cancelled at once, and the call SHALL NOT be sent, also when the push ends later.

#### Scenario: Slow push
- **WHEN** the push before `create_task` takes longer than 2 minutes
- **THEN** the call is sent with the reason that the push did not finish, and the push is not aborted

#### Scenario: Interrupt during the push
- **WHEN** a board member interrupts the turn while the push before `create_task` is running, and the push succeeds after the turn has ended
- **THEN** the harness gets "Interrupted by" with the board member's name, the branch is pushed, and the control plane receives no `create_task` call

#### Scenario: Stop during the push
- **WHEN** a board member stops the run while the push before `create_task` is running
- **THEN** the control plane receives no `create_task` call
