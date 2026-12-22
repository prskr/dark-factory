# Spec Delta

## MODIFIED Requirements

### Requirement: Task list filters
The task list SHALL filter by status group (Active = queued, running, rate limited, awaiting dependencies, waiting, blocked, in review, limit reached; Done = completed, cancelled, failed; All; Deleted) and by project (default: Active, all projects). The URL SHALL also take narrower filters `queued` (queued), `running` (running, rate limited) and `waiting` (the "Waiting" status group), which have no chip and select none. Filters SHALL be in the URL and apply to live updates.

#### Scenario: Live update respects filters
- **WHEN** the list shows Active tasks and a listed task becomes `completed`
- **THEN** the task leaves the list without a reload

#### Scenario: Narrower filter from a link
- **WHEN** `/tasks?status=queued` is opened
- **THEN** only queued tasks are listed, live updates keep that filter, and no status chip is marked current

#### Scenario: Task released from its dependencies
- **WHEN** the list shows Waiting tasks and a listed task leaves `awaiting_dependencies` for `queued`
- **THEN** the task leaves the list without a reload

#### Scenario: Active includes tasks that wait
- **WHEN** the task list opens with the default filter and there are tasks in `running`, `waiting`, `blocked` and `in_review`
- **THEN** all of them are listed, and the chips are Active, Done, All and Deleted

#### Scenario: Waiting task stays in Active
- **WHEN** the list shows Active tasks and a listed task goes from `running` to `waiting`
- **THEN** the task stays in the list

#### Scenario: Waiting from a project counter
- **WHEN** `/tasks?status=waiting` is opened from a project's Waiting counter
- **THEN** only tasks in awaiting dependencies, waiting, blocked, in review and limit reached are listed, and no status chip is marked current

#### Scenario: Deleted task leaves Done
- **WHEN** the list shows Done tasks and a listed task is deleted
- **THEN** the task leaves the list without a reload

#### Scenario: Deleted filter
- **WHEN** a board member opens `/tasks?status=deleted`
- **THEN** only deleted tasks are listed, each with its final status and deletion date

### Requirement: Mark done action
The details pane SHALL show the task status as a select above Project. Its menu SHALL list "Mark done" for every task except a `completed` or deleted one, disabled while the task is `queued` or `running`; a `completed` or deleted task shows the plain status name. Using it SHALL set the task to `completed` without a reload; the badge and the task list row update live. Tasks in `in_review` SHALL show an "In review" badge.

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

### Requirement: Reset workspace action
The task header SHALL offer "Reset workspace" in the task menu (see "Task menu"), not in the status select, for tasks without an active run, with a confirmation that names what is lost (unpushed commits, uncommitted changes without a WIP snapshot).

#### Scenario: Reset needs confirmation
- **WHEN** a board member chooses "Reset workspace" in the task menu
- **THEN** nothing changes until the confirmation is accepted

#### Scenario: Not in the status select
- **WHEN** a board member opens the status select of a task
- **THEN** it does not list "Reset workspace"

## ADDED Requirements

### Requirement: Task menu
The task header SHALL end with a borderless three-dot button that opens the task menu with the items "Export", "Reset workspace" and "Delete" (danger tone), in this order. "Delete" is disabled with a tooltip naming the blocking subtask when the task is not deletable.

#### Scenario: Deleted task has no menu
- **WHEN** a board member opens deleted `DF-1`
- **THEN** the header shows no task menu button and no pull request button

#### Scenario: Menu of a completed task
- **WHEN** a board member opens the task menu of completed `DF-10`
- **THEN** it lists "Export", "Reset workspace" and "Delete", and "Delete" is enabled

#### Scenario: Delete disabled in the menu
- **WHEN** a board member opens the task menu of `DF-19` whose subtask `DF-21` is running
- **THEN** "Delete" is disabled and its tooltip says "DF-21 is still running"

### Requirement: Deleted tasks only under the Deleted filter
The task list filters Active, Done and All and the link-only filters SHALL NOT list deleted tasks; the Deleted filter SHALL list only deleted tasks, top-level tasks and subtasks alike, each subtask as its own row.

#### Scenario: Deleted subtask in the Deleted filter
- **WHEN** `DF-21` was deleted with its parent `DF-19` and a board member opens `/tasks?status=deleted`
- **THEN** both `DF-19` and `DF-21` are listed

#### Scenario: All filter
- **WHEN** `DF-1` is deleted and a board member opens the task list with the All filter
- **THEN** `DF-1` is not listed

### Requirement: Deleted subtasks in open rows
An open task row and a list scoped to a task SHALL NOT list deleted subtasks. The task page SHALL still link them with the "deleted" marker.

#### Scenario: Open a task with a deleted subtask
- **WHEN** `DF-12` has subtasks `DF-13` (deleted) and `DF-16` (`waiting`) and a board member opens the row of `DF-12`
- **THEN** only `DF-16` is listed below `DF-12`, and the page of `DF-12` still links `DF-13` with the "deleted" marker

### Requirement: Deleted tasks in the project counters
The project counters (Queued, Running, Waiting, Done) SHALL NOT count deleted tasks.

#### Scenario: Done counter after a deletion
- **WHEN** project `DF` has 10 done tasks and one of them is deleted
- **THEN** the Done counter of `DF` shows 9

### Requirement: Delete action
The task menu SHALL offer Delete to board members on every instance, whether or not a retention period is set; it SHALL be enabled when the task is deletable (`task-retention`). The confirmation "Delete <key>?" SHALL name what is removed ("Removed") and what stays ("Stays"), as the tombstone rules of `task-retention` define them, list the subtasks deleted with the task, say that it cannot be undone, and offer "Export first". Its buttons SHALL be "Export first" (left), "Cancel" and "Delete".

