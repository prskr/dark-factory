# factory-mcp-server Specification

## Purpose

Exposes the factory tools to the harness as a standard stdio MCP server named `factory`, without any network listener in the sandbox, forwarding calls to the control plane (ADR-0027).

## Requirements

### Requirement: Stdio entry point bridged over a Unix socket
`factory-agent mcp` SHALL speak MCP over stdio to the harness and relay to the parent runtime through a Unix socket under `/run/factory`. The runtime SHALL open no TCP listener.

#### Scenario: Harness starts the server
- **WHEN** the harness launches `/opt/factory/factory-agent mcp`
- **THEN** MCP `initialize` succeeds and the runtime has no listening TCP socket

### Requirement: Tool list from Assign
`tools/list` SHALL return exactly `Assign.tools` with names, titles, descriptions, input/output schemas and annotations, answered locally.

#### Scenario: Four tools
- **WHEN** the harness lists tools
- **THEN** it sees `update_pull_request`, `comment_on_issue`, `report_progress` and `complete_task`

### Requirement: Calls forwarded with idempotency key
Each `tools/call` except those of the job tools (requirement "Job tools executed by the runtime") SHALL become a `ToolCallRequest` with a new UUIDv7 `call_id`; the `ToolCallResult` SHALL be returned to the harness as the MCP result (content, structured content, `isError`). Text and image content blocks SHALL both be passed on, images as MCP image content with their MIME type.

#### Scenario: Error result
- **WHEN** the control plane answers with `is_error: true` and text "this task has no linked issue"
- **THEN** the harness receives an MCP result with `isError: true` and that text

#### Scenario: Call during a reconnect
- **WHEN** the stream drops while a call is pending
- **THEN** the call is re-sent with the same `call_id` after reconnecting and the harness receives one result

#### Scenario: Image result
- **WHEN** the control plane answers `read_artifact` with a text block and a PNG image block
- **THEN** the harness receives an MCP result with a text content item and an image content item of type `image/png`

### Requirement: Artifact files read by the runtime
For `write_artifact` with `path`, the runtime SHALL read the file itself and send its bytes as the request's attachment, without `path`. The path SHALL be absolute, SHALL resolve beneath the workspace, `/tmp` or a mounted `/var/factory/shared` without passing through any symlink, and SHALL name a regular file of at most 8 MiB, checked before and during the read. Otherwise the call SHALL fail locally with an error result and nothing SHALL be sent.

#### Scenario: Screenshot in /tmp
- **WHEN** the harness calls `write_artifact` with `path: "/tmp/login.png"`, a regular file
- **THEN** the control plane receives the request with the file's bytes as attachment and no `path`

#### Scenario: Symlinked directory
- **WHEN** `path` is `/data/repo/certs/client.key` and `/data/repo/certs` is a symlink to the runtime's certificate directory
- **THEN** the call fails with an error that the path passes through a symlink, and nothing is read

#### Scenario: Outside the allowed roots
- **WHEN** `path` is `/etc/passwd`
- **THEN** the call fails with an error naming the allowed roots

#### Scenario: Directory
- **WHEN** `path` names a directory in the workspace
- **THEN** the call fails with an error that the path is not a regular file

#### Scenario: Screenshot in the shared directory
- **WHEN** the harness calls `write_artifact` with `path: "/var/factory/shared/login.png"`, a regular file written by a sidecar
- **THEN** the control plane receives the request with the file's bytes as attachment and no `path`

#### Scenario: File grows during the read
- **WHEN** `/var/factory/shared/trace.zip` has 8 MiB at the size check and a sidecar appends to it while the runtime reads it
- **THEN** the call fails with an error naming the 8 MiB limit, and nothing is sent

### Requirement: Early type check in the runtime
Before sending a `write_artifact` call, the runtime SHALL check the content against the artifact types and return an error result for unsupported content without sending it. The control plane's own check SHALL stay authoritative.

#### Scenario: PDF from a file
- **WHEN** the harness calls `write_artifact` with `path` naming a PDF
- **THEN** the call fails locally with an unsupported-type error naming the allowed types

### Requirement: Job tools executed by the runtime
The runtime SHALL execute `run_job` and `cancel_job` itself and SHALL NOT send a `ToolCallRequest` for them. The control plane SHALL answer a forwarded call of either tool with an error result and execute nothing.

#### Scenario: run_job stays in the sandbox
- **WHEN** the harness calls `run_job`
- **THEN** the job starts and the control plane receives no `ToolCallRequest` for the call

#### Scenario: Forwarded by an old runtime
- **WHEN** the control plane receives a `ToolCallRequest` for `run_job`
- **THEN** the result has `is_error: true` and says that the runtime executes the tool
