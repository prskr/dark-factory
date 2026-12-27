# telemetry Specification

## Purpose
Defines the OpenTelemetry metrics and the optional traces and exported logs that the control plane and gateway produce, how operators select exporters (Prometheus scrape, OTLP push, none), and how run metrics from untrusted sandboxes are recorded without loss and without unbounded cardinality.

## Requirements

### Requirement: Metrics exporter selection
The control plane and gateway SHALL read `OTEL_METRICS_EXPORTER` as a comma-separated list of `prometheus`, `otlp` and `none`. The default is `prometheus`. `none` alone SHALL disable metrics. An unknown value SHALL stop the process at startup with an error naming the variable.

#### Scenario: Pull and push together
- **WHEN** the gateway starts with `OTEL_METRICS_EXPORTER=prometheus,otlp`
- **THEN** it serves `/metrics` and pushes the same instruments over OTLP

#### Scenario: Metrics disabled
- **WHEN** a component starts with `OTEL_METRICS_EXPORTER=none`
- **THEN** it opens no metrics port and sends no metrics

#### Scenario: Unknown exporter
- **WHEN** a component starts with `OTEL_METRICS_EXPORTER=statsd`
- **THEN** it exits with a non-zero status and reports the invalid `OTEL_METRICS_EXPORTER` value

### Requirement: Prometheus scrape endpoint
With `prometheus` selected the component SHALL serve the Prometheus text format at `GET /metrics` on `OTEL_EXPORTER_PROMETHEUS_HOST` (default `0.0.0.0`) and `OTEL_EXPORTER_PROMETHEUS_PORT` (default `9464`), a port separate from all other listeners.

#### Scenario: Default scrape endpoint
- **WHEN** the control plane starts without `OTEL_METRICS_EXPORTER`
- **THEN** `GET /metrics` on port 9464 returns metrics in the Prometheus text format and no OTLP connection is attempted

### Requirement: OTLP metrics push
With `otlp` selected the component SHALL push metrics periodically over OTLP, configured through the standard `OTEL_EXPORTER_OTLP_*` variables (endpoint, protocol, headers, insecure, timeout) and `OTEL_METRIC_EXPORT_INTERVAL` (default 60 s). Export failures SHALL NOT affect the component's other functions.

#### Scenario: Collector unreachable
- **WHEN** `otlp` is selected and the OTLP endpoint does not accept connections
- **THEN** the component keeps serving its other functions and logs the export failure at ERROR at most once per export interval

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

### Requirement: Optional tracing
Tracing SHALL be disabled unless `OTEL_TRACES_EXPORTER=otlp` is set; the default and `none` SHALL install no trace exporter and open no connection. When enabled, the control plane and gateway SHALL export their spans over OTLP using the standard `OTEL_EXPORTER_OTLP_*` variables and SHALL honour `OTEL_TRACES_SAMPLER` and `OTEL_TRACES_SAMPLER_ARG` (default `parentbased_always_on`). An invalid sampler or sampler argument SHALL stop the process at startup with an error naming the variable.

#### Scenario: Tracing off by default
- **WHEN** the control plane starts without `OTEL_TRACES_EXPORTER`
- **THEN** no trace data is exported and no OTLP connection is opened for traces

#### Scenario: Tracing enabled with sampling
- **WHEN** the control plane runs with `OTEL_TRACES_EXPORTER=otlp`, `OTEL_TRACES_SAMPLER=traceidratio` and `OTEL_TRACES_SAMPLER_ARG=0.1`
- **THEN** about 10 % of agent channel batch spans are exported

### Requirement: Span coverage
With tracing enabled, spans SHALL exist at least for each HTTP request to the UI and health endpoints (the `/metrics` scrape endpoint gets no span), each agent channel session, each persisted agent message batch and each gateway proxy connection. Span attributes SHALL NOT contain credentials, prompt content or tool input/output.

#### Scenario: Batch span
- **WHEN** tracing is enabled and the control plane persists an agent message batch
- **THEN** an exported span for the batch carries the message count and no message content

### Requirement: Resource attributes
Every exported metric and span SHALL carry `service.name` (`dark-factory-control-plane` or `dark-factory-gateway`), `service.version` (the binary version) and `service.instance.id` (pod name when available, otherwise host name). Attributes from `OTEL_RESOURCE_ATTRIBUTES` SHALL be added, and `OTEL_SERVICE_NAME` SHALL override `service.name`. With the Prometheus exporter, `service.instance.id` SHALL be a label on every series; the other resource attributes are exposed on `target_info`.

