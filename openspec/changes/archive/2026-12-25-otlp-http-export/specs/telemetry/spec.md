# Spec Delta

## MODIFIED Requirements

### Requirement: OTLP protocol
The supported OTLP protocols SHALL be `grpc` (default) and `http/protobuf`. Any other value of `OTEL_EXPORTER_OTLP_PROTOCOL`, `OTEL_EXPORTER_OTLP_METRICS_PROTOCOL` or `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL` SHALL stop the process at startup with an error naming the variable.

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

## ADDED Requirements

### Requirement: OTLP protocol per signal
`OTEL_EXPORTER_OTLP_METRICS_PROTOCOL` and `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL` SHALL each override `OTEL_EXPORTER_OTLP_PROTOCOL` for their signal only.

#### Scenario: Different protocols
- **WHEN** a component runs with both signals exported over OTLP, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc` and `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL=http/protobuf`
- **THEN** metrics are exported over gRPC and spans over HTTP

### Requirement: OTLP endpoint over HTTP
When a signal is exported with `http/protobuf`, its endpoint (`OTEL_EXPORTER_OTLP_METRICS_ENDPOINT` or `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`, else `OTEL_EXPORTER_OTLP_ENDPOINT`) SHALL start with `http://` or `https://` if it is set. Otherwise the process SHALL stop at startup with an error naming the variable.

#### Scenario: Endpoint without scheme over HTTP
- **WHEN** a component starts with traces enabled, `OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf` and `OTEL_EXPORTER_OTLP_ENDPOINT=collector:4318`
- **THEN** it exits with a non-zero status and reports the invalid `OTEL_EXPORTER_OTLP_ENDPOINT` value

#### Scenario: Endpoint without scheme over gRPC
- **WHEN** a component starts with traces enabled, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc` and `OTEL_EXPORTER_OTLP_ENDPOINT=collector:4317`
- **THEN** it starts
