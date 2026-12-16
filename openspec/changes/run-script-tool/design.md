## Context

Agents call tools one at a time. Every result goes into the model context, also when the agent only needs a count, a filter or one field of it. A loop over ten pull requests is ten tool calls and ten results in the context. Agents can't script around this in the sandbox: `jq`, Python or Node are only there if the project image has them, and a shell has no route to the factory tools or the gateway MCP endpoint anyway.

The tool paths today (verified on `main`, 17eb7cf0):

- **Factory tools:** the harness starts `factory-agent mcp` (server `factory`, `crates/factory-agent/src/harness.rs`, `setup_session`). It forwards each `tools/call` as `RuntimeRequest::McpCallTool` over `/run/factory/runtime.sock` (`crates/factory-agent/src/mcp.rs`). The runtime gives it a new UUIDv7 `call_id` (`crates/factory-agent/src/runtime_handler.rs`) and sends a `ToolCallRequest` over the agent stream. The control plane claims the `call_id` (`df_db::tool_calls::claim`), runs the handler and writes a `tool_call.execute` audit entry (`crates/df-agent-channel/src/tools.rs`).
- **External tools:** the harness starts `factory-agent mcp-relay` (server `ext`), which posts each JSON-RPC line to the gateway's `/mcp` endpoint with the instance CA and no credential (`crates/factory-agent/src/mcp_relay.rs`, request timeout 180 s). The gateway identifies the run by pod IP, allows 8 calls in progress per run and gateway pod, and 120 s per call (`crates/df-gateway/src/mcp/call.rs`). It reports one `McpCallRecord` per call (`contract/proto/darkfactory/gateway/v1/gateway.proto`).

There is no single MCP proxy that could host a script engine. Both paths start in the sandbox, in processes that `factory-agent` owns.

**Check 1, credential isolation (verified).** The runtime starts the harness through `factory-agent sandbox -- <harness>` (`crates/factory-agent/src/sandbox.rs`, `wrap_command`). That subcommand closes inherited descriptors, applies a Landlock domain with ABI 6 as a hard requirement and `exec`s the harness (`crates/factory-agent/src/sandbox/linux.rs`, `confine`). The ruleset (`crates/factory-agent/src/sandbox/ruleset.rs`) grants nothing on `/data` and `/run` except the workspace and home (full), `/run/factory/ca` (read) and other top-level directories (read and execute). The mTLS key is in `/run/factory/tls` (`df_sandbox_contract::paths::SANDBOX_TLS_DIR`), which gets no rule, and the unit test `ca_directory_is_read_only_and_the_tls_directory_is_not_granted` checks it. The domain also scopes signals and abstract Unix sockets (`Scope::from_all(ABI::V6)`), and Landlock refuses `ptrace` (and so `/proc/<pid>/environ` and `/proc/<pid>/mem`) of a process outside the domain. The runtime's `DF_*` variables are removed from the harness's environment except `DF_RUNTIME_SOCK`, `DF_RUN_DIR` and `DF_LOG_FORMAT` (`hidden_runtime_vars`).

`factory-agent mcp` and `factory-agent mcp-relay` are MCP stdio servers that the **harness** starts from the `session/new` configuration. They are descendants of the harness and inherit its domain: same UID, same Landlock rules, same environment. So a QuickJS escape (code execution in that process) gets exactly what the agent's shell already has: the workspace, `/tmp`, the runtime socket (which the harness can use directly today, including the `git_sign` request, `RuntimeRequest::GitSign`, that any shell in the sandbox can make) and the gateway endpoint (which needs no credential). It does not get the mTLS key, the outbox under `/data/runtime` or the runtime process. The same holds for a separate subprocess started by `factory-agent mcp`. The one place where `run_script` must not run is the runtime itself (the unconfined parent): an escape there would reach the key. With `sandbox.landlock: disabled` the harness can read the key already; `run_script` adds no exposure there either.

**Check 2, build (measured).** `rquickjs` builds with plain `cargo` and in Bazel's static musl build without changes, and adds about 1.1 MiB (5.4 %) to `factory-agent`. Details in "Build measurement" below.

## Goals / Non-Goals

