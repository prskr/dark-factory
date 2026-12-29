# Spec Delta

## MODIFIED Requirements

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

## ADDED Requirements

### Requirement: Job tools executed by the runtime
The runtime SHALL execute `run_job` and `cancel_job` itself and SHALL NOT send a `ToolCallRequest` for them. The control plane SHALL answer a forwarded call of either tool with an error result and execute nothing.

#### Scenario: run_job stays in the sandbox
- **WHEN** the harness calls `run_job`
- **THEN** the job starts and the control plane receives no `ToolCallRequest` for the call

#### Scenario: Forwarded by an old runtime
- **WHEN** the control plane receives a `ToolCallRequest` for `run_job`
- **THEN** the result has `is_error: true` and says that the runtime executes the tool
