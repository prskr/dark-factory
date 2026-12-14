# Spec Delta

## MODIFIED Requirements

### Requirement: Top-level tasks in the task list
With a status chip selected (Active, Done or All), the task list SHALL list only top-level tasks, delegated tasks included, and the status and project filters SHALL select among them. Active SHALL also list a top-level task in a final status while a task below it needs you. The link-only status filters (`queued`, `running`, `waiting`) SHALL list every matching task, subtasks included, as rows without disclosure control.

#### Scenario: Default list
- **WHEN** `DF-30` (top-level) has subtask `DF-31`, and `DF-40` was created by chat `DF-12-CHAT`
- **THEN** the default list shows `DF-30` and `DF-40`, and not `DF-31`

#### Scenario: Done parent with a waiting subtask
- **WHEN** a board member marked `DF-30` done while its subtask `DF-31` is still open, and `DF-31` becomes `waiting`
- **THEN** Active lists `DF-30` with the needs-you dot, its struck-through title and the status line "1 subtask needs you" until `DF-31` no longer needs you

#### Scenario: Project counter link
- **WHEN** `/tasks?status=waiting` is opened and subtask `DF-31` is `waiting`
- **THEN** `DF-31` is listed as its own row

#### Scenario: Delegated task in its project
- **WHEN** the project filter is `WEB` and `WEB-7` is a delegated task of `HOME-12`
- **THEN** the list shows `WEB-7` as a top-level row

## ADDED Requirements

### Requirement: Delegated tasks below their parent
Where a task's children are listed (an open row, a scoped list, the Subtasks tab), a delegated task SHALL be listed with its subtasks and marked "Delegated" with its project's name. It SHALL count in the parent's done/total chip like a subtask.

#### Scenario: Open home task
- **WHEN** a board member opens the row of `HOME-12`, whose children are subtask `HOME-13` and delegated task `WEB-7`
- **THEN** both are listed below `HOME-12`, and the row of `WEB-7` shows "Delegated" and the name of project `WEB`

### Requirement: Parent in another project in the task details
The task details of a delegated task SHALL show its parent link with the parent's project name, and a "Delegated from" label instead of "Parent".

#### Scenario: Delegated task opened
- **WHEN** a board member opens `WEB-7`, delegated by `HOME-12` ("Launch pricing", project "Home")
- **THEN** the details show "Delegated from" with "Home · HOME-12 · Launch pricing" linking to `HOME-12`