**Goals:**
- One tool `run_script` that runs a JavaScript program in every sandbox, independent of the project image, and returns only what the program returns.
- Every call a script makes goes through the existing paths and is checked by the control plane or the gateway as if the agent had made it.
- Bounded resources per script: time, memory, number of calls, concurrency, result size.
- Script calls are traceable: each one has its own `call_id` (factory) or call record (gateway), tied to the script that made it.

**Non-Goals:**
- A second security boundary inside the sandbox: the Landlock domain is the boundary (ADR-0054, ADR-0077). Rejected.
- Persistent state between scripts, modules, `import`, timers beyond `await`, file or network access from JavaScript. Rejected: a script orchestrates tools, nothing else; the agent has a shell for the rest.
- TypeScript type stubs generated from tool schemas: backlog (proposed at archive).
- Hiding the upstream tools behind `run_script` ("scripts only"): rejected for now, see D10; the catalog work of DF-28 and DF-114 shrinks the visible lists instead.
- `run_script` in full-harness mode's own agent loop (`openspec/changes/full-harness-mode`) without the stdio hop: backlog (proposed at archive). Full-harness mode gets `run_script` through `factory-agent mcp` like every other harness.

## Decisions

### D1: `run_script` runs in `factory-agent mcp`, inside the harness's Landlock domain

The factory MCP server (`factory-agent mcp`) executes `run_script` itself, in-process. It is the one process that already talks to the runtime socket; it gets the gateway endpoint as well (D4). It never runs in the runtime (Check 1).

Alternatives: a third MCP server `script` (one more server entry and process, no gain; the tool belongs to the factory set); a subprocess per script (no isolation gain inside the same domain, more process and IPC code); the runtime (unconfined, reaches the mTLS key).

### D2: Engine: native QuickJS through `rquickjs` (ADR-0077)

Each `run_script` call creates a fresh `rquickjs::AsyncRuntime` and `AsyncContext` and drops them at the end: no state leaks between scripts. Only the ECMAScript built-ins are present (no `std`/`os` modules, no loader). Tool calls are Rust futures exposed as promises (`rquickjs` feature `futures`).

How the limits of D7 are enforced:

- **Memory.** QuickJS turns an allocation over `set_memory_limit` into an `InternalError: out of memory` that the script can catch. So the runtime is created with a counting allocator (`rquickjs` feature `allocator`, `new_with_alloc`; unverified for `AsyncRuntime`, task 5.4). It refuses allocations over 64 MiB and sets a flag `memory_exceeded`. Once the flag is set, the script ends with `limit: "memory"`, also when it caught the error: the interrupt handler checks the flag while JavaScript runs, the flag also wakes the outer `select!` (below) while the script awaits, and the server checks it again when the script settles, so a script that catches the error and returns still gets `limit: "memory"`. The allocator is the one memory limit; `set_memory_limit` is not set.
- **Stack.** `set_max_stack_size` turns deep recursion into a `RangeError` instead of a crash. That is an ordinary exception: the script may catch it, and an uncaught one is `kind: "exception"`. The stack limit protects the process; it is not a budget.
- **Time and cancellation.** The interrupt handler (`set_interrupt_handler`) returns `true` once the deadline passed, the call was cancelled (D12) or `memory_exceeded` is set. QuickJS then throws an error the script can't catch. The handler runs only while JavaScript executes, not while the script awaits a tool call. So the server also drives the script inside `tokio::time::timeout` with the deadline and a `select!` on the cancellation token and on `memory_exceeded`, and drops the script's futures when one of them fires.

The engine choice and the rejected alternatives (V8/`deno_core`, Boa, StarlingMonkey, Javy in Wasm on wasmtime) are in ADR-0077.

### D3: Script API

```javascript
// args is the JSON object the tool takes; the promise resolves to the tool's result
const prs = await tools.factory.list_pull_requests({ state: "open" });
const [a, b] = await Promise.all([
  tools.forgejo.get_issue({ number: 1 }),
  tools.forgejo.get_issue({ number: 2 }),
]);
console.log("checked", prs.length);              // into the result's logs and tracing
return { open: prs.length };                     // the script's value
```

