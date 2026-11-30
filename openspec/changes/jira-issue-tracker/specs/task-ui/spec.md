## MODIFIED Requirements

### Requirement: New task composer
The UI SHALL offer a new-task composer, opened from the new-task action of the rail or bottom bar, with project, assignee (persona), one description field and an options menu holding the optional linked issue (an issue key) and the optional existing branch. Submitting it SHALL get the issue from the project's issue tracker to store its fixed id, SHALL create the task through the task-management operations and open the new task.

#### Scenario: Create DF-1
- **WHEN** a board member submits the composer for project `DF` with a description
- **THEN** the new task `DF-1` opens with status `queued`

#### Scenario: Missing description
- **WHEN** the composer is submitted with an empty description
- **THEN** the composer stays open with an error and the chosen project and assignee kept

#### Scenario: Linked issue set
- **WHEN** issue 7 is entered in the options menu
- **THEN** the composer shows "Issue 7" as a removable chip and the task is created linked to issue 7

#### Scenario: Jira issue set
- **WHEN** `KAN-1` is entered for project `WEB`, whose issue tracker is Jira
- **THEN** the composer shows "Issue KAN-1" as a removable chip and the task is created linked to `KAN-1` with Jira's fixed id

#### Scenario: Unknown issue
- **WHEN** `KAN-999` is entered for `WEB` and Jira has no such issue
- **THEN** the composer stays open with an error at the issue saying it does not exist, and the entered values are kept

#### Scenario: Existing branch set
- **WHEN** branch `renovate/serde-1.x` is entered in the options menu
- **THEN** the composer shows "Branch renovate/serde-1.x" as a removable chip and the task is created on that branch

#### Scenario: Rejected branch
- **WHEN** the composer is submitted with branch `renovate/serde-1.x` while `DF-13` holds it
- **THEN** the composer stays open with an error naming `DF-13` and the entered values kept
