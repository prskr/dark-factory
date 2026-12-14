# Tasks

Every task writes its tests first and names each test after the behavior it checks; the spec scenario a test covers is cited in its doc comment. Container-backed tests (`df_test_postgres`) need a container socket; see `AGENTS.md`.

## 1. Verify first

- [ ] 1.1 Add `rquickjs` (features `futures`, `macro` only if used; no `loader`, no bundled `std`/`os` modules) as a workspace dependency of `factory-agent`, update `docs/architecture.md`, repin crates for Bazel (skill `rust`). Build `factory-agent` with plain `cargo` (release) and with `bazel --bazelrc=.bazelrc.agents build --config=linux-amd64-musl -c opt //crates/factory-agent`; confirm the musl binary is static (`file`). Update the numbers in design "Build measurement" if they differ by more than 10 %. Run `cargo deny check` (license of QuickJS: MIT).
- [ ] 1.2 Verify the MCP tool timeouts of the supported harnesses (Claude Code `MCP_TOOL_TIMEOUT`, OpenCode `timeout` per MCP server): their default, and how `setup_session` (`crates/factory-agent/src/harness.rs`) sets them for the `factory` server. If a harness can't be given more than 300 s, lower the time limit of design D7 and of spec `script-tool` "Script limits" to fit, and remove "(unverified)" from design D7.
- [ ] 1.3 Verify how `rmcp` exposes `notifications/cancelled` to a tool handler (cancellation token in the request context) and remove "(unverified)" from design D12, or adjust D12.

## 2. Contract

- [ ] 2.1 Add `script_id` and `script_seq` to `ToolCallRequest` (`contract/proto/darkfactory/agent/v1/agent.proto`) and `script_id` to `McpCallRecord` (`contract/proto/darkfactory/gateway/v1/gateway.proto`) with the comments of design D5. Assign the next free numbers (check `reserved`), replace `<n1>`, `<n2>`, `<n3>` in `design.md`. Verify with `cargo build -p df-proto`.
- [ ] 2.2 Add `run_script` to `contract/mcp/factory-tools.v2.json` (input `script`, string, required) with a description that says when to use it (several calls, or a large result of which only a part is needed), names the API (`tools.factory`, `tools.<server>`, `tools.search`, `console.log`, `return`) and the limits. Verify with the tool schema tests (`cargo test -p df-agent-channel tool_`).
- [ ] 2.3 Add `SCRIPT_REFUSED_TOOLS` (`complete_task`, `ask_question`, `request_approval`, `run_script`) to `df-sandbox-contract` with a doc comment that says which tools belong in it (design D9). If `run-job-tool` is merged by then, add `run_job`.

## 3. Core, database and control plane

- [ ] 3.1 Write failing tests, then reserve `factory` and `search` in `df_core::mcp::validate_name` (or a separate error `McpError::ReservedName` with the form text of spec `mcp-servers` "Reserved name"). Verify with `cargo test -p df-core mcp` and the form test in `df-web`.
- [ ] 3.2 Write failing tests, then add the forward migration for the nullable column `mcp_calls.script_id` (`uuid`), store it in `crates/df-db/src/mcp_servers/calls.rs` and `crates/df-gateway-control/src/mcp_calls.rs`, load it in `crates/df-db/src/task_views.rs` and show "via script <first 8 characters>" in the run view (`crates/df-web/src/task_pages/view.rs`). Tests for `mcp-servers` "Call made by a script" and the unchanged scenarios. Regenerate `.sqlx/`. Verify with `cargo test -p df-db mcp`, `cargo test -p df-gateway-control mcp_calls` and `cargo test -p df-web view`.
- [ ] 3.3 Write failing tests, then in `crates/df-agent-channel/src/tools.rs` refuse, before claiming the `call_id`: `run_script` (tool error "`run_script` runs in the sandbox"), and any tool in `SCRIPT_REFUSED_TOOLS` when `script_id` is set. Write `script_id` and `script_seq` into the details of `tool_call.execute`. Add the test that every handler outcome with `end_run_after_turn` or `await_input_after_turn` belongs to a refused tool. Tests for `factory-tools` "run_script in the tool set", "Turn control refused for script calls" and "Script calls audited with their script". Verify with `cargo test -p df-agent-channel tools`.
- [ ] 3.4 Write failing tests, then list `run_script` for task and chat runs in `tool_descriptors_for` (`crates/df-agent-channel/src/assign.rs`). Test for "Listed for tasks and chats". Verify with `cargo test -p df-agent-channel assign`.

