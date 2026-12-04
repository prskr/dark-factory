# Spec Delta

## ADDED Requirements

### Requirement: OAuth access token as forge credential
When a project's forge credential is a connected Forgejo OAuth credential whose issuer is the API URL of the project's Forgejo route, the proxy SHALL send its current access token as the password with the instance's Git user name. For any other route the policy snapshot SHALL carry no credential for that route and SHALL log a warning naming the credential and both URLs, so an operator can diagnose the failed Git request.

#### Scenario: Push with an OAuth credential
- **WHEN** the sandbox of `DF-7` pushes its task branch and the project's forge credential is the connected `forgejo-app`
- **THEN** the upstream request carries Basic authentication with `agent.gitUsername` and the grant's current access token, and the push succeeds

#### Scenario: Token renewed in the snapshot
- **WHEN** the grant's access token is refreshed
- **THEN** the next policy snapshot, at most 60 seconds later, carries the new token

#### Scenario: Credential of another Forgejo instance
- **WHEN** a project on `codeberg.org` has the forge credential `forgejo-app` with issuer `https://git.example.org`
- **THEN** the snapshot has no credential for the project's route, no token of `forgejo-app` is requested, and the control plane log has a warning naming `forgejo-app`, `https://git.example.org` and `https://codeberg.org`

#### Scenario: Credential that needs authorization
- **WHEN** `forgejo-app` needs authorization
- **THEN** the snapshot has no credential for the project's route, the control plane log has a warning naming `forgejo-app`, and a fetch fails with the upstream's authentication error
