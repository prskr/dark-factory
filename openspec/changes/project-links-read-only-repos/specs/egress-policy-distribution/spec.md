# Spec Delta

## ADDED Requirements

### Requirement: Read-only Git routes in the snapshot
Each sandbox entry SHALL carry one read-only Git route per linked project with `read` of the run's project: the linked project's key, repository URL, base branch and fitting forge credential reference, no task and no WIP branch. The snapshot SHALL carry each referenced credential once. A linked project whose repository URL is not allowed for a Git route SHALL get no route, with a warning.

#### Scenario: Run with a linked project
- **WHEN** a gateway receives a snapshot while run R of `DF-7` is active and `DF` links `WEB` with `read`
- **THEN** R's entry has a read-only route for `WEB` with the upstream of `WEB` and its base branch, and the credential of `WEB` is present in the snapshot

#### Scenario: Shared credential
- **WHEN** `DF` and the linked `WEB` use the same forge credential reference
- **THEN** the snapshot carries that credential once

### Requirement: Link changes propagate
Saving changed links of a project SHALL publish `egress_policy`, so that gateways receive the routes of the current links within one second.

#### Scenario: Link removed during a run
- **WHEN** a board member removes the link from `DF` to `WEB` while run R of `DF-7` is active
- **THEN** within one second R's entry has no route for `WEB` and the proxy answers 403 to R's requests to `/git/DF-7/WEB.git`
