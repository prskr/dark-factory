# Spec Delta

## ADDED Requirements

### Requirement: Starting tasks
While the active run of a `running` task has not begun its first turn (run state `pending`, `provisioning`, `connecting` or `preparing`), the web UI SHALL show "starting" in the look of `queued` instead of "running", wherever it shows the status of a task or chat. When the first turn begins, "running" SHALL replace it within 2 seconds without a reload. Filters, counters and actions SHALL treat the task as `running`.

#### Scenario: No sandbox yet
- **WHEN** run 1 of `DF-14` is `provisioning`
- **THEN** its row in the task list has the badge "starting", and its page shows "starting" in the header, in the status select and in "Now"

#### Scenario: First turn begins
- **WHEN** `DF-14` is shown as "starting" and its run begins the first turn
- **THEN** within 2 seconds the row in the task list has no badge and the page header shows "running", without a reload

#### Scenario: Subtask on the page of its parent
- **WHEN** the page of `DF-30` is open, its subtask `DF-31` is shown as "starting" in the Subtasks tab, and the run of `DF-31` begins its first turn
- **THEN** within 2 seconds the tab shows `DF-31` as "running", without a reload

#### Scenario: Message to an idle run
- **WHEN** the run of `waiting` task `DF-14` is still alive and begins a turn for a new message
- **THEN** `DF-14` is shown as "running" and not as "starting"

#### Scenario: Filter and actions
- **WHEN** `DF-14` is shown as "starting" and a board member opens the task list with the filter `running` and then the page of `DF-14`
- **THEN** the list contains `DF-14`, and "Mark done" is disabled in its status menu

### Requirement: Restart after an infrastructure failure
While a task with a resume count above 0 is starting, its "Now" section SHALL read "Starting again · <reason> · attempt N of M". The reason SHALL be how its last ended run ended, in the words used next to a resume time. N SHALL be the resume count plus 1, and M `runs.maxAutoResumes` plus 1. For a starting task with resume count 0 it SHALL read "starting".

#### Scenario: Sandbox lost
- **WHEN** run 1 of `DF-8` ended `sandbox_lost`, run 2 is `provisioning` and `runs.maxAutoResumes` is 3
- **THEN** "Now" reads "Starting again · sandbox lost · attempt 2 of 4"

#### Scenario: Restart fails too
- **WHEN** run 2 of `DF-8` then ended `connect_timeout` and run 3 is `connecting`
- **THEN** "Now" reads "Starting again · sandbox did not connect · attempt 3 of 4"

#### Scenario: Restart by a message
- **WHEN** `DF-8` is `failed` after its last attempt, a board member sends a message and the next run is `pending`
- **THEN** "Now" reads "starting"

## MODIFIED Requirements

### Requirement: Task list
The UI SHALL list tasks in the chosen sort order (default: last update, newest first) with key, title, status cue, time of the last update and status line, and update statuses and order live without a reload. A task's last update SHALL be the latest of its creation, a status change and a rename. Agent output and queued messages that do not change the status SHALL NOT change it.

#### Scenario: Status changes while viewing
- **WHEN** a listed task changes from `queued` to `running`
- **THEN** the list shows the badge "starting" within 2 seconds without a page reload

#### Scenario: Status change moves a task up
- **WHEN** the list shows the default sort and the third task changes its status
- **THEN** within 2 seconds that task is listed first without a page reload, and its row shows the new update time

### Requirement: Status cues on task rows
A task row SHALL show no status badge for `completed` and for `running`, except the badge "starting" while the task is starting. A `completed` task's title SHALL be struck through. A task that needs you SHALL show the needs-you dot in place of its badge. Every other status SHALL keep its badge.

#### Scenario: Running task
- **WHEN** `DF-14` is `running` and its run has begun its first turn
- **THEN** its row shows no badge

#### Scenario: Done task
- **WHEN** `DF-10` is `completed`
- **THEN** its row shows no badge and its title is struck through

#### Scenario: Failed task
- **WHEN** `DF-8` is `failed`
- **THEN** its row shows the failed badge