- The program is the body of an `async` function: top-level `await` and `return` work. The returned value is converted to JSON; `undefined` becomes `null`.
- `tools.factory.<tool>(args)` calls a factory tool (bare name, as in `Assign.tools`). `tools.<server>.<tool>(args)` calls the gateway tool `<server>__<tool>` (`df-core/src/mcp.rs`, `prefixed_tool_name`). Names with `-` use bracket access: `tools["my-wiki"]["query-docs"](args)`. A factory tool that is not in `Assign.tools` rejects with a `ToolError` without a call. Gateway tools are not checked in the sandbox: `tools.<server>` accepts any name and the gateway refuses a tool the run may not use, with the error it gives every caller. So no tool list is fetched at script start. `tools` and `tools.<server>` are proxies that ignore `then`, `toJSON` and symbol keys (they are `undefined`), so `await tools.x` or `JSON.stringify(tools.x)` calls nothing.
- A call resolves to the tool's `structuredContent` when it has one, otherwise to its text blocks joined with `\n` (a string; the script calls `JSON.parse` if it knows the text is JSON). Image blocks are left out and counted in the call trace.
- A result with `isError: true` rejects with a `ToolError` (`name: "ToolError"`, `tool`, `message` = the joined text). The script may catch it.
- `console.log`, `console.info`, `console.warn`, `console.error` append a line to the result's `logs` and emit a `tracing` event (target `factory_agent::script`, field `script_id`; the text is not logged above `debug`).
- **BREAKING:** `factory` becomes a reserved MCP server name (`df_core::mcp::validate_name`), because `tools.factory` takes that key. Pre-MVP: no installation has such a server.

### D4: External calls: the factory server opens its own gateway session

`setup_session` passes the gateway endpoint and the CA to `factory-agent mcp` as well (`--ext-url`, `--ca`) when the run has one. The server keeps one MCP client session to the gateway (`initialize`, `Mcp-Session-Id`, `tools/call`; no `tools/list`, D3), created on the first gateway call of a script. The HTTP/TLS code of `mcp_relay.rs` (connector, CA, timeouts) moves into a module both use; the relay stays a transport bridge. Each script call to the gateway carries the header `Df-Script-Id: <script_id>`. Without a gateway endpoint, a gateway call rejects with a `ToolError` saying the run has no external tools.

The gateway's 8 calls per run and pod (`MAX_CONCURRENT_CALLS`) and 120 s per call stay as they are. A script call over the limit gets the gateway's `too many concurrent calls` error like any call.

### D5: Factory calls: the runtime assigns the `call_id`, the script is attached

Script calls to factory tools use `RuntimeRequest::McpCallTool` with a new optional field `script: { id, seq }`. The runtime creates the `call_id` (UUIDv7) as for every call and copies the script into two new `ToolCallRequest` fields:

```protobuf
message ToolCallRequest {
  // ... fields 1 to 4 unchanged
  // The run_script call that made this call: its script ID (UUIDv7, set by the
  // factory MCP server) and the call's position in the script, from 1. Empty and
  // 0 for a call the harness made. Final numbers are assigned when the change is
  // implemented.
  string script_id = <n1>;
  uint32 script_seq = <n2>;
}
```

`call_id` stays the idempotency key: a call re-sent after a reconnect keeps it and is answered from `tool_calls` (unchanged). The script never chooses a `call_id`, so it can't replay or collide with another call. `script_id` is created by `factory-agent mcp` per `run_script` call (UUIDv7); `script_seq` counts the script's calls in the order they start, factory and gateway together. The sequence number appears in the result trace (D6) and in the factory audit entry; the gateway call record carries only `script_id`, which is enough to group the calls of one script.

Both IDs come from a process in the sandbox, so both sides validate them before they reach the audit log: `RuntimeRequest::McpCallTool` carries `script.id` as a string, and `runtime_handler.rs` answers a value that is not a UUID with an error result and sends no `ToolCallRequest`. (Typing it as a UUID would make `read_frame` fail and close the connection without an answer.) The control plane refuses a `ToolCallRequest` whose `script_id` is not empty and not a UUID with a tool error, executes nothing and writes no audit entry with that value.

