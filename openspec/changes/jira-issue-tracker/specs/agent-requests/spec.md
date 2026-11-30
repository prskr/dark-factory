## MODIFIED Requirements

### Requirement: Approving create-issue creates an issue
On approval of a `create-issue` request the control plane SHALL queue, in the decision's transaction, a job that creates an issue in the project's issue tracker from the stored payload, once per approval. It SHALL NOT call the tracker inside the decision's transaction. A denial SHALL create no issue. A `transport` failure or crash after the tracker created the issue but before its key was recorded MAY lead to a duplicate on retry; this is accepted.

#### Scenario: Approved
- **WHEN** a board member approves a `create-issue` request of `DF-12-CHAT`
- **THEN** one issue with the stored title, body and labels is created on the project's repository

#### Scenario: Approved with Jira
- **WHEN** a board member approves a `create-issue` request of `WEB-2-CHAT`, whose project's issue tracker is Jira project `KAN`
- **THEN** one issue with the stored title, body and labels is created in `KAN`, and the chat receives a message naming its key, such as `KAN-3`

#### Scenario: Denied
- **WHEN** a board member denies the request
- **THEN** no issue is created and the task receives the usual decision message

### Requirement: Outcome of the issue job
When the job ends, it SHALL queue one hidden message on the task with the new issue's key and URL, or with the tracker's error. A rate-limited or transport failure SHALL be retried; `invalid-input` and `unauthorized` SHALL NOT. After the key is recorded, the job SHALL NOT run again.

#### Scenario: Number reported
- **WHEN** the issue was created
- **THEN** `DF-12-CHAT` receives a hidden message with its key and URL

#### Scenario: Unknown label
- **WHEN** an approved request names a label the repository does not have
- **THEN** no issue is created, the task receives a message with the forge's error, and the approved request card shows that error

#### Scenario: Forge down at approval
- **WHEN** a board member approves while the forge is unreachable
- **THEN** the decision is stored and the job retries for up to an hour

#### Scenario: Forge down for over an hour
- **WHEN** the forge stays unreachable for more than an hour after the approval
- **THEN** the job gives up, the request records the last forge error, the task receives a hidden message with that error, and the approved request card shows it

#### Scenario: Body over Jira's limit
- **WHEN** an approved request's body is longer than Jira accepts for a description
- **THEN** no issue is created, the task receives a message with Jira's error, and the approved request card shows that error

#### Scenario: Outcome recorded before the change
- **WHEN** a request approved before this change recorded issue number 7
- **THEN** after migrating its card shows the created issue as `7` with its URL, and the job does not run again