## 4. Gateway

- [ ] 4.1 Write failing tests, then read `Df-Script-Id` in `crates/df-gateway/src/mcp/` (UUID only, else empty), put it into the call record (`record.rs`, `report.rs`) and never send it upstream. Tests for `mcp-endpoint` "Call from a script" and "Invalid script header". Verify with `cargo test -p df-gateway mcp`.

## 5. Sandbox (`factory-agent`)

- [ ] 5.1 Move the HTTP/TLS client of `crates/factory-agent/src/mcp_relay.rs` (connector with the instance CA, timeouts) into a shared module without behavior change; the relay tests stay green. Verify with `cargo test -p factory-agent mcp_relay`.
- [ ] 5.2 Write failing tests, then pass `--ext-url` and `--ca` to `factory-agent mcp` in `setup_session` (`crates/factory-agent/src/harness.rs`) when the run has a gateway endpoint, and add a gateway MCP client session (`initialize`, `Mcp-Session-Id`, `tools/list`, `tools/call`, `Df-Script-Id`) used by scripts. Tests for `factory-mcp-server` "Gateway endpoint for scripts" with a fake gateway. Verify with `cargo test -p factory-agent mcp`.
- [ ] 5.3 Write failing tests, then add the optional `script: { id, seq }` to `RuntimeRequest::McpCallTool` (`crates/factory-agent/src/runtime_socket.rs`) and copy it into `ToolCallRequest` in `crates/factory-agent/src/runtime_handler.rs`; the runtime still creates the `call_id`. Test for "Script call carries the script". Verify with `cargo test -p factory-agent runtime`.
- [ ] 5.4 Write failing tests, then add the engine module `crates/factory-agent/src/script/engine.rs` (design D2): fresh `AsyncRuntime`/`AsyncContext` per script, memory and stack limit, interrupt handler on deadline and cancellation, program wrapped as an async function body, JSON conversion of the value. Tests for `script-tool` "run_script runs JavaScript in the sandbox" and "Structured script errors" (compile, exception, cyclic value) and the limit scenarios "Busy loop" (with a short test deadline), "Memory", "Large value". Verify with `cargo test -p factory-agent script`.
- [ ] 5.5 Write failing tests, then add the `tools` object (design D3, D8, D9): `tools.factory`, `tools.<server>`, `tools.search`, refused tools, result mapping (structured content or joined text, `ToolError` on `isError`), call trace, the call limit and 4 calls in progress, `console.*` with the log limit and `tracing` (target `factory_agent::script`). Tests for "Tool calls from scripts", "Tools that pause or end the turn are refused", "Tool search in scripts", "Script result", "Too many calls", "Concurrency", "Log limit", with fake runtime socket and fake gateway. Verify with `cargo test -p factory-agent script`.
- [ ] 5.6 Write failing tests, then serve `run_script` in `crates/factory-agent/src/mcp.rs` without forwarding it, with the result contract of design D6 and cancellation (design D12). Tests for "run_script executed by the factory MCP server" and "Cancelled by the harness". Verify with `cargo test -p factory-agent mcp`.

## 6. Docs and end-to-end

- [ ] 6.1 Write `docs/content/using/scripts.md` (when to use a script, API, limits, errors, refused tools, attribution in the run view) and add `run_script` to the tool paths in `docs/content/architecture/agent-runs.md`.
- [ ] 6.2 Add one e2e test (skill `e2e`): a run calls `run_script` that calls `report_progress` and a gateway tool; the run view shows the gateway call "via script". Verify with `just e2e-local` where a cluster is available; otherwise state that CI runs it.
- [ ] 6.3 Run `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo deny check` and `openspec validate run-script-tool`.
