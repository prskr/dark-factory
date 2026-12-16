# ADR-0077: Scripts run in native QuickJS inside the sandbox

- **Status:** Proposed (change `run-script-tool`)
- **Date:** 2026-12-14
- **Related:** [ADR-0032](0032-upstream-mcp-through-gateway-with-tool-catalog.md), [ADR-0054](0054-filesystem-isolation-in-the-sandbox.md)

## Context

The factory tool `run_script` runs a short JavaScript program that calls several tools and returns one small value. It must work in every sandbox image, so the engine ships inside `factory-agent`. The program is written by the agent, so it is untrusted input.

The program runs in `factory-agent mcp`. The harness starts that process, so it is in the harness's Landlock domain (ADR-0054): it can reach the workspace, the runtime socket and the gateway endpoint, which the agent's shell reaches anyway, and not the runtime's mTLS key in `/run/factory/tls`. An engine escape gains nothing the agent doesn't already have. A second sandbox inside the process would protect nothing.

The engine needs: ECMAScript with `async`/`await` and `Promise.all`, host functions that return promises backed by Rust futures, a memory limit, an interrupt for runaway loops, a fresh state per script, a static musl build with Bazel and a plain `cargo` build, and a small binary.

## Decision

`factory-agent` embeds QuickJS through the `rquickjs` crate, natively, with no Wasm layer. Each script gets a new `AsyncRuntime` and `AsyncContext` with a memory limit, a stack limit and an interrupt handler for the deadline and cancellation. Only the ECMAScript built-ins are present: no `std` or `os` module, no module loader. The engine is behind one module of `factory-agent`, so a later swap touches only that module.

## Consequences

- One more C library (QuickJS, compiled by the `cc` crate) in the `factory-agent` binary: about +1.1 MiB (+5.6 %) in the static musl Bazel build and +1.0 MiB with plain `cargo`, with no build changes (measurement in the design of `run-script-tool`).
- Limits are enforced by QuickJS and the host, not by a separate process or a Wasm fuel counter: a counting allocator for memory (QuickJS's own out-of-memory error can be caught by the script, so the host ends the script when the allocator reports the limit), `JS_SetMaxStackSize` for the stack, and the interrupt handler plus a `tokio` timeout for time (the handler does not run while the script awaits a tool call). A bug in QuickJS that escapes them can crash or stall `factory-agent mcp`; the harness then loses the factory tools until it restarts the server, the run itself and its credentials are unaffected.
- No JIT: QuickJS is an interpreter. Scripts that orchestrate tool calls spend their time waiting for the calls.

## Alternatives considered

- **Javy (QuickJS compiled to Wasm) on wasmtime**: a second boundary inside a process that is already confined, so no security gain. Javy produces core Wasm modules with its own plugin ABI, while the wasmtime host in `df-plugins` (version 51) uses components, WIT and WASI p2: a second host integration. Async host calls need Wasm-side glue. Adds wasmtime to `factory-agent`, which is much larger than QuickJS. Rejected.
- **StarlingMonkey (SpiderMonkey as a Wasm component)**: fits the component host, but the same "second boundary for nothing" argument applies, and the component is several MiB of Wasm plus wasmtime in the binary. Rejected.
- **V8 through `deno_core` / `rusty_v8`**: prebuilt static libraries tied to glibc targets, no supported static musl build in our Bazel setup; adds tens of MiB to the binary; a JIT is not needed for scripts that wait on tool calls. Rejected.
- **Boa (pure Rust)**: no C code and a clean build, but its async job and promise integration with host futures is less mature, it is slower than QuickJS, and its memory limits are coarser. Revisit if the C build becomes a problem. Rejected for now.
- **A subprocess per script**: the same Landlock domain as `factory-agent mcp`, so no isolation gain; more process and IPC code. Rejected.
- **Running scripts in the runtime**: the runtime is not confined and reaches the mTLS key; an escape there would leak it. Rejected.
