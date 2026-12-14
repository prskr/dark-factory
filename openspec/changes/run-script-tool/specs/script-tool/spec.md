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
A script SHALL call factory tools as `tools.factory.<tool>(args)` and gateway tools as `tools.<server>.<tool>(args)`, each returning a promise. A call SHALL resolve to the tool's structured content if present, otherwise to its text blocks joined with newlines. A result with `isError` SHALL reject with a `ToolError` naming the tool and its text. A tool not offered to the run SHALL reject without a call.

#### Scenario: Factory and gateway tools in one script
- **WHEN** a script awaits `tools.factory.read_ci_status({})` and `tools.context7["resolve-library-id"]({ libraryName: "tokio" })`
- **THEN** the control plane receives one `ToolCallRequest` for `read_ci_status`, the gateway one `tools/call` for `context7__resolve-library-id`, and the script gets both results

#### Scenario: Concurrent calls
- **WHEN** a script awaits `Promise.all` over three gateway calls that each take 2 s
- **THEN** the script ends after about 2 s, not 6 s

#### Scenario: Tool error caught
- **WHEN** a script catches the `ToolError` of a gateway call that returns `isError: true` and returns `"handled"`
- **THEN** the result has `status: "ok"`, `value: "handled"` and the call has `ok: false` in `calls`

#### Scenario: Unknown tool
- **WHEN** a script calls `tools.nosuch.thing({})`
- **THEN** the call rejects with a `ToolError` and neither the control plane nor the gateway receives a call

### Requirement: Tools that pause or end the turn are refused
A script SHALL NOT call `complete_task`, `ask_question`, `request_approval` or `run_script`. The call SHALL reject with a `ToolError` saying the tool is not available in scripts, without reaching the control plane, and these tools SHALL NOT appear in `tools.factory` or in search hits.

#### Scenario: complete_task from a script
- **WHEN** a script calls `tools.factory.complete_task({ summary: "done" })`
- **THEN** the call rejects with a `ToolError`, the control plane receives no request and the task is not completed

#### Scenario: Not offered
- **WHEN** a script returns `Object.keys(tools.factory)`
- **THEN** the list contains `report_progress` and none of the refused tools

### Requirement: Tool search in scripts
`tools.search(query)` SHALL return up to 20 tools the script may call whose name or description contains a word of the query, case-insensitive, as objects with `name`, `server`, `tool` and `description`. When the gateway offers `search_tools`, gateway hits SHALL come from it.

#### Scenario: Search across servers
- **WHEN** a run has gateway server `context7` and a script calls `tools.search("library docs")`
- **THEN** the hits include `context7__query-docs` with `server: "context7"` and `tool: "query-docs"`

### Requirement: Script result
A result SHALL carry `script_id`, `status`, `logs` (lines of `console.log`, `info`, `warn`, `error` with their level) and `calls` (per call: position, tool, success, duration, no arguments or results), as structured content and as one JSON text block. On success it SHALL carry `value`; on failure `isError: true` and `error` with `kind` and `message`.

#### Scenario: Logs and trace
- **WHEN** a script logs `"start"`, calls `report_progress` once and returns `1`
- **THEN** the result has `value: 1`, one log line `{ "level": "log", "text": "start" }` and one call `factory.report_progress` with `ok: true`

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
- **WHEN** the harness cancels a running `run_script` call
- **THEN** the program stops, pending gateway requests are closed and the result has `error.kind: "cancelled"`

### Requirement: Script limits
A script SHALL be stopped with `error.kind: "limit"` when it runs longer than 300 s (`time`), uses more than 64 MiB heap or 1 MiB stack (`memory`), starts a 51st call (`calls`), or returns more than 64 KiB of JSON (`value_size`). A program over 64 KiB SHALL be refused unrun (`source_size`). At most 4 calls SHALL be in progress per script; further calls SHALL wait.

#### Scenario: Busy loop
- **WHEN** a script runs `while (true) {}`
- **THEN** it is stopped after 300 s with `error.limit: "time"`

#### Scenario: Memory
- **WHEN** a script appends 1 MiB strings to an array in a loop
- **THEN** it is stopped with `error.limit: "memory"` and the factory MCP server keeps serving calls

#### Scenario: Too many calls
- **WHEN** a script calls `report_progress` in a loop 60 times
- **THEN** the control plane receives 50 calls and the result has `error.limit: "calls"`

#### Scenario: Concurrency
- **WHEN** a script starts 10 gateway calls with `Promise.all`
- **THEN** at most 4 are in progress at the gateway at any time and all 10 complete

#### Scenario: Large value
- **WHEN** a script returns a string of 100 KiB
- **THEN** the result has `error.limit: "value_size"`

#### Scenario: Log limit
- **WHEN** a script logs 300 lines and returns `1`
- **THEN** the result has `value: 1`, 200 log lines and `logs_truncated: true`
