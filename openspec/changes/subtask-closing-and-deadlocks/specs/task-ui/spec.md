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

### Requirement: Mark done action
The details pane SHALL show the task status as a select above Project. Its menu SHALL list "Mark done" for every task except a `completed` or deleted one, disabled while the task is `queued` or `running`; a `completed` or deleted task shows the plain status name. Using it, and accepting the confirmation if one is needed, SHALL set the task to `completed` without a reload; the badge and the task list row update live. Tasks in `in_review` SHALL show an "In review" badge.

#### Scenario: Mark done from the status select
- **WHEN** a board member presses "Mark done" on a `waiting` task
- **THEN** the badge shows "Completed", the action disappears and the task moves to the "Done" filter

#### Scenario: Disabled while working
- **WHEN** the task is `running`
- **THEN** the status menu shows "Mark done" disabled

#### Scenario: Plain status when completed
- **WHEN** the task is `completed`
- **THEN** the details pane shows the status without a menu

#### Scenario: Deleted failed task
- **WHEN** a board member opens deleted `DF-4`, whose final status is `failed`
- **THEN** the details pane shows "Failed" without a menu

#### Scenario: Task started meanwhile
- **WHEN** the page of `DF-30` still offers "Mark done", `DF-30` has become `running`, its subtask `DF-33` is `waiting` with a PR, and a board member presses "Mark done"
- **THEN** the request is refused without a confirmation and without a request to the forge, and the pane shows `DF-30` as running

## ADDED Requirements

### Requirement: Mark done asks before it cancels subtasks
If "Mark done" would cancel subtasks, or if the forge gives no answer about the PR of a subtask, the page SHALL show a confirmation that lists both kinds, the cancelled ones with the reason (unfinished, or PR closed without a merge), and nothing SHALL change until it is accepted. Once accepted, the subtasks SHALL be closed by their state at that moment, without another question. Otherwise "Mark done" SHALL work without a confirmation.

#### Scenario: Confirmation lists the subtasks
- **WHEN** `DF-30` is `waiting`, its subtask `DF-33` is `running` without a PR, the PR of `DF-34` was closed without a merge, and a board member presses "Mark done"
- **THEN** a dialog says that `DF-33` (unfinished) and `DF-34` (PR closed without a merge) are cancelled, and no status has changed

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

#### Scenario: Subtask changed while the dialog is open
- **WHEN** the dialog listed only `DF-33` (unfinished), `DF-33` became `in_review` without a PR and the PR of `DF-31` was closed without a merge meanwhile, and the board member accepts
- **THEN** `DF-30` and `DF-33` are `completed` and `DF-31` is `cancelled`, without another dialog

### Requirement: Details rendering does not ask the forge
Rendering or live-updating the details pane SHALL NOT read PR states from the forge; only pressing "Mark done" and accepting its confirmation SHALL.

#### Scenario: Live updates
- **WHEN** the page of `DF-30`, whose subtask `DF-31` has a PR, is open and `DF-31` changes its status five times
- **THEN** the forge gets no request for the PR of `DF-31`
