## ADDED Requirements

### Requirement: run_script runs JavaScript in the sandbox
The factory MCP server SHALL offer `run_script`, which takes `script`, a JavaScript program run as the body of an async function, and returns the JSON value the program returns. It SHALL run in every sandbox without any program of the project image, inside the harness's Landlock domain, never in the runtime. Each call SHALL start with no state left by an earlier one.

#### Scenario: Image without interpreters
- **WHEN** a run in an image without `node`, `python3` and `jq` calls `run_script` with `return [1, 2, 3].map(x => x * 2);`
- **THEN** the result has `status: "ok"` and `value: [2, 4, 6]`

#### Scenario: No state between scripts
- **WHEN** a script sets `globalThis.seen = 1` and a second script returns `typeof globalThis.seen`
- **THEN** the second result has `value: "undefined"`

#### Scenario: No value
- **WHEN** a script ends without `return`
- **THEN** the result has `status: "ok"` and `value: null`

#### Scenario: No file access from JavaScript
- **WHEN** a script calls `require("fs")` or `import("os")`
- **THEN** the result has `status: "error"` and `error.kind` `exception` or `compile`, and no file was read

### Requirement: Tool calls from scripts
A script SHALL call factory tools as `tools.factory.<tool>(args)` and gateway tools as `tools.<server>.<tool>(args)`, each returning a promise. A call SHALL resolve to the tool's structured content if present, otherwise to its text blocks joined with newlines. A result with `isError` SHALL reject with a `ToolError` naming the tool and its text.

#### Scenario: Factory and gateway tools in one script
- **WHEN** a script awaits `tools.factory.read_ci_status({})` and `tools.context7["resolve-library-id"]({ libraryName: "tokio" })`
- **THEN** the control plane receives one `ToolCallRequest` for `read_ci_status`, the gateway one `tools/call` for `context7__resolve-library-id`, and the script gets both results

#### Scenario: Concurrent calls
- **WHEN** a script awaits `Promise.all` over three gateway calls that each take 2 s
- **THEN** the script ends after about 2 s, not 6 s

#### Scenario: Tool error caught
- **WHEN** a script catches the `ToolError` of a gateway call that returns `isError: true` and returns `"handled"`
- **THEN** the result has `status: "ok"`, `value: "handled"` and the call has `outcome: "error"` in `calls`

### Requirement: Unknown tools in scripts
A factory tool not in the run's `Assign.tools` SHALL reject without a call. A gateway tool SHALL be sent to the gateway by name, without a check in the sandbox; the gateway's refusal SHALL reject with a `ToolError`. Scripts SHALL offer no tool search of their own.

#### Scenario: Unknown factory tool
- **WHEN** a script calls `tools.factory.nosuch({})`
- **THEN** the call rejects with a `ToolError` and the control plane receives no call

#### Scenario: Gateway tool the run may not use
- **WHEN** a script calls `tools.nosuch.thing({})`
- **THEN** the gateway refuses the `tools/call` for `nosuch__thing` as it would for the harness, and the call rejects with a `ToolError` carrying the gateway's message

### Requirement: Tools that pause or end the turn are refused
A script SHALL NOT call `complete_task`, `ask_question`, `request_approval` or `run_script`. The call SHALL reject with a `ToolError` saying the tool is not available in scripts, without reaching the control plane, and these tools SHALL NOT appear in `tools.factory`.

#### Scenario: complete_task from a script
- **WHEN** a script calls `tools.factory.complete_task({ summary: "done" })`
- **THEN** the call rejects with a `ToolError`, the control plane receives no request and the task is not completed

#### Scenario: Not offered
- **WHEN** a script returns `Object.keys(tools.factory)`
- **THEN** the list contains `report_progress` and none of the refused tools

### Requirement: Script result
A result SHALL carry `script_id`, `status`, `logs` (lines of `console.log`, `info`, `warn`, `error` with their level), `logs_truncated` and `calls` (per call: position, tool, `outcome`, duration, no arguments or results), as structured content and as one JSON text block. On success the result SHALL carry `value`; on failure `isError: true` and `error` with `kind` and `message`.

