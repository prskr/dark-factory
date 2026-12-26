# Spec Delta

## MODIFIED Requirements

### Requirement: Telemetry values
The chart SHALL expose `telemetry.metrics.exporters` (list of `prometheus` and `otlp`, default `[prometheus]`; empty disables metrics), `telemetry.metrics.port` (default `9464`), `telemetry.traces.enabled` (default `false`), `.sampler`, `.samplerArg`, `telemetry.logs.enabled` (default `false`), and `telemetry.otlp.endpoint`, `.protocol` (`grpc`, the default, or `http/protobuf`), `.insecure` and `.headersSecret`. The values schema SHALL reject any other `telemetry.otlp.protocol`.

#### Scenario: Unsupported OTLP protocol
- **WHEN** the chart is rendered with `telemetry.otlp.protocol: http/json`
- **THEN** rendering fails schema validation

#### Scenario: OTLP over HTTP
- **WHEN** the chart is rendered with `telemetry.traces.enabled: true`, `telemetry.otlp.protocol: http/protobuf` and `telemetry.otlp.endpoint: https://otel.example.org:4318`
- **THEN** control plane and gateway have `OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf` and that endpoint

### Requirement: OTLP endpoint required
When no `telemetry.otlp.endpoint` is set, the values schema SHALL reject selecting the `otlp` exporter, enabling traces and enabling logs; with an endpoint all three are valid.

#### Scenario: OTLP without endpoint
- **WHEN** the chart is rendered with `telemetry.traces.enabled: true` and no endpoint
- **THEN** rendering fails schema validation

#### Scenario: Logs without endpoint
- **WHEN** the chart is rendered with `telemetry.logs.enabled: true` and no endpoint
- **THEN** rendering fails schema validation

### Requirement: Telemetry wiring
The chart SHALL render the telemetry values as the standard `OTEL_*` variables on the control plane and gateway containers. `telemetry.otlp.headersSecret` SHALL name an existing Secret whose `headers` key becomes `OTEL_EXPORTER_OTLP_HEADERS`.

#### Scenario: Defaults
- **WHEN** the chart is rendered with default values
- **THEN** control plane and gateway have `OTEL_METRICS_EXPORTER=prometheus`, `OTEL_TRACES_EXPORTER=none`, `OTEL_LOGS_EXPORTER=none` and a `metrics` container port 9464

#### Scenario: OTLP with auth headers
- **WHEN** the chart is rendered with `telemetry.metrics.exporters: [otlp]`, an endpoint and `telemetry.otlp.headersSecret: otel-auth`
- **THEN** `OTEL_EXPORTER_OTLP_HEADERS` is read from Secret `otel-auth`, key `headers`, and no `metrics` port is exposed

#### Scenario: Logs enabled
- **WHEN** the chart is rendered with `telemetry.logs.enabled: true` and an endpoint
- **THEN** control plane and gateway have `OTEL_LOGS_EXPORTER=otlp`
