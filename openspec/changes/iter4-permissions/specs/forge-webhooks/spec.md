# Spec Delta

## MODIFIED Requirements

### Requirement: Webhook secret endpoint
"Show secret" and "Copy secret" SHALL fetch the secret on demand from `GET /projects/{key}/webhook-secret`. The endpoint SHALL require `secret:read`, answer `text/plain` with `Cache-Control: no-store`, and write an audit entry with actor, project and plugin, without the secret, per successful fetch.

#### Scenario: Reading the secret is audited
- **WHEN** an admin fetches `/projects/DF/webhook-secret`
- **THEN** the response is the secret as `text/plain` with `Cache-Control: no-store`, and the audit log records the read with actor, `DF` and `forgejo` and without the secret

#### Scenario: Secret endpoint without admin
- **WHEN** a user with only `board-member` requests `/projects/DF/webhook-secret`
- **THEN** the response is `403` and nothing is audited
