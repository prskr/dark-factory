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