#### Scenario: Confirmation layout
- **WHEN** a board member clicks Delete on `DF-19`
- **THEN** the dialog reads "Deletes DF-19 and its subtasks. This cannot be undone.", has the blocks "Removed", "Stays" and "Deleted with it" (a row per subtask: key, title, links "Open" and "Export"; on a phone one link to the subtask page), and the hint "“Export first” exports DF-19 only, not its subtasks."

#### Scenario: Export running
- **WHEN** "Export first" is running for `DF-1`
- **THEN** the button reads "Exporting…" and the hint reads "Preparing DF-1.zip. Delete is enabled when the download is complete."

#### Scenario: Export failed text
- **WHEN** the export of `DF-1` failed
- **THEN** the hint reads "Export failed. Nothing was deleted. Press “Export first” to try again." and Delete is enabled

#### Scenario: Confirm delete
- **WHEN** a board member clicks Delete on completed `DF-1` and confirms
- **THEN** the page reloads as the deleted task page

#### Scenario: Confirmation names removed and kept data
- **WHEN** a board member clicks Delete on completed `DF-1`
- **THEN** the confirmation names as removed the transcript, messages, artifacts, workspace, description, completion summary, status line, PR body and each run's detail text and summary, and as kept the title, status, PR link, run numbers, outcomes and times, and usage

#### Scenario: Delete without retention
- **WHEN** the instance has no retention period and a board member opens completed `DF-1`
- **THEN** the Delete action is offered and enabled

#### Scenario: Export first
- **WHEN** a board member clicks "Export first" in the delete confirmation of `DF-1`
- **THEN** `DF-1.zip` downloads, the confirmation stays open with its Delete button disabled until the control plane has sent the complete archive, and `DF-1` is not deleted until the board member confirms

#### Scenario: Export first fails
- **WHEN** the export started by "Export first" for `DF-1` ends with an error
- **THEN** the confirmation says that the export failed, offers "Export first" again, and `DF-1` is not deleted

#### Scenario: Confirm names the subtasks
- **WHEN** a board member clicks Delete on completed `DF-19` with completed subtasks `DF-21` and `DF-22`
- **THEN** the confirmation lists `DF-21` and `DF-22` as deleted too, each linked to its own page and Export, and says that "Export first" exports `DF-19` only

#### Scenario: Not deletable
- **WHEN** a board member opens `DF-19` whose subtask `DF-21` is running
- **THEN** the Delete action is disabled with a tooltip naming `DF-21`

### Requirement: Export action
The task menu SHALL offer Export to board members for every task that is not deleted, in any status (`task-export`). The export warning dialog "Export <key>?" SHALL say "The archive contains everything the transcript and artifacts contain, including secrets that were pasted or printed. No import is promised: the format is versioned, but there is no way to read an archive back into Dark Factory." and offer "Cancel" and "Download".

#### Scenario: Export a running task
- **WHEN** a board member clicks Export on running `DF-3`
- **THEN** the export warning is shown and confirming downloads `DF-3.zip`

### Requirement: Deleted task page
A deleted task's page SHALL show its key, title, final status, PR link, parent, creator, runs (number, outcome, times) and usage, and a banner "Deleted on <date> by <deleter>; transcript, messages and artifacts were removed". It SHALL show no transcript, no message input, no artifacts, no task menu and no actions; the details show no run detail text. In the Deleted filter each row shows the final status badge and the deletion date.

#### Scenario: Open a deleted task
- **WHEN** a board member opens deleted `DF-1`
- **THEN** the page shows the banner, the title, the PR link and the runs, and no transcript or message input

### Requirement: Links to deleted tasks
Every link to a deleted task (parent, subtasks, dependencies, memory provenance, related tasks) SHALL stay and SHALL show the key and title with a grey "deleted" marker after the title. The Memory section of a deleted task's run lists the changed memories ("Created m57") and "Open in Memory tab".

#### Scenario: Dependency deleted
- **WHEN** a board member opens `DF-24`, which depends on deleted `DF-23`
- **THEN** the details show `DF-23` with its title and a "deleted" marker, linked to the deleted task page

### Requirement: Deletion date on the task page
When automatic retention applies to a task, the details SHALL have a block "Retention" below Properties that offers the action Keep (a button on the same row as the state text, vertically aligned with it), and when its due date is at most 7 days away it SHALL also show "Will be deleted on <date>". A kept task SHALL show "Kept; not deleted automatically" with the action to remove the exemption.

#### Scenario: Keep a task
- **WHEN** `DF-1` shows "Will be deleted on 2026-12-01" and a board member clicks Keep
- **THEN** the page shows "Kept; not deleted automatically" and `DF-1` leaves the project's retention list

### Requirement: Retention settings of a project
The General tab of the project settings SHALL have a group "Task retention" with the select "Delete closed tasks after" (Instance default, Own period, Never; a days field with Own period) showing the effective retention period, and list the tasks due in the next 7 days with their due dates and the action Keep. Only an admin SHALL change the period; before saving a shorter period, the confirmation SHALL name how many tasks become due and when.

#### Scenario: Project sets its own period
- **WHEN** an admin sets 30 days for project `DF` while the instance default is 180 days
- **THEN** the confirmation names the number of tasks that become due 7 days from now, and after saving the settings show 30 days and the tasks of `DF` due in the next 7 days

#### Scenario: Board member without admin
- **WHEN** a board member without the role `admin` opens the project settings of `DF`
- **THEN** the retention period is shown read-only and the list with Keep is available
