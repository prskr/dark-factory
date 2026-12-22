# Spec Delta

## MODIFIED Requirements

### Requirement: Top-level tasks in the task list
With a status chip selected (Active, Done or All), the task list SHALL list only top-level tasks, and the status and project filters SHALL select among them. Active SHALL also list a top-level task in a final status while a task below it needs you. The link-only status filters (`queued`, `running`, `waiting`) SHALL list every matching task, subtasks included, as rows without disclosure control.

#### Scenario: Default list
- **WHEN** `DF-30` (top-level) has subtask `DF-31`, and `DF-40` was created by chat `DF-12-CHAT`
- **THEN** the default list shows `DF-30` and `DF-40`, and not `DF-31`

#### Scenario: Done parent with a waiting subtask
- **WHEN** a board member marked `DF-30` done while its subtask `DF-31` was `running` with an open PR and so stayed open, and `DF-31` becomes `waiting`
- **THEN** Active lists `DF-30` with the needs-you dot, its struck-through title and the status line "1 subtask needs you" until `DF-31` no longer needs you

#### Scenario: Project counter link
- **WHEN** `/tasks?status=waiting` is opened and subtask `DF-31` is `waiting`
- **THEN** `DF-31` is listed as its own row

## ADDED Requirements

### Requirement: Mark done asks before it cancels subtasks
If "Mark done" would cancel subtasks, or if the forge gives no answer about the PR of a subtask, the page SHALL show a confirmation, and nothing SHALL change until it is accepted. The confirmation SHALL list the subtasks that are cancelled (with the reason, unfinished or PR closed without a merge), become done, stay open, and stay open because the state of their PR is unknown. Otherwise "Mark done" SHALL work without a confirmation.

#### Scenario: Confirmation lists the subtasks
- **WHEN** `DF-30` is `waiting`, its subtask `DF-33` is `running` without a PR, the PR of `DF-34` was closed without a merge, `DF-32` is `in_review` without a PR, `DF-31` has an open PR, and a board member presses "Mark done"
- **THEN** a dialog says that `DF-33` (unfinished) and `DF-34` (PR closed without a merge) are cancelled, `DF-32` becomes done and `DF-31` stays open, and no status has changed

#### Scenario: Confirmed
- **WHEN** the board member accepts that confirmation
- **THEN** `DF-30` shows "Completed" without a reload and `DF-33` is `cancelled`

#### Scenario: Unknown state
- **WHEN** the forge can't be reached, the only subtask `DF-31` of `DF-30` is `in_review` with a PR, and a board member presses "Mark done"
- **THEN** a dialog says that the state of the PR of `DF-31` is unknown and that `DF-31` stays open

#### Scenario: Nothing to cancel
- **WHEN** the subtasks of `DF-30` are `DF-32`, `in_review` without a PR, and `DF-31` with a PR that was merged on the forge, and a board member presses "Mark done"
- **THEN** `DF-30` and both subtasks are `completed` without a dialog

#### Scenario: Live update while the dialog is open
- **WHEN** the dialog is open and a live update of the details pane arrives
- **THEN** the dialog stays open

### Requirement: Mark done confirms what was shown
An accepted confirmation SHALL carry the subtasks it showed as cancelled and as unknown. If marking done would then cancel a subtask that was not shown as cancelled, or finds an unknown state that was not shown as unknown, nothing SHALL change and a new confirmation with the current subtasks SHALL be shown.

#### Scenario: Pull request closed while the dialog is open
- **WHEN** the dialog showed `DF-31` as staying open, its PR is closed without a merge, and the board member accepts
- **THEN** no status changes and a new dialog shows `DF-31` as cancelled

#### Scenario: Pull request merged while the dialog is open
- **WHEN** the dialog showed `DF-31` as staying open and `DF-33` as cancelled, the PR of `DF-31` is merged, and the board member accepts
- **THEN** `DF-30` and `DF-31` are `completed` and `DF-33` is `cancelled`

### Requirement: Details rendering does not ask the forge
Rendering or live-updating the details pane SHALL NOT read PR states from the forge; only pressing "Mark done" and accepting its confirmation SHALL.

#### Scenario: Live updates
- **WHEN** the page of `DF-30`, whose subtask `DF-31` has a PR, is open and `DF-31` changes its status five times
- **THEN** the forge gets no request for the PR of `DF-31`

### Requirement: Reason for the wait for the parent's push
While a subtask waits for its parent's push (`task-tree`), the "Now" section of its details SHALL show below the status what it waits for, with a link to the parent, and that a message from a board member starts it now. The text SHALL differ between a parent whose turn is still running and one that has commits that are not pushed.

#### Scenario: Parent still in its turn
- **WHEN** `DF-21` waits and the agent of `DF-20` is in a turn
- **THEN** the page of `DF-21` shows "Waits for DF-20 to end its turn and push its commits. A message from you starts it now." below "queued", with "DF-20" as a link

#### Scenario: Push failed
- **WHEN** `DF-21` waits, the push of `DF-20` was rejected and `DF-20` is in no turn
- **THEN** the line reads "Waits for DF-20: its commits are not pushed. A message from you starts it now."

#### Scenario: Wait over
- **WHEN** the push of `DF-20` succeeds while the page of `DF-21` is open
- **THEN** the line disappears without a reload
