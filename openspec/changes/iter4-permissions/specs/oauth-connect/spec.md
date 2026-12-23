# Spec Delta

## MODIFIED Requirements

### Requirement: Board alert for credentials that need authorization
Every authenticated full page SHALL show users with `credential:manage` an alert for credential references that need authorization, with a link to connect again, until they are connected, disconnected or deleted. Other users SHALL NOT see it, because they cannot act on it. Screen readers SHALL announce it as an alert.

#### Scenario: One credential
- **WHEN** `forgejo-app` needs authorization and an admin opens the task list
- **THEN** the page shows "Credential `forgejo-app` needs authorization." with a link "Connect again" to the credential's page

#### Scenario: Several credentials
- **WHEN** three credentials need authorization
- **THEN** the alert says "3 credentials need authorization." with a link "Review" to the credentials list

#### Scenario: Alert gone after connect
- **WHEN** the only credential that needed authorization is connected again
- **THEN** the next page shows no alert

#### Scenario: User who cannot connect
- **WHEN** `forgejo-app` needs authorization and a user with only `board-member` opens the task list
- **THEN** the page has no alert