#### Scenario: Two replicas
- **WHEN** two control plane replicas export metrics
- **THEN** their series differ by `service.instance.id`

### Requirement: Best-effort run metrics
The control plane SHALL record run metrics from agent messages at most once per message: only after the transaction that persists the message commits, and never for a message dropped as already persisted. Recording is best-effort: observations not yet recorded when a control plane process stops are lost and SHALL NOT be requested again from the runtime. The attributes every run metric carries are defined in "Run attribution attributes".

#### Scenario: Replayed batch
- **WHEN** a runtime reconnects and replays a `TurnEnded` event that was already persisted
- **THEN** `df.agent.turns` is not incremented again

#### Scenario: Failed transaction
- **WHEN** persisting a batch containing a `RunReport` fails and the transaction rolls back
- **THEN** `df.runs.ended` is unchanged until the batch is persisted on a later attempt

#### Scenario: Control plane stops after commit
- **WHEN** a control plane process stops after committing a batch with a `RuntimeTiming` but before recording it
- **THEN** the sequence stays acknowledged, the runtime does not resend the message and the sample is missing from `df.agent.runtime.duration`

### Requirement: Run and turn instruments
The control plane SHALL record:

| Instrument | Type | Attributes | Source |
|------------|------|------------|--------|
| `df.runs.ended` | counter | `outcome` | `RunReport` |
| `df.run.duration` | histogram (s) | `outcome` | run start to `RunReport` |
| `df.agent.turns` | counter | `stop_reason` | `TurnEnded` |
| `df.agent.tokens` | counter | `model`, `token_type` | stored gateway usage records |

`token_type` is one of `input`, `output`, `cache_read`, `cache_write`.

#### Scenario: Token usage
- **WHEN** a gateway usage record `{model: "claude-sonnet-5-5", input: 100, output: 20}` is stored
- **THEN** `df.agent.tokens` increases by 100 for `token_type=input` and by 20 for `token_type=output` with `model=claude-sonnet-5-5`

#### Scenario: Duplicate record
- **WHEN** a usage record with an already stored request ID arrives again
- **THEN** `df.agent.tokens` does not change

### Requirement: Tool, push and runtime instruments
The control plane SHALL record:

| Instrument | Type | Attributes | Source |
|------------|------|------------|--------|
| `df.agent.tool_calls` | counter | `kind`, `origin`, `status` | each terminal status update of a tool call |
| `df.agent.pushes` | counter | `target`, `status` | `PushReport` |
| `df.agent.runtime.duration` | histogram (s) | `operation`, `result` | `RuntimeTiming` |

A terminal status is `completed` or `failed`.

#### Scenario: Tool call counted once
- **WHEN** a tool call reports `in_progress` and then `completed`
- **THEN** `df.agent.tool_calls{status="completed"}` increases by one and nothing is recorded for `in_progress`

### Requirement: Connection instruments
The control plane SHALL record `df.agent.connections` (up-down counter of open agent channel streams) and `df.agent.reconnects` (counter of `Hello` messages for a run that already had a stream).

#### Scenario: Reconnect
- **WHEN** a runtime's stream drops and it reconnects for the same run
- **THEN** `df.agent.reconnects` increases by one and `df.agent.connections` returns to its previous value

### Requirement: Bounded attributes from untrusted input
Attribute values that originate from a sandbox SHALL be limited to the protobuf enum names of the field (unknown numbers recorded as `unspecified`), except `model`. `model` SHALL be truncated to 64 bytes, and after 32 distinct values per process further values SHALL be recorded as `other`. Run ids, task keys, tool titles, repository URLs and host names SHALL NOT be metric attributes.

#### Scenario: Model id flood
- **WHEN** runs report 100 distinct model ids
- **THEN** `df.agent.tokens` has at most 33 distinct `model` values

### Requirement: Implausible runtime durations
`RuntimeTiming` durations that are zero, or larger than 7 days, SHALL NOT be recorded in `df.agent.runtime.duration`; they SHALL be counted in `df.agent.runtime.rejected` instead.

#### Scenario: Absurd duration
- **WHEN** a `RuntimeTiming` reports 30 days
- **THEN** it is not recorded in `df.agent.runtime.duration` and `df.agent.runtime.rejected` increases by one

