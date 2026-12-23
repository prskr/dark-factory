# Spec Delta

## MODIFIED Requirements

### Requirement: Runs start for queued tasks
A task is due when its status is `queued` or `rate_limited`, it has no non-terminal run, its resume time is unset or in the past, and it does not wait for its parent's turn. While a run slot is free, the control plane SHALL start a run for a due task within one scheduler tick (`scheduling.tickMillis`, default 5 seconds) of it becoming due or of the slot becoming free, on any replica, without ever starting two concurrent runs for one task. Starting a run SHALL clear the task's resume time.

#### Scenario: New task
- **WHEN** task `DF-1` is created
- **THEN** run 1 of `DF-1` is created in state `pending` and the task status becomes `running`

#### Scenario: Two replicas
- **WHEN** two control plane replicas see the same queued task at the same time
- **THEN** exactly one run is created

#### Scenario: Due rate-limited task
- **WHEN** task `DF-2` is `rate_limited` with a resume time that has passed
- **THEN** a run starts without a message from a board member

#### Scenario: Not yet due
- **WHEN** task `DF-3` is `queued` with a resume time 5 minutes ahead
- **THEN** no run starts until that time

### Requirement: Prompts during a run
A message queued while a run is active and not `finalizing` SHALL be sent to the runtime as a prompt by the replica holding the run's stream, unless it waits for the parent's turn. This includes a run that is `awaiting_input`; no new run SHALL start for it. A message queued while the run is `finalizing` (including after `Release` or `Cancel`) SHALL stay held back; the run end makes the task `queued` and the next run delivers it.

#### Scenario: Follow-up during a turn
- **WHEN** a message is queued on a running task
- **THEN** the runtime receives it as a prompt and the transcript later shows it as a `UserMessage`

#### Scenario: Follow-up to an idle run
- **WHEN** a message is queued while the task's run is `awaiting_input`
- **THEN** the runtime receives it as a prompt, the run and task become `running`, and no sandbox is provisioned

#### Scenario: Message right after mark done
- **WHEN** a board member marks an idle task done and queues a message before the cancelled run has ended
- **THEN** the message is not sent to that run, the task becomes `queued` when the run ends, and a new run delivers it

### Requirement: Read-only subtask instructions
The read-only subtask instructions SHALL state that the checkout is read-only and pushes are rejected, name the checked-out branch, the branch to compare against and the base task's status when it is not active, say that a later message in the same run needs a fetch, that results and needed changes are reported (base task's PR, artifacts, `complete_task`), not made, and what to do if there is no change to check. They SHALL NOT assume a purpose such as a review.

#### Scenario: Instructions of DF-21
- **WHEN** a run of read-only subtask `DF-21` (base task `DF-20` with PR #12, project base `main`) connects
- **THEN** its instructions name `factory/task/DF-20` and `main`, say that pushes are rejected, point to `comment_on_pull_request`, `write_artifact` and `complete_task`, and don't contain the word "review"

#### Scenario: Cancelled base task
- **WHEN** `DF-20` is cancelled and a message starts a new run of `DF-21`
- **THEN** the instructions say that `DF-20` is cancelled and that a base task change the prompt needs but the checkout lacks is to be reported

#### Scenario: Nothing to check
- **WHEN** a run of read-only subtask `DF-21` connects
- **THEN** its instructions say to report and complete if the prompt asks for a check of changes and there are none, and that for other work few or no commits ahead are no reason to stop

## ADDED Requirements

### Requirement: Subtasks on the parent's branch wait for the parent's turn
A subtask whose base task is its parent SHALL NOT be started while the parent is at work, if it has undelivered messages and all of them, its assignment included, were written by the parent's agent. The parent is at work while its run is `pending`, `provisioning`, `connecting`, `preparing`, `running` or `finalizing`, or `awaiting_input` with an undelivered message. The subtask SHALL keep its status. Subtasks with another base task or none SHALL NOT wait.

#### Scenario: Review of the agent's own work
- **WHEN** the agent of `DF-20` creates `DF-21` with `base_task: "DF-20"` and `read_only: true`, commits after that in the same turn, and ends the turn
- **THEN** `DF-21` is `queued` until the turn has ended, and its first checkout contains the commit

#### Scenario: Second round without an open run
- **WHEN** `DF-21` is `completed` without an open run, and the agent of `DF-20` sends it "please look again" and commits a fix in the same turn
- **THEN** a new run of `DF-21` starts after the turn, and its checkout contains the fix

#### Scenario: Parent gets its next turn at once
- **WHEN** the push after the turn of `DF-20` is rejected with a finding, and the `push.rejected` message is undelivered while the run of `DF-20` is `awaiting_input`
- **THEN** `DF-21` stays `queued` until the next turn of `DF-20` has ended

#### Scenario: Push fails without a new turn
- **WHEN** the forge can't be reached for the push after the turn of `DF-20`, and its run becomes `awaiting_input` without an undelivered message
- **THEN** `DF-21` starts, on the commits that are on the forge

#### Scenario: Parent's run ends
- **WHEN** the run of `DF-20` ends during a turn, for example by a stop, its budget or a lost sandbox
- **THEN** `DF-21` stays `queued` while that run is `finalizing` and starts after it has ended

#### Scenario: Board member's message
- **WHEN** `DF-21` waits for its first start while `DF-20` is in a turn, and a board member sends a message to `DF-21`
- **THEN** a run of `DF-21` starts at once with the assignment and the message

#### Scenario: Another base task
- **WHEN** the agent of `DF-19` creates `DF-22` with `base_task: "DF-20"` during its turn
- **THEN** `DF-22` starts without waiting for the turn of `DF-19`

### Requirement: Messages of the parent's agent wait in an open run
Between the turns of an open run of a subtask whose base task is its parent, a message of the parent's agent SHALL be held back while the parent is at work, and SHALL be sent to that run as soon as the parent's turn or run has ended. All other messages, answers to questions included, SHALL be sent as usual. A run that starts SHALL get all undelivered messages.

#### Scenario: Second round in the open run
- **WHEN** the run of `DF-21` is `awaiting_input`, and the agent of `DF-20` sends it a message and goes on working in the same turn
- **THEN** the run of `DF-21` gets the message right after the turn of `DF-20` has ended, and not before

#### Scenario: Board member writes meanwhile
- **WHEN** that message of the agent is held back and a board member sends a message to `DF-21`
- **THEN** the board member's message starts a turn of `DF-21` at once, and the agent's message stays held back

#### Scenario: Answer to a question
- **WHEN** `DF-21` waits for an answer in an open run while `DF-20` is in a turn, and the question is answered
- **THEN** `DF-21` gets the answer at once

#### Scenario: Keep-alive window passes
- **WHEN** a message of the agent of `DF-20` is held back and the keep-alive window of the run of `DF-21` passes
- **THEN** the run stays open and gets the message after the turn of `DF-20`

#### Scenario: Parent works again while the subtask starts
- **WHEN** a run of `DF-21` was created, and a new turn of `DF-20` starts before the runtime of `DF-21` connects
- **THEN** the run of `DF-21` gets its messages and works
