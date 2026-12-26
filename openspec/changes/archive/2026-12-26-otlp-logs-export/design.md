# Design

## Context

Read in the code of this repository and in the source of `opentelemetry-appender-tracing`, `opentelemetry_sdk` and `opentelemetry-otlp` 0.33.1. Nothing was run yet.

- `crates/df-telemetry/src/logging.rs` builds the subscriber from the log layer and `ExtraLayers`. The layers in `ExtraLayers::rust_log` get the `RUST_LOG` filter, each for itself (`sql-query-spans`, D2).
- `crates/df-telemetry/src/otel.rs` has a protocol and an endpoint check per signal and builds the exporters with an explicit protocol (`otlp-http-export`, D2 and D3).
- `opentelemetry-appender-tracing` has a layer that turns each `tracing` event into a log record. It needs no feature for that.
- The SDK's logger adds the trace ID and the span ID of the current OpenTelemetry context to a record that has none. The span layer makes an entered span the current context (context activation is on by default), so no further code is needed. Verified by `log_events_carry_the_trace_context_of_their_span` (task 2.2): the exported record carries the IDs of the exported span, and an event outside of a span has neither.
- The SDK's batch processor for logs exports from a thread of its own, holds 2,048 events by default and drops what does not fit. `OTEL_BLRP_*` changes that.

## Goals / Non-Goals

**Goals:**
- Logs in the same backend as traces and metrics, linked by the trace ID.
- No change to stdout and to the log calls in the code.

**Non-Goals:**
- Logs of sandboxes and `migrate`, a level of its own, span fields on log events: rejected (proposal).

## Decisions

### D1: The bridge layer of the library

`Telemetry` builds an `SdkLoggerProvider` with the batch processor and the resource of the other signals, and hands out `logs_layer()` next to `trace_layer()`. `main.rs` adds it to `ExtraLayers::rust_log`. The exporter comes from a function like `span_exporter`, with the protocol of the signal set explicitly.

Alternatives:
- A collector that reads stdout: works today without any change and stays possible, but gives no trace ID.
- A layer of our own: rejected, the library does the same.

### D2: Settings like the other signals

`OTEL_LOGS_EXPORTER` accepts `otlp` and `none` (default), like `OTEL_TRACES_EXPORTER`. `OTEL_EXPORTER_OTLP_LOGS_PROTOCOL` and `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT` go through the existing checks. The default differs from the OpenTelemetry specification (`otlp`) on purpose, for the same reason as for traces: an installation without a collector must not log export errors.

### D3: No export of the export's own events

An event of the exporter that is exported again would cause the next one. The logs layer therefore leaves out the targets in `EXPORT_TARGETS`, as the span layer does, and in addition `rustls`: with HTTP the client runs on a thread of its own, where the SDK's own protection does not apply, and at `RUST_LOG=debug` `rustls` logs each handshake. All these events stay on stdout.

The `sqlx` targets, which the span layer leaves out, stay in: a slow query is a log event.

### D4: Logs are flushed last

`Telemetry::shutdown` flushes metrics, then spans, then logs, all within the existing grace period. A warning about a failed flush of metrics or spans can then still be exported.

Errors before the subscriber is installed, such as an invalid telemetry configuration, are only on stdout.

### D5: One Helm value

`telemetry.logs.enabled` renders `OTEL_LOGS_EXPORTER=otlp`, else `none`, like `telemetry.traces.enabled`. The schema requires `telemetry.otlp.endpoint` with it. The name does not collide with `logging.format`, which stays the setting for stdout.

## Risks / Trade-offs

- [An agent on the node already collects stdout, so each line arrives twice] → Documented: turn off one of the two ways for these pods.
- [A request that is not sampled has a trace ID in its log events, but no trace in the backend] → Documented with the sampler.
- [Many events at `RUST_LOG=debug`] → The queue drops what does not fit; stdout has every event.
- [Loss of the last events when the process is killed] → Accepted; stdout has them.