The control plane writes `script_id` and `script_seq` into the details of the `tool_call.execute` audit entry. The gateway copies a valid `Df-Script-Id` header into a new field of `McpCallRecord`:

```protobuf
message McpCallRecord {
  // ... fields 1 to 9 unchanged
  // `Df-Script-Id` of the request when it is a UUID; empty otherwise. Final
  // number assigned when the change is implemented.
  string script_id = <n3>;
}
```

and the control plane stores it in a new nullable column `mcp_calls.script_id`. The run view lists it with the call ("via script <short id>").

The outer `run_script` call is a harness tool call: it is in the transcript with the program as its argument and the result (D6) with `script_id` and the call trace. That ties the transcript to the audit entries and call records. `script_id` is asserted by a process in the sandbox (any process there can reach the socket and the gateway), so it is attribution, not proof; the control plane and the gateway check each call on its own, script or not.

### D6: Result contract

The result has `structuredContent` and the same JSON as one text block:

```json
{
  "script_id": "0193f0c8-…",
  "status": "ok",
  "value": { "open": 3 },
  "logs": [{ "level": "log", "text": "checked 3" }],
  "logs_truncated": false,
  "calls": [
    { "seq": 1, "tool": "factory.list_pull_requests", "outcome": "ok", "ms": 212 },
    { "seq": 2, "tool": "forgejo.get_issue", "outcome": "error", "ms": 95, "error": "not found" }
  ]
}
```

`calls` holds no arguments and no results. A call's `outcome` is `ok`, `error` or `pending`. `pending` marks a call that started but had no result when the script ended (time limit, memory limit, cancellation, or an uncaught error while other calls ran). A pending call may still take effect: the control plane or the upstream may execute it after the script ended. The tool description tells the agent to check the effect of a pending write before it repeats it. On failure `isError` is `true`, `status` is `"error"`, `value` is absent and `error` is set; `logs` and `calls` up to the failure stay:

| `error.kind` | When | Extra fields |
|---|---|---|
| `compile` | Syntax error | `message`, `line`, `column` |
| `exception` | Uncaught exception other than `ToolError` | `message`, `stack` |
| `tool` | Uncaught `ToolError` (failed or refused call) | `tool`, `message` |
| `limit` | A limit of D7 was reached | `limit` (`time`, `memory`, `calls`, `value_size`, `source_size`), `message` |
| `cancelled` | The harness cancelled the call or the turn was interrupted | `message` |

A value that can't be converted to JSON (a cycle, a `BigInt`) is an `exception`.

### D7: Limits

Fixed constants in `factory-agent`, no arguments; changing them is a code change. Starting values:

