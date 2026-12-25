# Spec Delta

## MODIFIED Requirements

### Requirement: Telemetry values
The chart SHALL expose `telemetry.metrics.exporters` (list of `prometheus` and `otlp`, default `[prometheus]`; empty disables metrics), `telemetry.metrics.port` (default `9464`), `telemetry.traces.enabled` (default `false`), `.sampler`, `.samplerArg`, and `telemetry.otlp.endpoint`, `.protocol` (`grpc`, the default, or `http/protobuf`), `.insecure` and `.headersSecret`. The values schema SHALL reject any other `telemetry.otlp.protocol`.

#### Scenario: Unsupported OTLP protocol
- **WHEN** the chart is rendered with `telemetry.otlp.protocol: http/json`
- **THEN** rendering fails schema validation

#### Scenario: OTLP over HTTP
- **WHEN** the chart is rendered with `telemetry.traces.enabled: true`, `telemetry.otlp.protocol: http/protobuf` and `telemetry.otlp.endpoint: https://otel.example.org:4318`
- **THEN** control plane and gateway have `OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf` and that endpoint

## ADDED Requirements

### Requirement: OTLP values over HTTP
With `telemetry.otlp.protocol: http/protobuf` the values schema SHALL reject a `telemetry.otlp.endpoint` that is set and does not start with `http://` or `https://`, and SHALL reject `telemetry.otlp.insecure: true`.

#### Scenario: Endpoint without scheme
- **WHEN** the chart is rendered with `telemetry.otlp.protocol: http/protobuf` and `telemetry.otlp.endpoint: otel.example.org:4318`
- **THEN** rendering fails schema validation

#### Scenario: Insecure flag over HTTP
- **WHEN** the chart is rendered with `telemetry.otlp.protocol: http/protobuf`, `telemetry.otlp.endpoint: http://otel.example.org:4318` and `telemetry.otlp.insecure: true`
- **THEN** rendering fails schema validation