#### Scenario: Logs and trace
- **WHEN** a script logs `"start"`, calls `report_progress` once and returns `1`
- **THEN** the result has `value: 1`, one log line `{ "level": "log", "text": "start" }`, `logs_truncated: false` and one call `factory.report_progress` with `outcome: "ok"`

### Requirement: Call outcomes in the trace
A call's `outcome` SHALL be `ok` for a successful result, `error` for an error result or a refusal, and `pending` for a call that started but had no result when the script ended. A `pending` call may still take effect.

#### Scenario: Call in flight when the script fails
- **WHEN** a script starts `comment_on_issue` without awaiting it and then throws
- **THEN** the result has `error.kind: "exception"` and the call `factory.comment_on_issue` has `outcome: "pending"`

### Requirement: Structured script errors
`error.kind` SHALL be `compile` for a syntax error (with line and column), `exception` for an uncaught exception other than a `ToolError` or a value that can't become JSON, `tool` for an uncaught `ToolError` (with the tool), `limit` for a reached limit (with `limit`), and `cancelled` when the harness cancelled the call. `logs` and `calls` up to the failure SHALL be kept.

#### Scenario: Syntax error
- **WHEN** the script is `return (1 +;`
- **THEN** the result has `isError: true`, `error.kind: "compile"` and a line and column

#### Scenario: Uncaught tool error
- **WHEN** a script awaits a gateway call that returns `isError: true` without catching it
- **THEN** the result has `error.kind: "tool"` and the tool's name

#### Scenario: Cyclic value
- **WHEN** a script returns an object that refers to itself
- **THEN** the result has `error.kind: "exception"`

#### Scenario: Cancelled by the harness
- **WHEN** the harness cancels a running `run_script` call while a gateway call of it is in progress
- **THEN** the program stops, the gateway request is closed, the call has `outcome: "pending"` and the result has `error.kind: "cancelled"`

### Requirement: Script limits
A script SHALL be stopped with `error.kind: "limit"` when it runs longer than 300 s (`time`), also while it awaits a call, when it starts a 51st call (`calls`), or when it returns more than 64 KiB of JSON (`value_size`). A program over 64 KiB SHALL be refused unrun (`source_size`). At most 3 calls SHALL be in progress per script; further calls SHALL wait.

#### Scenario: Busy loop
- **WHEN** a script runs `while (true) {}`
- **THEN** it is stopped after 300 s with `error.limit: "time"`

#### Scenario: Waiting on a slow call
- **WHEN** a script awaits gateway calls in a row that each take 120 s
- **THEN** it is stopped after 300 s with `error.limit: "time"` and the call in progress has `outcome: "pending"`

#### Scenario: Too many calls
- **WHEN** a script calls `report_progress` in a loop 60 times
- **THEN** the control plane receives 50 calls and the result has `error.limit: "calls"`

#### Scenario: Concurrency
- **WHEN** a script starts 10 gateway calls with `Promise.all`
- **THEN** at most 3 are in progress at the gateway at any time and all 10 complete

#### Scenario: Large value
- **WHEN** a script returns a string of 100 KiB
- **THEN** the result has `error.limit: "value_size"`

#### Scenario: Log limit
- **WHEN** a script logs 300 lines and returns `1`
- **THEN** the result has `value: 1`, 200 log lines and `logs_truncated: true`

### Requirement: Memory and stack limits
A script SHALL be stopped with `error.kind: "limit"` and `error.limit: "memory"` when it allocates more than 64 MiB heap, also if it catches the out-of-memory error. The stack SHALL be limited to 1 MiB; an overflow SHALL be a `RangeError` the script may catch. Neither SHALL stop the factory MCP server.

#### Scenario: Memory
- **WHEN** a script appends 1 MiB strings to an array in a loop
- **THEN** it is stopped with `error.limit: "memory"` and the factory MCP server keeps serving calls

#### Scenario: Memory error caught
- **WHEN** a script runs `try { grow() } catch {} return 1;` where `grow` allocates without bound
- **THEN** the result has `error.limit: "memory"`, not `value: 1`

#### Scenario: Deep recursion
- **WHEN** a script recurses without end and does not catch the error
- **THEN** the result has `error.kind: "exception"` with a `RangeError` and the factory MCP server keeps serving calls
