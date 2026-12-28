# Spec Delta

## ADDED Requirements

### Requirement: Roles from the token
Roles SHALL be read from the configured claim (default `roles`, a flat list) at every login and token refresh, never stored as truth. What a role permits SHALL come from the instance configuration (`permissions`), not from the token or the database.

#### Scenario: Role removed at the provider
- **WHEN** a user's only role is removed at the provider and their token is refreshed
- **THEN** subsequent requests respond 403

#### Scenario: Role added at the provider
- **WHEN** a user with `board-member` gets `admin` in addition and their token is refreshed
- **THEN** the personas page they open next offers "New persona", without a new login

#### Scenario: Live stream of a removed role
- **WHEN** a user has a task open, their only role is removed and the token is due for refresh
- **THEN** the live stream ends and the reconnect answers 403

## REMOVED Requirements

### Requirement: Board-member role required
**Reason**: Access is decided by permissions, not by the role `board-member`; `controller` and `admin` work without it.
**Migration**: "Roles from the token" keeps the claim and the refresh. The spec `permissions` holds the check, the default roles and the refusal page. Give the role `admin` to every user who manages the instance configuration.