### Requirement: Gateway metrics
The gateway SHALL record `df.gateway.connections` (counter; `decision` = `allowed` or `denied`, `reason` = the deny reason enum or `none`), `df.gateway.active_connections` (up-down counter), `df.gateway.bytes` (counter; `direction` = `upstream` or `downstream`) and `df.gateway.policy_version` (gauge; the last applied allowlist version). Destination hosts SHALL NOT be attributes.

#### Scenario: Denied CONNECT
- **WHEN** a sandbox issues a CONNECT to a host that is not allowlisted
- **THEN** `df.gateway.connections{decision="denied"}` increases by one

### Requirement: Telemetry shutdown
On a shutdown signal the control plane and gateway SHALL flush pending OTLP metrics and spans within the existing shutdown grace period and SHALL NOT delay shutdown beyond it when the collector is unreachable. The grace period counts from the signal and is shared with draining the listeners; the flush gets the time that is left.

#### Scenario: Flush on shutdown
- **WHEN** the control plane receives SIGTERM with OTLP metrics enabled and a reachable collector
- **THEN** the collector receives a final export before the process exits

### Requirement: Service version value
The `service.version` resource attribute SHALL be the release version the binary was built with, or `dev` for a binary built without a version. A `service.version` set in `OTEL_RESOURCE_ATTRIBUTES` SHALL override it, as for every resource attribute from that variable.

#### Scenario: Release build
- **WHEN** the control plane from release `2026.11.0` exports metrics
- **THEN** `target_info` carries `service_version="2026.11.0"`

#### Scenario: Dev build
- **WHEN** a control plane built with plain `cargo build` exports metrics
- **THEN** `target_info` carries `service_version="dev"`

#### Scenario: Operator override
- **WHEN** the control plane from release `2026.11.0` runs with `OTEL_RESOURCE_ATTRIBUTES=service.version=custom`
- **THEN** `target_info` carries `service_version="custom"`

### Requirement: Inference metrics
The gateway SHALL record `df.gateway.inference.requests` (counter; `wire_api`, `status_class` = `2xx`, `4xx`, `5xx` or `error`), `df.gateway.inference.duration` (histogram, s; `wire_api`) and `df.gateway.inference.usage_dropped` (counter). Models, hosts and runs SHALL NOT be attributes.

#### Scenario: Upstream rate limit
- **WHEN** an upstream answers a chat completion with 429
- **THEN** `df.gateway.inference.requests{wire_api="openai-chat",status_class="4xx"}` increases by one

### Requirement: Run attribution attributes
Every run-scoped instrument of the control plane SHALL carry `project` (the project key) and `persona` (the persona handle, not the display name or the persona id), both read from the database. Run-scoped are the instruments of "Run and turn instruments", "Tool, push and runtime instruments" and "Connection instruments", plus `df.agent.runtime.rejected` and `df.transcript.dropped_events`. Gateway and minion instruments SHALL NOT carry `persona`.

#### Scenario: Run ended with persona
- **WHEN** a run of persona `implementer` in project `DF` ends with outcome `completed`
- **THEN** `df.runs.ended{project="DF",persona="implementer",outcome="completed"}` increases by one

#### Scenario: Reconnect with persona
- **WHEN** a runtime of a run of persona `reviewer` in project `DF` reconnects
- **THEN** `df.agent.reconnects{project="DF",persona="reviewer"}` increases by one and `df.agent.connections{project="DF",persona="reviewer"}` returns to its previous value

#### Scenario: Renamed handle
- **WHEN** an operator changes the handle of persona `reviewer` to `critic` and a new run of that persona ends
- **THEN** the new sample carries `persona="critic"` and earlier samples keep `persona="reviewer"`

### Requirement: Token attribution
`df.agent.tokens` SHALL carry `project` and `persona` as defined in "Run attribution attributes". The control plane SHALL resolve them from the run of a usage record when it stores the record; the gateway SHALL NOT send them. If the run no longer exists when the attributes are resolved, the tokens SHALL NOT be recorded.

#### Scenario: Token usage with persona
- **WHEN** a gateway usage record `{model: "claude-sonnet-5-5", input: 100}` for a run of persona `reviewer` in project `DF` is stored
- **THEN** `df.agent.tokens{project="DF",persona="reviewer",model="claude-sonnet-5-5",token_type="input"}` increases by 100

