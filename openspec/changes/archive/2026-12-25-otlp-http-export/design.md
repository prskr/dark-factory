# Design

## Context

`crates/df-telemetry/src/otel.rs` reads the settings through a lookup function (`Settings::from_lookup`), refuses every protocol except `grpc` (`check_protocol`, `PROTOCOL_VARS`) and builds both exporters with `.with_tonic()` in `Telemetry::start_with`. The library reads endpoint, headers and timeout from the environment itself.

`opentelemetry-otlp` 0.33.1 supports `http/protobuf` with the feature `http-proto` and an HTTP client feature. Read in its source and in the source of `reqwest` 0.13.5:

- The library appends `/v1/metrics` and `/v1/traces` to `OTEL_EXPORTER_OTLP_ENDPOINT`. It uses the endpoint variable of a signal unchanged.
- `OTEL_EXPORTER_OTLP_INSECURE` applies only to gRPC.
- With `reqwest-blocking-client` the library builds the blocking client on a thread of its own, so it can be built inside the tokio runtime.
- `reqwest`'s feature `rustls` pulls in `aws-lc-rs`. The feature `rustls-no-provider` does not: it uses the rustls provider the process installed, and panics when there is none.

A dependency resolution with these features added only `opentelemetry-http` and `reqwest` 0.13.5, and no `aws-lc-rs`. Task 1.2 verified the export over HTTPS with a private CA from `SSL_CERT_FILE` end to end (`crates/df-telemetry/tests/export.rs`, "Export over HTTPS with a private CA").

## Goals / Non-Goals

**Goals:**
- The same metrics and spans over either protocol, chosen by the standard variables.
- A wrong combination fails at startup or at render, not silently at export.

**Non-Goals:**
- `http/json`, compression, OTLP logs: rejected (proposal).
- One `reqwest` version in the workspace: not possible while `rpi-ai` is on 0.12.

## Decisions

### D1: Blocking `reqwest` client of the library, TLS from the installed provider

`opentelemetry-otlp` gets `http-proto` and `reqwest-blocking-client`. The batch span processor and the periodic metric reader export from threads of their own without a tokio runtime, so the client must be the blocking one.

The library's own features enable no TLS without `aws-lc-rs`. So the workspace names `reqwest` 0.13 as a second, renamed dependency (`reqwest-otlp`, `default-features = false`, features `blocking` and `rustls-no-provider`), and the `otel` feature of `df-telemetry` enables it. Cargo then unifies the features. No code uses the crate, so `df-telemetry` lists it under `[package.metadata.cargo-machete]`, with a comment that says why it is there.

`dark-factory` installs the `ring` provider at the start of `main`, before telemetry. Tests must install it themselves.

Alternatives:
- `reqwest-rustls` of the library: rejected, it pulls in the banned `aws-lc-rs`.
- Our own `HttpClient` on `reqwest` 0.12: rejected, more code to save one crate.
- The library's `hyper-client`: rejected, it needs a tokio runtime on the export threads.

### D2: The protocol is part of `Settings`

`Settings` holds one protocol for metrics and one for traces, each from the variable of the signal, else the general one, else `grpc`. An empty value counts as unset, as today. All three variables are still checked, even when their signal is off. `start_with` chooses `.with_tonic()` or `.with_http()` per signal and passes the protocol explicitly, so that the library's own default, which depends on its build features, never applies.

### D3: Endpoint check only for HTTP

For each signal that is exported with `http/protobuf`, `Settings::from_lookup` checks that the endpoint that applies starts with `http://` or `https://`. The error names the variable the value came from. An unset endpoint keeps the library's default (`http://localhost:4318`).

Adding `https://` silently, as gRPC does, was rejected: over HTTP the OpenTelemetry specification requires a URL.

`OTEL_EXPORTER_OTLP_INSECURE` set in the environment is ignored over HTTP, as the specification says; the docs state it. Only the chart rejects it, because there a person wrote both values next to each other.

### D4: Tests run in a child process where the environment matters

Exporters read the environment, and `set_var` is unsafe in edition 2024 and therefore forbidden here. The export tests start their own test binary again as a child process with the `OTEL_*` variables and `SSL_CERT_FILE` set, against an in-process HTTP(S) stub. The certificates come from the test PKI of `df-tls` (`test-util`).

## Risks / Trade-offs

- [Two `reqwest` versions make the binary larger] → Accepted. `deny.toml` only warns about it, and it ends when `rpi-ai` moves to 0.13.
- [A dependency update enables `aws-lc-rs`] → `cargo deny check` bans it.
- [A process without a rustls provider panics when it builds the client] → Only `dark-factory` uses the `otel` feature, and it installs the provider first. The HTTPS test covers the client build.
- [The blocking client is dropped inside the runtime] → `Telemetry::shutdown` already flushes and drops on a plain thread; a test covers the shutdown over HTTP.
