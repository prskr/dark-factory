# Proposal

## Why

The control plane and the gateway export metrics and spans over OTLP only with gRPC. Some collectors and hosted backends accept OTLP only over HTTP, and some proxies do not pass gRPC. The change `otel-metrics-and-tracing` left HTTP out because its TLS client pulled in `aws-lc-rs`, which `deny.toml` bans. `reqwest` 0.13 can use the installed `ring` provider instead, so that reason is gone.

## What Changes

- **Protocol:** `OTEL_EXPORTER_OTLP_PROTOCOL`, `OTEL_EXPORTER_OTLP_METRICS_PROTOCOL` and `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL` accept `http/protobuf` in addition to `grpc`. The variable of a signal wins over the general one, so metrics and traces can use different protocols. The default stays `grpc`.
- **Endpoint check:** with `http/protobuf`, a configured endpoint without `http://` or `https://` stops the process at startup. With `grpc` nothing changes (an endpoint without scheme uses `https`).
- **Helm:** `telemetry.otlp.protocol` accepts `http/protobuf`. With it, the values schema requires an endpoint with a scheme and rejects `telemetry.otlp.insecure: true`, because over HTTP the URL scheme alone decides about TLS.

Not breaking: every configuration that is valid today keeps its behavior.

Out of scope:
- **`http/json`:** rejected. Every collector that accepts OTLP over HTTP accepts protobuf.
- **Compression of exports:** rejected until somebody needs it.
- **OTLP export of logs, and export from the sandbox runtime:** rejected, as in `otel-metrics-and-tracing`.
- **Separate Helm values per signal:** rejected. One protocol and one endpoint are enough for the chart.
- **TD-20, TD-127** (`deploy/helm/dark-factory/values.yaml`): this change does not touch the values those entries are about.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `telemetry`: "OTLP protocol" accepts `http/protobuf`; new requirements for the protocol per signal and for the endpoint over HTTP.
- `helm-deployment`: "Telemetry values" accepts `http/protobuf`; new requirement for the values that must fit it.

## Impact

- **Code:** `crates/df-telemetry/src/otel.rs` (settings and exporter setup), Helm chart (`deploy/helm/dark-factory/values.yaml`, `values.schema.json`, `README.md`, `tests/observability_test.yaml`).
- **Dependencies:** `opentelemetry-otlp` gets the features for HTTP. New in `Cargo.lock`: `opentelemetry-http` and `reqwest` 0.13. `reqwest` 0.12 stays next to it, because `rpi-ai` needs it (`[workspace.metadata.outdated.ignore]`).
- **Docs:** `docs/content/observability/telemetry.md`.
- **Domain model:** unchanged, no ADR.
