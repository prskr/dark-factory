# Spec Delta

## MODIFIED Requirements

### Requirement: Rejected refresh token deletes the grant
When the token endpoint rejects a refresh with `400` and the error `invalid_grant` or `unauthorized_client`, the control plane SHALL delete the grant and report that authorization is needed. Any other refresh failure SHALL keep the grant unchanged for a later attempt.

#### Scenario: Revoked at the server
- **WHEN** a refresh is answered with `400` and `error: invalid_grant`
- **THEN** the grant is deleted and the request fails as needing authorization

#### Scenario: Refresh token already used
- **WHEN** a refresh is answered with `400` and `error: unauthorized_client`, as Forgejo answers a refresh token it already rotated
- **THEN** the grant is deleted and the request fails as needing authorization

#### Scenario: Server error after expiry
- **WHEN** an expired grant's refresh is answered with `503`
- **THEN** the grant is unchanged and the request fails as a refresh error
