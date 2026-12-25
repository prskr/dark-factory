# Proposal

## Why

Metrics and traces of the control plane and the gateway reach an OpenTelemetry collector over OTLP, but logs do not. An operator who uses Grafana cannot go from a log line to the trace of the same request, because the lines on stdout have no trace ID.

## What Changes

- **Export of logs over OTLP:** with `OTEL_LOGS_EXPORTER=otlp` the control plane and the gateway also send their log events over OTLP. The default is `none`.
- **Stdout stays:** format, level and content of the log on stdout do not change, whether the export is on or off.
- **Same events:** the export has the events that `RUST_LOG` lets through to stdout, without the events of the libraries that do the export.
- **Trace ID:** an event inside a span carries the trace ID and the span ID when tracing is on.
- **Same connection settings:** protocol, endpoint, headers and timeout come from the general `OTEL_EXPORTER_OTLP_*` variables, or from their `LOGS` variants. The rules for the protocol and the endpoint are those of the other signals.
- **Helm:** new value `telemetry.logs.enabled` (default `false`). It needs `telemetry.otlp.endpoint`.

Not breaking: with default values nothing changes. One new check: an unsupported value of `OTEL_EXPORTER_OTLP_LOGS_PROTOCOL`, which was ignored so far, stops the process at startup.

Out of scope:
- **Logs of the sandboxes and of `migrate`:** rejected, as for metrics and traces. They stay on stdout only.
- **Turning off stdout:** rejected. It is the log that works without a collector, and the only one with errors before the export starts.
- **The trace ID in the lines on stdout:** rejected, stdout does not change.
- **Fields of the surrounding spans on each exported event** (for example `run_id` of `agent.session`): rejected for now. The library marks this as experimental, and the trace shows them.
- **A log level of its own for the export:** rejected. `RUST_LOG` applies to both.
- **TD-20, TD-127** (`deploy/helm/dark-factory/values.yaml`): this change does not touch the values those entries are about.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `telemetry`: new requirements for the export of logs; "OTLP protocol", "OTLP protocol per signal" and "OTLP endpoint over HTTP" include logs.
- `helm-deployment`: "Telemetry values", "OTLP endpoint required" and "Telemetry wiring" include `telemetry.logs.enabled`.

## Impact

- **Code:** `crates/df-telemetry` (settings, exporter, layer, shutdown), `crates/dark-factory/src/main.rs` (installs the layer), Helm chart (`values.yaml`, `values.schema.json`, `templates/_helpers.tpl`, `README.md`, `tests/observability_test.yaml`).
- **Dependencies:** one new in the workspace: `opentelemetry-appender-tracing` 0.33, which turns `tracing` events into log records. `opentelemetry`, `opentelemetry_sdk` and `opentelemetry-otlp` get the feature `logs`.
- **Security:** the events that are on stdout also reach the collector. The rules for the content of the log (spec `logging`) apply unchanged, so no new kind of data leaves the pod.
- **Docs:** `docs/content/observability/telemetry.md` and `docs/content/observability/logging.md`.
- **Domain model:** unchanged, no ADR.
