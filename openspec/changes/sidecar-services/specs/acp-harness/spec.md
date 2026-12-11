## ADDED Requirements

### Requirement: Sidecar MCP servers through the runtime relay
For every entry of `AcpHarness.sidecar_mcp_servers`, the runtime SHALL register a stdio MCP server with the entry's name in `session/new` and `session/load`, after `factory` and `ext`: the command `factory-agent mcp-relay` with the entry's URL. This SHALL work for every harness, without an HTTP MCP capability. An empty list SHALL leave the session unchanged.

#### Scenario: Playwright registered
- **WHEN** a run starts with `AcpHarness.sidecar_mcp_servers` = [`playwright`, `http://localhost:8931/mcp`]
- **THEN** `session/new` lists the stdio servers `factory` and `playwright`, and `playwright` runs `factory-agent mcp-relay` with `http://localhost:8931/mcp`

#### Scenario: With the gateway server
- **WHEN** the run also has a gateway MCP endpoint
- **THEN** `session/new` lists `factory`, `ext` and `playwright`, in this order

#### Scenario: Resumed session
- **WHEN** run 2 of `DF-7` resumes the session of run 1 with `session/load` and run 2's `AcpHarness.sidecar_mcp_servers` is [`playwright`, `http://localhost:8931/mcp`]
- **THEN** `session/load` lists `factory` and `playwright` from run 2's `Assign`

#### Scenario: No sidecar MCP servers
- **WHEN** `AcpHarness.sidecar_mcp_servers` is empty and there is no gateway endpoint
- **THEN** `session/new` lists only `factory`

### Requirement: Relay to a sidecar
`factory-agent mcp-relay` SHALL accept a plain `http://` URL only when its host is `localhost`, `127.0.0.1` or `::1`, and SHALL then need no CA. Every other URL SHALL keep the existing rules (HTTPS, instance CA only). For a sidecar it SHALL forward messages unchanged, connect directly without the egress proxy, and answer a request with a JSON-RPC error when the sidecar can't be reached.

#### Scenario: Call to the Playwright sidecar
- **WHEN** the harness calls `browser_navigate` on `playwright`
- **THEN** the relay posts the same JSON-RPC message to `http://localhost:8931/mcp` and writes the sidecar's answer to stdout

#### Scenario: Plain HTTP to another host
- **WHEN** the relay is started with `http://example.com/mcp`
- **THEN** it exits with an error naming the URL and forwards nothing

#### Scenario: Sidecar restarting
- **WHEN** the harness calls a tool while sidecar `playwright` is restarting
- **THEN** the relay answers that request with a JSON-RPC error naming the cause and keeps running
