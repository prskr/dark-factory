# Spec Delta

## ADDED Requirements

### Requirement: Request cards follow the permissions
A pending request card SHALL offer only the decisions the user may take: without `approval:decide` it SHALL show "Waiting for a decision" instead of inputs and buttons; a `network-access` card SHALL offer the scope instance and "Deny always" only with `egress:manage`. This SHALL hold in the inbox, on the task and chat timeline and in live updates.

#### Scenario: Card for a controller
- **WHEN** a user with only `controller` opens the inbox with a pending question and a pending `network-access` request
- **THEN** both cards show their text and "Waiting for a decision", and neither an input nor a button that decides

#### Scenario: Network access card for a board member
- **WHEN** a user with only `board-member` opens a pending `network-access` request at 390 px width
- **THEN** the card offers "Approve" with the scopes task and project and "Deny", and neither the scope instance nor "Deny always"

#### Scenario: Network access card for a board member who is an admin
- **WHEN** a user with `board-member` and `admin` opens the same request
- **THEN** the card offers the scopes task, project and instance, "Deny" and "Deny always"