| Limit | Value | Reason |
|---|---|---|
| Wall time per script | 300 s | Two gateway calls at the 120 s maximum in a row, plus slack. Shorter than the relay's 180 s per request would make one slow call fail the script. |
| JavaScript heap | 64 MiB | Holds a few 4 MiB gateway results (the gateway's maximum): one costs about 10 to 20 MiB as a string plus the parsed object. Task 5.4 measures it. |
| Stack | 1 MiB | Deep recursion fails as a `RangeError`, not as a crash (D2). |
| Calls per script | 50 | Typical fan-outs are 5 to 20; a runaway loop stops early. |
| Calls in progress per script | 3 | Two scripts at once take 6 of the gateway's 8 per run, so the harness's own calls still fit. Further calls wait. |
| Program size | 64 KiB | A script is short; longer code belongs in the repository. |
| Value size | 64 KiB (JSON) | The point of the tool is a small result. |
| Logs | 200 lines, 16 KiB | Beyond that lines are dropped and `logs_truncated: true` is set. |

The time limit stops busy loops (interrupt handler) and scripts that wait on a slow call (outer timeout, D2). The harness's own MCP tool timeout must be longer than 300 s (Claude Code `MCP_TOOL_TIMEOUT`, OpenCode `timeout` per MCP server) (unverified); task 1.2 checks both harnesses first.

### D8: Discovery: none in scripts

Scripts get no discovery of their own. The agent writes a script after it saw the tools: every tool stays visible to the harness (D10), and the gateway's `search_tools` / `load_server` (ADR-0032, DF-114) stay the one discovery mechanism for external tools. A script calls a tool by name; the gateway decides whether the run may use it (D3). So a script can call every tool of the run's tool set, also one whose server the harness did not load after DF-114.

Rejected: a local `tools.search(query)` over `Assign.tools` and the gateway's `tools/list`. It would be a second search with its own ranking next to `search_tools`, and the list it searches would shrink to the loaded servers once DF-114 lands. When DF-114 is there, a thin `tools.search` that forwards to the gateway's `search_tools` can be added without a new mechanism: backlog (proposed at archive).

### D9: Tools refused in scripts

A script can't pause or end the turn: the script would wait for an answer that arrives only in a later turn, or would end the run while it still runs. Refused: `complete_task`, `ask_question`, `request_approval` and `run_script` itself. The whole tool is refused, not only its blocking form: a non-blocking question from a loop is rare, and one rule is easier to state and test.

The list is one constant, `SCRIPT_REFUSED_TOOLS` in `df-sandbox-contract` (shared by runtime and control plane). It is enforced in three places:

1. `factory-agent mcp` leaves them out of `tools.factory` and rejects a call with a `ToolError` without sending it.
2. The runtime (`runtime_handler.rs`) refuses an `McpCallTool` that carries `script` for one of them, before it dispatches the call locally or forwards it. This layer is needed for tools the runtime executes itself, which never reach the control plane. "Executes itself" means the runtime answers the call without forwarding it; a tool the runtime only prepares and then forwards (for example `write_artifact`) reaches layer 3 and is not in the runtime's allow list.
3. The control plane refuses a `ToolCallRequest` with a `script_id` for one of them (a tool error, nothing executed).

Layers 2 and 3 hold also for a request that didn't come from `factory-agent mcp`. A tool added later that pauses or ends the turn goes into the constant. Two tests guard the list: a control-plane test checks that every handler outcome with `end_run_after_turn` or `await_input_after_turn` belongs to a refused tool, and a runtime test checks that every tool the runtime executes itself is either refused or in an explicit allow list.

The open change `run-job-tool` adds `run_job` and `cancel_job`, which the runtime executes itself (`runtime_handler.rs`); `run_job` makes the run wait in `awaiting_job`. Whichever change lands second adds `run_job` to `SCRIPT_REFUSED_TOOLS` and `cancel_job` to the runtime's allow list. The runtime test fails until it does.

External tools are never refused here: the gateway decides.

### D10: Upstream tools stay visible next to `run_script`

The harness keeps seeing every factory tool and every `ext` tool, plus `run_script`. A single call is simpler, shows its own entry in the transcript, and works with every harness's approval prompts. `run_script` is for orchestration: several calls, filtering, aggregation. Hiding the tools would make every single call a script and move tool discovery into the script, which DF-114 solves on the gateway side for all harnesses. The tool description of `run_script` says when to use it ("several calls, or a large result you only need part of").

### D11: `run_script` is listed in `Assign.tools`

`run_script` gets an entry in `contract/mcp/factory-tools.v2.json` (input: `script`, a string), so `Assign.tools` stays the single tool list (`factory-mcp-server` "Tool list from Assign") and the control plane decides whether a run gets it. `factory-agent mcp` executes a call of `run_script` itself and never forwards it. A `ToolCallRequest` for `run_script` that reaches the control plane gets a tool error ("`run_script` runs in the sandbox"). Task runs, read-only subtasks and chats all get it: `CHAT_TOOLS` (`crates/df-agent-channel/src/assign.rs`) gains `run_script`, `READ_ONLY_EXCLUDED_TOOLS` stays unchanged, because each call of a script is checked against the run's own tool set.

### D12: Cancellation and interrupts

A `notifications/cancelled` from the harness for the `run_script` request, or the end of the server's stdio, sets a cancellation flag (the request's cancellation token in `rmcp` (unverified, task 1.3)). The interrupt handler and the outer `select!` (D2) stop the program, pending gateway requests are dropped (the gateway records `cancelled`), and pending factory calls are left to the runtime: an interrupt cancels them there already (`OpenToolCalls::interrupt`), otherwise their results are discarded. Both kinds appear in `calls` with `outcome: "pending"` (D6). The result is `cancelled`.

