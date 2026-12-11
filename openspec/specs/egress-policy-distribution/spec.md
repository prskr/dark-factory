# egress-policy-distribution Specification

## Purpose
Gets the sandbox registry and each run's effective allowlist from the database to every gateway pod within about a second, without giving the gateway database access (`design/egress.md` §6).

## Requirements

### Requirement: PolicyWatch stream
The control plane SHALL serve `PolicyWatch` on its internal port to gateways with instance-CA client certificates. On connect it SHALL send a full snapshot, then a higher-versioned snapshot or update after each change. The snapshot SHALL contain:
- the version;
- the deny rules;
- the sandbox registry: pod IP → run (id, number), task, project, persona;
- each run's effective `http-host` allowlist;
- each run's refused host:port pairs (`network-access` request denied for the run's task).

#### Scenario: Gateway connects
- **WHEN** a gateway pod opens `PolicyWatch`
- **THEN** it receives a snapshot containing every active run that has a pod IP, each with its run id and run number

#### Scenario: Unauthenticated client
- **WHEN** a client without a valid instance certificate calls `PolicyWatch`
- **THEN** the call is rejected

#### Scenario: Refusals in the snapshot
- **WHEN** deny rule `*.datadoghq.com` exists and the request of `DF-7` for `example.com:443` was denied
- **THEN** the snapshot lists `*.datadoghq.com` as deny rule and `example.com:443` as refused for the runs of `DF-7` only

### Requirement: Changes propagate within a second
Allowlist changes, deny rule changes, denied `network-access` requests and run start/end SHALL reach every connected gateway pod via notifications, typically within one second of commit, regardless of which control plane replica the gateway is connected to.

#### Scenario: Entry added on replica A, gateway on replica B
- **WHEN** a board member adds `pypi.org` to project `DF` through replica A
- **THEN** a gateway pod connected to replica B allows `pypi.org` for `DF` runs within one second

#### Scenario: Run ends
- **WHEN** a run's sandbox is gone
- **THEN** its pod IP is removed from the registry in the next update

#### Scenario: Request denied
- **WHEN** a board member denies the `network-access` request of `DF-7` for `example.com:443`
- **THEN** every gateway pod receives a snapshot listing `example.com:443` as refused for `DF-7` within one second

### Requirement: Monotonic versions and resync
Versions SHALL increase monotonically; a gateway receiving a version gap or reconnecting SHALL obtain a full snapshot, and it SHALL keep enforcing its last snapshot while disconnected.

#### Scenario: Control plane restart
- **WHEN** the control plane replica restarts
- **THEN** the gateway keeps its policy, reconnects to any replica and receives a full snapshot

### Requirement: Git routes in the snapshot
Each sandbox entry of the policy snapshot SHALL carry the run's Git route (project repository URL, base, task and WIP branch, commit identity, the current public signing key of the run's persona, forge credential reference). The snapshot SHALL carry the referenced forge credentials once each. Gateways SHALL keep credentials in memory only and never log them. The snapshot SHALL never carry a private signing key.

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

### Requirement: Push policies and exceptions in the snapshot
The policy snapshot SHALL carry each active run's project push policy, including its hidden path globs, and the run's task exceptions, and SHALL be updated within one second after a policy change or an approved exception.

#### Scenario: Exception reaches the gateway
- **WHEN** a `push-check-exception` request of `DF-7` is approved through replica A
- **THEN** a gateway connected to replica B has the exception for `DF-7` within one second

#### Scenario: Hidden path reaches the gateway
- **WHEN** a board member adds `talos/**` as hidden path of project `HL`
- **THEN** every gateway rejects a push of an `HL` task touching `talos/` within one second

### Requirement: Inference routes in the snapshot
Each sandbox entry of the policy snapshot SHALL carry the run's inference route: chosen wire API, upstream URL per offered wire API, credential reference and scheme, and the provider headers rendered for the run. The snapshot SHALL carry the referenced provider credentials once each. Gateways SHALL keep them in memory only and never log them.

#### Scenario: Run with an inference route
- **WHEN** a gateway receives a snapshot while run R of persona "Linus" is active
- **THEN** R's entry names wire API Anthropic Messages, upstream `https://api.anthropic.com`, scheme `claude-subscription`, and the referenced credential is present in the snapshot

#### Scenario: Provider credential rotated
- **WHEN** the Kubernetes Secret behind a model provider's credential changes
- **THEN** gateways receive the new value with the next snapshot, within one minute

#### Scenario: Unresolvable provider credential
- **WHEN** the Secret of a run's model provider cannot be read
- **THEN** the snapshot carries the route without that credential and the other entries are unaffected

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

### Requirement: MCP changes propagate within a second
Editing or deleting a server and changing a project's enabled servers SHALL publish a policy notification, so that every connected gateway pod has the change within about a second, regardless of the control plane replica.

#### Scenario: Project disables a server on replica A, gateway on replica B
- **WHEN** an admin disables `context7` for `DF` through replica A
- **THEN** a gateway pod connected to replica B rejects calls of `DF` runs to `context7__` tools within one second

#### Scenario: MCP credential rotated
- **WHEN** the Kubernetes Secret behind a server's credential changes
- **THEN** gateways receive the new value with the next snapshot, within one minute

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
