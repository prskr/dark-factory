# Proposal

## Why

Agents call tools one at a time, and every result goes into the model context, also when the agent needs only a count, a filter or one field. A loop over ten pull requests costs ten tool calls and ten full results. The agent can't script around it: `jq`, Python and Node exist only if the project image has them, and a shell has no route to the factory tools anyway. A tool that runs a short JavaScript program, which calls several tools and returns one small value, keeps intermediate results out of the context and works in every sandbox.

## What Changes

- **New factory tool `run_script`** (`script`: a JavaScript program, run as the body of an async function). `factory-agent mcp` runs it in-process with QuickJS (`rquickjs`, ADR-0077), inside the harness's Landlock domain, never in the runtime (design, Check 1). Each call gets a fresh engine: no state between scripts, no modules, no file or network access from JavaScript.
- **Script API**: `await tools.factory.<tool>(args)` for factory tools, `await tools.<server>.<tool>(args)` for gateway tools (`<server>__<tool>`), `Promise.all` for concurrent calls, `console.*` into the result's logs and `tracing`. No discovery inside scripts: the gateway decides which external tools a run may call.
- **Same paths, same checks**: factory calls go over the runtime socket (the runtime assigns the `call_id`, so idempotency through `tool_calls::claim` is unchanged); gateway calls go to the gateway `/mcp` endpoint from the sandbox with no credential. The control plane and the gateway check every call as if the agent made it.
- **Attribution**: every script gets a `script_id` (UUIDv7). Factory calls carry `script_id` and `script_seq` in `RuntimeRequest::McpCallTool` and in new `ToolCallRequest` fields; the runtime and the control plane accept only a UUID as `script_id`, and the `tool_call.execute` audit entry stores them. Gateway calls carry the header `Df-Script-Id`; the gateway copies it into a new `McpCallRecord` field, the control plane into the new nullable column `mcp_calls.script_id`, and the run view shows "via script <id>".
- **Refused in scripts**: `complete_task`, `ask_question`, `request_approval`, `run_script` (one constant `SCRIPT_REFUSED_TOOLS` in `df-sandbox-contract`), refused by `factory-agent mcp`, by the runtime (which executes some tools itself) and by the control plane for a request with a `script_id`. When the open change `run-job-tool` lands, `run_job` joins the list.
- **Limits** (constants): 300 s wall time, 64 MiB heap (also when the script catches the out-of-memory error), 1 MiB stack, 50 calls, 3 calls in progress, 64 KiB program, 64 KiB value, 200 log lines / 16 KiB.
- **Result contract**: `script_id`, `status`, `value`, `logs`, `logs_truncated`, `calls` (trace without arguments or results; each call `ok`, `error` or `pending`, where `pending` may still take effect); errors with `kind` `compile`, `exception`, `tool`, `limit` or `cancelled`.
- **Gateway session for `factory-agent mcp`**: the runtime passes the gateway endpoint and CA to the factory server too; the HTTP/TLS client code of `mcp_relay.rs` moves into a shared module.
- **`run_script` in `Assign.tools`** (`contract/mcp/factory-tools.v2.json`), for tasks and chats; a `ToolCallRequest` for it at the control plane is a tool error.
- **BREAKING**: `factory` becomes a reserved MCP server name. Pre-MVP, no installation uses it.
- **Migration**: forward only, adds `mcp_calls.script_id`.
- **Docs**: a new page `docs/content/using/scripts.md` (API, limits, errors, refused tools), the tool paths in `docs/content/architecture/agent-runs.md`, the reserved name in `docs/content/using/mcp-servers.md` and the `Df-Script-Id` header in `docs/content/security/mcp-endpoint.md`.

Upstream tools stay visible next to `run_script` (design D10). Discovery stays with the gateway catalog (ADR-0032, DF-114); scripts add none (design D8).

Out of scope:
- **TypeScript stubs generated from tool schemas**: backlog (proposed at archive).
- **`tools.search` in scripts**: rejected for now (design D8); a thin wrapper over the gateway's `search_tools` after DF-114 goes to the backlog (proposed at archive).
- **"Scripts only"** (upstream tools hidden behind `run_script`): rejected for now (design D10); DF-28 and DF-114 shrink the visible tool lists instead.
- **`run_script` in the agent loop of `full-harness-mode` without the stdio hop**: backlog (proposed at archive); full-harness mode gets `run_script` through `factory-agent mcp`.
- **A second isolation layer (Wasm) around the engine**: rejected (ADR-0077).
- **Limits configurable per project or per call**: rejected for now; tune the constants after first use.

Tech debt (`cargo xtask tech-debt for --change`):
- TD-84 (`request_approval` copies the raise logic of `ask_question`, `crates/df-agent-channel/src/tools.rs`): out of scope. This change adds the script refusal and the `run_script` refusal before dispatch in `tools.rs` and touches neither tool's logic.

## Capabilities

### New Capabilities
- `script-tool`: `run_script`, its JavaScript API, refused tools, result, errors and limits.

### Modified Capabilities
- `factory-mcp-server`: executes `run_script` in-process; script calls over the runtime socket carry the script; the runtime refuses turn-control tools for script calls; gateway session for scripts.
- `factory-tools`: `run_script` in the tool set; control plane refuses turn-control tools and invalid script IDs for script calls; audit entries carry the script.
- `mcp-endpoint`: call records carry the `Df-Script-Id`, which never reaches the upstream.
- `mcp-servers`: reserved name `factory` (MODIFIED "Server name"); run view shows the script of a call (MODIFIED "Call records in the run view").