## Build measurement

Check 2 measured `rquickjs` 0.15.0 (feature `futures`) in `factory-agent` on `main` 17eb7cf0, x86_64. A probe in `main` evaluated a script with `Runtime::new` and `Context::full`, so the engine and all built-ins were linked, not stripped as unused code. The probe was not committed; task 1.1 repeats the measurement with the real module.

| Build | Without `rquickjs` | With `rquickjs` | Increase |
|---|---|---|---|
| Bazel, `-c opt`, static musl (`//crates/factory-agent`) | 21,121,664 B | 22,263,592 B | +1,141,928 B (+1.1 MiB, +5.4 %) |
| `cargo build --release -p factory-agent` (glibc) | 21,521,760 B | 22,567,360 B | +1,045,600 B (+1.0 MiB, +4.9 %) |

- **Bazel musl:** `rquickjs-sys` compiled with the hermetic C toolchain without changes to `MODULE.bazel` or a crate annotation. Only the crate_universe lock was regenerated (`--lockfile_mode=update`). The binary stays static: `readelf` shows no `INTERP` segment and no `NEEDED` entry. It ran a probe script (`JSON.stringify({a:[1,2].map(x=>x*2), p:(async()=>1)() instanceof Promise})` gave `{"a":[2,4],"p":true}`). Full build 10 min 43 s from a warm cache.
- **Plain `cargo`:** compiles with the system `cc` (GCC 14.2), no warnings, no extra tool. `rquickjs-sys` ships pre-generated bindings, so no `bindgen` or `libclang` is needed.
- **Sandbox setup:** the sandbox image ships `bazelisk` (as `bazel`) and `protoc` (`.dark-factory/Containerfile`). The baseline was rebuilt with them from the same tree: `bazelisk` fetched Bazel 9.3.3 into an empty cache, and plain `cargo` built `df-proto` with the image's `protoc` 3.21.12 and no `PROTOC` set. The hermetic C toolchain cache needs a writable path (`.bazelrc.user` with `HERMETIC_CC_TOOLCHAIN_CACHE_PREFIX=/tmp/zig-cache`); that is not caused by `rquickjs`.

Result: `rquickjs` builds in both setups and adds about 1 MiB (5 %) to `factory-agent`. No reason to fall back to wasmtime + QuickJS.

## Risks / Trade-offs

- [QuickJS is C code in a process that reads agent-written input] → it runs only inside the harness's Landlock domain, where an escape gains nothing the agent's shell doesn't have (Check 1). Fuzzing the engine is not a goal.
- [A script spends its 50 calls on writes, for example 50 comments] → each call is checked and audited like a direct one; the limit bounds the damage of a loop. Write tools are not refused: refusing them would make scripts useless for batch work the agent may do anyway.
- [Scripts compete with the harness for the gateway's 8 slots] → 3 per script; a rejected call is a `ToolError` the script can handle.
- [`script_id` can be forged by any sandbox process] → it is attribution only (D5); no decision depends on it, and both sides accept only a UUID.
- [A script fails while a write is in flight] → the call is `pending` in the trace (D6), so the agent checks before it repeats the write.
- [Large results inside the script still cost memory] → 64 MiB heap; the gateway caps each result at 4 MiB.
- [Harness MCP timeouts shorter than 300 s] → verified first (task 1.2); the limit is lowered if a harness can't be configured.
- [`rquickjs` maintenance] → wide use, native Rust bindings; the engine sits behind one module (`factory-agent/src/script/engine.rs`), so a swap (ADR-0077 alternatives) touches one module.

## Migration Plan

Forward only. A migration adds the nullable column `mcp_calls.script_id`. Rollback restores the database backup (`docs/content/operations/upgrades.md`). Runtime and control plane of different versions work together: an old runtime sends no `script_id`, an old control plane ignores the fields.

## Open Questions

None. The starting limits of D7 are values to tune after the first use, not open decisions.
