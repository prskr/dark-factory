# Spec Delta

## MODIFIED Requirements

### Requirement: MCP server registration
Users with `mcp:manage` (admins) SHALL create, edit and delete MCP servers with a name, an upstream URL (MCP Streamable HTTP), an authentication ("Token": a token credential reference and a credential scheme; "OAuth": an OAuth client in the server's own credential reference, scheme always `bearer`) and a "Private network" switch (default off); users with `config:read` SHALL see them. Changes SHALL be audited (`mcp_server.create`, `mcp_server.update`, `mcp_server.delete`).

#### Scenario: Register Context7
- **WHEN** an admin creates server `context7` with URL `https://mcp.context7.com/mcp`, "Token", credential reference `context7-key` and scheme `header` with name `CONTEXT7_API_KEY`
- **THEN** the server is stored with "Private network" off, and an audit entry `mcp_server.create` names it

#### Scenario: Register an internal server
- **WHEN** an admin creates server `wiki` with URL `https://mcp.wiki.corp.internal/mcp` and switches "Private network" on
- **THEN** the server is stored, and the gateway connects to it although its name resolves to a private address

#### Scenario: Board member without admin
- **WHEN** a signed-in board member without the `admin` role opens the MCP servers page and then posts its form directly
- **THEN** the page lists the servers without an action to create, edit or delete one, and the post is refused with 403 "Your account lacks the permission `mcp:manage`."

#### Scenario: Register an OAuth server
- **WHEN** an admin creates server `linear` with URL `https://mcp.linear.app/mcp` and "OAuth"
- **THEN** the server is stored with scheme `bearer` and its credential reference `linear-oauth`, and the header and query fields are not shown

### Requirement: Enablement per project
Users with `mcp:manage` (admins) SHALL enable and disable MCP servers per project on the project settings page ("MCP servers" tab, read-only for other users). No server SHALL be enabled for a project by default. Changes SHALL be audited (`project.mcp_servers_update`).

#### Scenario: Board member without admin opens the project settings
- **WHEN** a board member without the `admin` role opens the "MCP servers" tab of project `DF` and then posts its content directly
- **THEN** the tab shows the servers with disabled checkboxes and no "Save MCP servers" button, and the post is refused with 403

#### Scenario: Project tab
- **WHEN** an admin opens the "MCP servers" tab of project `DF` (after "Integrations")
- **THEN** the tab lists every registered server with a checkbox, its URL and, where on, the badge "Private network", has its own "Save MCP servers" button, and the page shows no "Save project" button on this tab

#### Scenario: Project tab without servers
- **WHEN** an admin opens the "MCP servers" tab while no server is registered
- **THEN** the tab shows "No MCP servers registered" and a link "Open MCP servers" to the MCP servers page

#### Scenario: Enable for a project
- **WHEN** an admin enables `context7` for project `DF`
- **THEN** the next run of `DF` lists the tools of `context7` with the prefix `context7__`