#### Scenario: Run deleted before resolution
- **WHEN** a usage record is stored and its run is deleted before the control plane resolves project and persona
- **THEN** `df.agent.tokens` does not change and the control plane logs that the tokens were not counted

### Requirement: Storage size instruments
The leader control plane SHALL report the gauges `df.storage.size` (unit By, attributes `kind` and `project`: stored content bytes, `kind` one of `transcript_blob`, `artifact`, `session_snapshot`) and `df.storage.table_size` (unit By, attribute `table`: on-disk size of each content table). Other replicas SHALL NOT report them.

#### Scenario: Artifacts of one project
- **WHEN** project `DF` holds artifacts of 3 MiB in total and the values were refreshed
- **THEN** the scrape on port 9464 shows `df_storage_size_bytes{kind="artifact",project="DF"}` with 3145728

#### Scenario: Non-leader replica
- **WHEN** Prometheus scrapes a replica that is not the leader
- **THEN** the scrape contains no `df_storage_size_bytes` and no `df_storage_table_size_bytes`

### Requirement: Storage sizes refreshed periodically
The storage gauges SHALL be computed by a query every 15 minutes and when a replica becomes leader, and a scrape SHALL return the last computed values without querying the database.

#### Scenario: Scrape between refreshes
- **WHEN** Prometheus scrapes every 30 seconds
- **THEN** the database runs the storage query at most once per 15 minutes

#### Scenario: Purge shrinks the value
- **WHEN** the purge removes 2 MiB of artifacts of project `DF`
- **THEN** within 15 minutes `df_storage_size_bytes{kind="artifact",project="DF"}` is 2 MiB lower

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

### Requirement: SQL query spans
With tracing enabled, each SQL query that the control plane runs inside a span SHALL be exported as a child of that span. The query span SHALL cover the time from the start to the end of the query and carry the SQL text and the number of rows returned. It SHALL NOT contain bound values. A query that runs outside of a span SHALL get no span.

#### Scenario: Queries of a view
- **WHEN** tracing is enabled and a request to the UI runs two SQL queries, one after the other
- **THEN** the `http.request` span has two child spans, each with the text, the row count and the duration of its query, and the second one starts after the first one ends

#### Scenario: Bound values
- **WHEN** a query with a bound value runs inside a span
- **THEN** its span contains the placeholder (`$1`) and not the value

#### Scenario: Query outside of a span
- **WHEN** a background loop runs a query while no span is active
- **THEN** no span is exported for the query

#### Scenario: Request that is not sampled
- **WHEN** the sampler drops the span of a request
- **THEN** no spans are exported for the queries of that request

### Requirement: Connection wait spans
With tracing enabled, a wait of 1 ms or longer for a connection of the database pool inside a span SHALL be exported as a child of that span that covers the wait.

#### Scenario: Busy pool
- **WHEN** every connection of the pool is in use and a request waits 50 ms for one before its query runs
- **THEN** the `http.request` span has a child span of about 50 ms for the wait, which ends before the query span starts

#### Scenario: Free connection
- **WHEN** a connection is available in less than 1 ms
- **THEN** no span is exported for the wait

### Requirement: Query spans and the log
The spans of queries and connection waits SHALL be exported whatever `RUST_LOG` says about the targets of `sqlx`, as long as the span they belong to is exported. Enabling tracing SHALL NOT change which events the log contains.

#### Scenario: Default log level
- **WHEN** tracing is enabled, `RUST_LOG` is unset and a request runs a query of less than 1 s
- **THEN** the query span is exported and the log has no line for the query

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

### Requirement: Stall counter
The control plane SHALL count each stall (`task-delegation`, "Stalled child") in the counter `df.agent.stalls`, also when the parent is not told of it. The counter SHALL carry `project` and `persona` as defined in "Run attribution attributes", and `model`, the model of the run's persona, bounded as in "Bounded attributes from untrusted input".

#### Scenario: Stall counted
- **WHEN** a task of persona `implementer`, which uses model `claude-sonnet-5-5`, stalls in project `DF`
- **THEN** `df.agent.stalls{project="DF",persona="implementer",model="claude-sonnet-5-5"}` increases by one

#### Scenario: Stall that the parent is not told of
- **WHEN** a task stalls for the third time in a row, or while its parent is Done
- **THEN** `df.agent.stalls` increases by one

#### Scenario: Turn end without a stall
- **WHEN** the turn of a task ends while its blocking question is pending
- **THEN** `df.agent.stalls` does not change
