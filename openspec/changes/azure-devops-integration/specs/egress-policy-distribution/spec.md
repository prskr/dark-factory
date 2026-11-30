## MODIFIED Requirements

### Requirement: Git routes in the snapshot
Each sandbox entry of the policy snapshot SHALL carry the run's Git route (project repository URL, base, task and WIP branch, commit identity, the current public signing key of the run's persona, forge credential reference). The snapshot SHALL carry the referenced forge credentials once each, as user name and password or as a bearer token. Gateways SHALL keep credentials in memory only and never log them. The snapshot SHALL never carry a private signing key.

#### Scenario: Run with a Git route
- **WHEN** a gateway receives a snapshot while run R of `DF-7` is active
- **THEN** R's entry names upstream `https://git.example.org/peter/dark-factory.git` and task branch `refs/heads/factory/task/DF-7`, and the referenced credential is present in the snapshot

#### Scenario: Credential rotated
- **WHEN** the Kubernetes Secret behind a project's forge credential changes
- **THEN** gateways receive the new value with the next snapshot, within one minute

#### Scenario: Signing key rotated
- **WHEN** a board member rotates the key of the persona of run R
- **THEN** the rotation publishes `egress_policy`, and gateways receive R's Git route with the new public key with the next snapshot, within one minute

#### Scenario: Push during key propagation
- **WHEN** run R pushes a commit signed with the new key before its gateway received the new snapshot
- **THEN** the push is rejected with `df:signature` and detail "signed by another key", and the same push passes once the gateway has the new snapshot

#### Scenario: Run on an Entra route
- **WHEN** run R of project `AZ` is active and `AZ` is served by an `entra` route
- **THEN** R's Git route references the route's Entra credential, and the snapshot carries it as a bearer token

## ADDED Requirements

### Requirement: Entra tokens renewed in the snapshot
While a run uses an Entra credential, the control plane SHALL publish a new snapshot with a renewed token at the latest 10 minutes before the token in the last snapshot expires.

#### Scenario: Long run
- **WHEN** run R of `AZ` lasts 3 hours and each token is valid for 60 minutes
- **THEN** the gateway always holds a token valid for at least 10 more minutes, and R's pushes never fail because of an expired token

#### Scenario: Renewal fails
- **WHEN** Entra refuses the renewal
- **THEN** the gateway keeps the old token until it expires, the control plane logs a warning naming the plugin and Entra's error code, and retries within a minute
