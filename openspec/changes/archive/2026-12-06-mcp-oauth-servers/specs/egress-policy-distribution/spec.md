# Spec Delta

## MODIFIED Requirements

### Requirement: MCP servers in the snapshot
The policy snapshot SHALL carry every MCP server enabled for at least one active run once (id, name, upstream URL, credential reference and scheme, "Private network" switch, a configuration version, whether it needs authorization), and each sandbox entry SHALL list the ids of the servers enabled for its run's project. The snapshot SHALL carry the referenced credentials once each. Gateways SHALL keep them in memory only and never log them.

#### Scenario: Run with an MCP server
- **WHEN** a gateway receives a snapshot while run R of project `DF` is active and `DF` has `context7` enabled
- **THEN** the snapshot carries `context7` with its URL, scheme, switch and credential, and R's entry lists `context7`

#### Scenario: Server not enabled for any active run
- **WHEN** server `billing` is registered but no project with an active run enables it
- **THEN** the snapshot carries neither `billing` nor its credential

#### Scenario: Unresolvable MCP credential
- **WHEN** the Secret of a server's credential cannot be read
- **THEN** the snapshot carries the server without that credential and the other entries are unaffected

#### Scenario: OAuth server
- **WHEN** an active run's project enables server `linear`, whose credential `linear-oauth` is connected
- **THEN** the snapshot carries the current access token of `linear-oauth` as its credential, valid for at least the renewal margin whenever a refresh succeeds

#### Scenario: OAuth server not connected
- **WHEN** an active run's project enables server `linear`, whose credential `linear-oauth` is not connected or needs authorization
- **THEN** the snapshot carries `linear` without credential and marked as needing authorization

#### Scenario: Resource differs from the server URL
- **WHEN** the resource of `linear-oauth` differs from the canonical URL of a server that uses it (for example after a direct database edit)
- **THEN** the snapshot carries that server without credential, not marked, and logs a warning naming both URLs

#### Scenario: Authorization server briefly down
- **WHEN** the refresh of `linear`'s due grant fails with `503`
- **THEN** the snapshot carries the stored token while it has not expired, and `linear` is not marked as needing authorization

## ADDED Requirements

### Requirement: Refreshed OAuth token propagates within a second
After a gateway reports a rejected OAuth token, the control plane SHALL refresh the grant (once across replicas, and not when the rejected token is less than 60 seconds old) and publish a policy notification, so every connected gateway pod has the new token within about a second. Connecting or disconnecting an MCP server OAuth credential reference that a server uses SHALL publish a policy notification as well.

#### Scenario: Rejection reported to replica A, gateway on replica B
- **WHEN** a gateway pod connected to replica A reports `linear`'s token as rejected and the refresh succeeds
- **THEN** a gateway pod connected to replica B sends the new token within one second

#### Scenario: Rejection of an outdated token
- **WHEN** a gateway reports a token that the grant no longer holds
- **THEN** no refresh is made and gateways keep the current token

#### Scenario: Report for a server that is not OAuth
- **WHEN** a gateway reports a rejected token for a server with a static credential
- **THEN** the control plane ignores it and logs a warning without the token

#### Scenario: Upstream rejects every token
- **WHEN** a gateway reports the token of `linear-oauth` as rejected 20 seconds after it was obtained
- **THEN** no refresh is made, a warning names `linear-oauth`, and the next report of that token after it is 60 seconds old refreshes it
