# Spec Delta

## MODIFIED Requirements

### Requirement: Call records
The gateway SHALL report one record per `tools/call`, and one per server left out of a `tools/list` (tool `tools/list`), to the control plane: run, server, tool, outcome (`ok`, `tool-error`, `rejected`, `upstream-error`, `timeout`, `too-large`, `cancelled`, `not-authorized`), start time, duration, request and response size. Records SHALL NOT contain arguments, results or headers.

#### Scenario: Tool error
- **WHEN** an upstream returns a result with `isError: true`
- **THEN** the record has outcome `tool-error`

## ADDED Requirements

### Requirement: OAuth access token injection
For an OAuth MCP server the gateway SHALL send the access token from the snapshot as `Authorization: Bearer <token>` on every upstream request, never in the URL, and SHALL redact it from returned content like any other credential.

#### Scenario: Call with OAuth
- **WHEN** a run calls `linear__list_issues` and the snapshot holds an access token for `linear`
- **THEN** the upstream request carries `Authorization: Bearer <token>` and no sandbox header, and the result returned to the harness does not contain the token

### Requirement: Servers that need authorization
When the snapshot marks a server as needing authorization, the gateway SHALL leave its tools out of `tools/list` with a record of outcome `not-authorized`, and SHALL answer its calls at once with `isError: true` and "MCP server `<name>` needs a board member to connect its credential again", outcome `not-authorized`, without contacting the upstream. It SHALL end its open upstream sessions of that server.

#### Scenario: Call after the grant was lost
- **WHEN** a running session calls `linear__list_issues` after the refresh token of `linear-oauth` was rejected
- **THEN** the harness receives `isError: true` with "MCP server `linear` needs a board member to connect its credential again", no request reaches `linear`, and the record has outcome `not-authorized`

#### Scenario: Connected again during the session
- **WHEN** a board member connects `linear-oauth` again while the session from the previous scenario is still running
- **THEN** the session's next call of `linear__list_issues` reaches the upstream with the new access token in a new upstream session

### Requirement: Rejected OAuth token reported
When an upstream answers `401` to a request that carried an OAuth access token, the gateway SHALL report the rejected token to the control plane at most once a minute per gateway pod, server and token, and the call SHALL fail with "upstream refused the credential (401); Dark Factory renews it if it can, call again in a minute", outcome `upstream-error`. The text SHALL NOT promise a renewal, because the gateway does not know whether the grant has a refresh token.

#### Scenario: Token revoked at the authorization server
- **WHEN** `linear` answers a call with `401`, the grant has a refresh token, and the token was obtained at least 60 seconds earlier
- **THEN** the control plane refreshes the grant once, gateways receive the new token within about a second, and the next call succeeds

#### Scenario: Many calls rejected at once
- **WHEN** five calls of one gateway pod get `401` for the same token
- **THEN** the pod reports the token once

#### Scenario: Static credential rejected
- **WHEN** a server with a static credential answers `401`
- **THEN** nothing is reported, as before
