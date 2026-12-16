## ADDED Requirements

### Requirement: run_script executed by the factory MCP server
`factory-agent mcp` SHALL execute calls of `run_script` itself and SHALL NOT forward them to the runtime. Calls a script makes to factory tools SHALL go over the runtime socket like a harness call, with the script's ID and the call's position in the script attached.

#### Scenario: Script not forwarded
- **WHEN** the harness calls `run_script` with `return 1;`
- **THEN** the harness receives `value: 1` and the control plane receives no `ToolCallRequest` for `run_script`

#### Scenario: Script call carries the script
- **WHEN** a script with ID `S` makes its second call to `report_progress`
- **THEN** the control plane receives a `ToolCallRequest` with a new UUIDv7 `call_id` from the runtime, `script_id` `S` and `script_seq` 2

### Requirement: Runtime refuses turn control for script calls
The runtime SHALL refuse an `McpCallTool` request that carries a script for a tool in `SCRIPT_REFUSED_TOOLS`, with an error result, before it executes the call itself or forwards it to the control plane. It SHALL answer a request whose script ID is not a UUID with an error result. Every tool the runtime answers without forwarding SHALL be either in `SCRIPT_REFUSED_TOOLS` or in an explicit list of tools allowed in scripts.

#### Scenario: Refused before dispatch
- **WHEN** a process in the sandbox sends `McpCallTool` for `complete_task` with a script attached
- **THEN** the runtime answers with an error result and sends no `ToolCallRequest`

#### Scenario: Invalid script ID
- **WHEN** a process in the sandbox sends `McpCallTool` for `report_progress` with script ID `x`
- **THEN** the runtime answers with an error result, keeps the connection open and sends no `ToolCallRequest`

### Requirement: Gateway endpoint for scripts
When a run has a gateway MCP endpoint, the runtime SHALL pass it and the instance CA to `factory-agent mcp`. The server SHALL keep one MCP session with the endpoint for script calls, send no credential, and send the header `Df-Script-Id` with each script call.

#### Scenario: Run with a gateway endpoint
- **WHEN** a run with gateway server `context7` starts and a script calls a `context7` tool
- **THEN** the gateway receives the call from the sandbox's pod IP with `Df-Script-Id` set and no `Authorization` header

#### Scenario: Run without a gateway endpoint
- **WHEN** a run has no gateway MCP endpoint and a script calls `tools.context7["query-docs"]({})`
- **THEN** the call rejects with a `ToolError` saying the run has no external tools, and no request leaves the sandbox
