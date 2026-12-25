# Spec Delta

## MODIFIED Requirements

### Requirement: OTLP protocol
The supported OTLP protocols SHALL be `grpc` (default) and `http/protobuf`. Any other value of `OTEL_EXPORTER_OTLP_PROTOCOL` or of a signal's variable (`OTEL_EXPORTER_OTLP_METRICS_PROTOCOL`, `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL`, `OTEL_EXPORTER_OTLP_LOGS_PROTOCOL`) SHALL stop the process at startup with an error naming the variable.

#### Scenario: Unsupported protocol
- **WHEN** a component starts with `OTEL_EXPORTER_OTLP_PROTOCOL=http/json`
- **THEN** it exits with a non-zero status and reports the invalid `OTEL_EXPORTER_OTLP_PROTOCOL` value

#### Scenario: Export over HTTP
- **WHEN** a component runs with the `otlp` metrics exporter, `OTEL_TRACES_EXPORTER=otlp`, `OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf` and `OTEL_EXPORTER_OTLP_ENDPOINT=http://collector:4318`
- **THEN** it posts protobuf metrics to `http://collector:4318/v1/metrics` and protobuf spans to `http://collector:4318/v1/traces`, with the headers of `OTEL_EXPORTER_OTLP_HEADERS`

#### Scenario: Export over HTTPS with a private CA
- **WHEN** the endpoint is an `https` URL and the server's certificate is issued by a CA in the native root store or in the file of `SSL_CERT_FILE`
- **THEN** the export succeeds

#### Scenario: Untrusted server certificate
- **WHEN** the endpoint is an `https` URL and no trusted CA issued the server's certificate
- **THEN** no telemetry is sent, the export failure is logged, and the component keeps serving its other functions

### Requirement: OTLP protocol per signal
`OTEL_EXPORTER_OTLP_METRICS_PROTOCOL`, `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL` and `OTEL_EXPORTER_OTLP_LOGS_PROTOCOL` SHALL each override `OTEL_EXPORTER_OTLP_PROTOCOL` for their signal only.

#### Scenario: Different protocols
- **WHEN** a component runs with both signals exported over OTLP, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc` and `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL=http/protobuf`
- **THEN** metrics are exported over gRPC and spans over HTTP

### Requirement: OTLP endpoint over HTTP
When a signal is exported with `http/protobuf`, its endpoint (`OTEL_EXPORTER_OTLP_METRICS_ENDPOINT`, `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` or `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT`, else `OTEL_EXPORTER_OTLP_ENDPOINT`) SHALL start with `http://` or `https://` if it is set. Otherwise the process SHALL stop at startup with an error naming the variable.

#### Scenario: Endpoint without scheme over HTTP
- **WHEN** a component starts with traces enabled, `OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf` and `OTEL_EXPORTER_OTLP_ENDPOINT=collector:4318`
- **THEN** it exits with a non-zero status and reports the invalid `OTEL_EXPORTER_OTLP_ENDPOINT` value

#### Scenario: Endpoint without scheme over gRPC
- **WHEN** a component starts with traces enabled, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc` and `OTEL_EXPORTER_OTLP_ENDPOINT=collector:4317`
- **THEN** it starts

## ADDED Requirements

### Requirement: OTLP logs export
The control plane and gateway SHALL read `OTEL_LOGS_EXPORTER` (`otlp` or `none`, default `none`). With `otlp` they SHALL also send their log events over OTLP, with the time, the level, the target, the message and the fields. Any other value SHALL stop the process at startup with an error naming the variable. `migrate` and the sandbox runtime SHALL NOT export logs.

#### Scenario: Export over gRPC and HTTP
- **WHEN** a component with `OTEL_LOGS_EXPORTER=otlp` logs an event, once with `OTEL_EXPORTER_OTLP_PROTOCOL=grpc` and once with `http/protobuf`
- **THEN** the collector receives a log record with the message, the level and the fields, over gRPC and at `/v1/logs`

#### Scenario: Logs export off by default
- **WHEN** a component starts without `OTEL_LOGS_EXPORTER`
- **THEN** it sends no log records and opens no OTLP connection for logs

#### Scenario: Unknown logs exporter
- **WHEN** a component starts with `OTEL_LOGS_EXPORTER=loki`
- **THEN** it exits with a non-zero status and reports the invalid `OTEL_LOGS_EXPORTER` value

#### Scenario: Last events before the shutdown
- **WHEN** a component logs an event and shuts down right after it
- **THEN** the event is exported within the shutdown grace period

### Requirement: Logs export and stdout
The logs export SHALL NOT change the log on stdout. It SHALL carry the events that `RUST_LOG` lets through, except those of the libraries that do the export. A collector that does not answer SHALL NOT block or slow down the component; events that do not fit the export queue SHALL be dropped from the export only.

#### Scenario: Same events on stdout
- **WHEN** the same events are logged once with the logs export on and once with it off
- **THEN** stdout has the same lines apart from their timestamps

#### Scenario: Level
- **WHEN** a component runs with `RUST_LOG=info` and `OTEL_LOGS_EXPORTER=otlp` and logs a DEBUG and an INFO event
- **THEN** only the INFO event is exported

#### Scenario: Unreachable collector for logs
- **WHEN** the OTLP endpoint does not accept connections
- **THEN** every event is on stdout, the export failure is logged on stdout, and the failure itself is not exported

### Requirement: Trace of a log event
With tracing and the logs export enabled, a log event inside a span SHALL be exported with the trace ID and the span ID of that span. An event outside of a span SHALL have neither.

#### Scenario: Event inside a request
- **WHEN** a request handler logs an event inside the `http.request` span
- **THEN** the exported log record has the trace ID and the span ID of the exported `http.request` span

#### Scenario: Event outside of a span
- **WHEN** an event is logged while no span is active
- **THEN** the exported log record has no trace ID and no span ID
