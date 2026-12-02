# Spec Delta

## MODIFIED Requirements

### Requirement: MCP server registration
Users with the roles `board-member` and `admin` (admins) SHALL list, create, edit and delete MCP servers with a name, an upstream URL (MCP Streamable HTTP), a credential reference (a token, or an MCP server OAuth credential reference issued for the server's URL), a credential scheme (always `bearer` for an MCP server OAuth credential reference) and a "Private network" switch (default off). Changes SHALL be audited (`mcp_server.create`, `mcp_server.update`, `mcp_server.delete`).

#### Scenario: Register Context7
- **WHEN** an admin creates server `context7` with URL `https://mcp.context7.com/mcp`, credential reference `context7-key` and scheme `header` with name `CONTEXT7_API_KEY`
- **THEN** the server is stored with "Private network" off, and an audit entry `mcp_server.create` names it

#### Scenario: Register an internal server
- **WHEN** an admin creates server `wiki` with URL `https://mcp.wiki.corp.internal/mcp` and switches "Private network" on
- **THEN** the server is stored, and the gateway connects to it although its name resolves to a private address

#### Scenario: Board member without admin
- **WHEN** a signed-in board member without the `admin` role opens the MCP servers page or posts its form
- **THEN** the request is refused with 403 "Your account lacks the role `admin`."

#### Scenario: Register an OAuth server
- **WHEN** an admin creates server `linear` with URL `https://mcp.linear.app/mcp` and chooses the credential `linear-oauth`
- **THEN** the form fixes the scheme to "Bearer", hides the header and query fields, and the server is stored with scheme `bearer`

### Requirement: Call records in the run view
The control plane SHALL store the call records the gateway reports with their run and show them in the run view: time, server, tool (`tools/list` for a failed list), outcome, duration, request and response size. Arguments and results SHALL NOT be stored. Records SHALL be deleted with their run.

#### Scenario: Server missing from the tool list
- **WHEN** `wiki` timed out while the run listed its tools
- **THEN** the run view shows a `wiki` record with tool `tools/list` and outcome `timeout`

#### Scenario: Run with two calls
- **WHEN** a run called `context7__resolve-library-id` once successfully and `wiki__search` once while `wiki` was disabled
- **THEN** the run's entry in the run view has a section "Tool calls (MCP)" with the count 2, listing both oldest first, each with its tool name, an outcome badge (`ok`, then `rejected`), time, duration and request and response size

#### Scenario: Run without calls
- **WHEN** a run has no call records
- **THEN** its entry in the run view has no "Tool calls (MCP)" section

#### Scenario: Server not connected during a run
- **WHEN** a run listed its tools while the credential of `linear` needed authorization
- **THEN** the run view shows a `linear` record with tool `tools/list` and the outcome badge `not-authorized`

## ADDED Requirements

### Requirement: Connection state of OAuth servers
The MCP server list and the server form SHALL show, for a server with an MCP server OAuth credential reference, the credential's connection state ("Connected", "Not connected", "Authorization needed") with a link to the credential's page.

#### Scenario: Authorization needed
- **WHEN** the refresh token of `linear-oauth` was rejected
- **THEN** the MCP servers page shows `linear` with "Authorization needed" in the failed tone and a link "Connect again" to `linear-oauth`

### Requirement: URL of an OAuth server
The URL of a server with an MCP server OAuth credential reference SHALL keep the credential's resource: a URL whose canonical form differs SHALL be refused at the field. Query parameters MAY change.

#### Scenario: New host
- **WHEN** an admin changes the URL of `linear` to `https://mcp2.linear.app/mcp`
- **THEN** the form shows "The credential linear-oauth was issued for https://mcp.linear.app/mcp." at the URL field and nothing is stored

#### Scenario: Query parameter added
- **WHEN** an admin adds `?team=core` to the URL of `linear`
- **THEN** the server is saved and keeps its credential
