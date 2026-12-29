---
title: Telemetry
weight: 2
---

The control plane (`dark-factory serve`) and the gateway (`dark-factory gateway`) export OpenTelemetry
metrics and, optionally, traces and logs. `migrate` and the sandbox runtime export nothing: the runtime sends its
measurements to the control plane over the agent channel (`RuntimeTiming`), and the control plane derives
the run metrics from the messages it persists.

```mermaid
flowchart LR
    runtime[Sandbox runtime] -- "agent messages incl. RuntimeTiming (mTLS, durable outbox)" --> cp[Control plane]
    cp -- "after commit" --> meters[OTel meter provider]
    gw[Gateway] --> meters
    meters -- "GET /metrics :9464" --> prom[Prometheus]
    meters -- "OTLP push (gRPC :4317 or HTTP :4318)" --> coll[OTel Collector]
    cp -- "OTLP logs (optional)" --> coll
    gw -- "OTLP logs (optional)" --> coll
```

## Configuration

Standard `OTEL_*` variables; Helm renders them from `telemetry.*` (see `deploy/helm/dark-factory/README.md`).

| Variable | Required | Default | Effect |
|----------|----------|---------|--------|
| `OTEL_METRICS_EXPORTER` | no | `prometheus` | Comma-separated list of `prometheus`, `otlp`, `none`. `none` alone disables metrics. An unknown value stops the process at startup, the error names the variable. |
| `OTEL_EXPORTER_PROMETHEUS_HOST` | no | `0.0.0.0` | Address of the scrape endpoint. |
| `OTEL_EXPORTER_PROMETHEUS_PORT` | no | `9464` | Port of `GET /metrics`, separate from all other listeners. |
| `OTEL_TRACES_EXPORTER` | no | `none` | `otlp` exports spans; `none` installs no exporter and opens no connection. |
| `OTEL_LOGS_EXPORTER` | no | `none` | `otlp` also exports the log events over OTLP, with the trace ID of the surrounding span; `none` exports nothing. stdout does not change. See [Send logs to the collector](#send-logs-to-the-collector). |
| `OTEL_TRACES_SAMPLER`, `OTEL_TRACES_SAMPLER_ARG` | no | `parentbased_always_on` | `always_on`, `always_off`, `traceidratio` (argument: ratio from 0 to 1, default 1), each also with the prefix `parentbased_`. Other values stop the process at startup. |
| `OTEL_EXPORTER_OTLP_PROTOCOL`, `OTEL_EXPORTER_OTLP_ENDPOINT`, `_HEADERS`, `_INSECURE`, `_TIMEOUT` | with `otlp` | `grpc`, no endpoint | OTLP over `grpc` (default, port 4317) or `http/protobuf` (port 4318). The signal variables `OTEL_EXPORTER_OTLP_METRICS_*`, `OTEL_EXPORTER_OTLP_TRACES_*` and `OTEL_EXPORTER_OTLP_LOGS_*` override the general variable with the same suffix for their signal only. Any other protocol value stops the process at startup, the error names the variable. Over gRPC an endpoint without scheme uses `https`; over HTTP the endpoint must start with `http://` or `https://`, otherwise the process stops at startup (the error names the variable), and `_INSECURE` is ignored. Over HTTP the signal path (`/v1/metrics`, `/v1/traces`, `/v1/logs`) is appended to the general endpoint, while a signal endpoint (`OTEL_EXPORTER_OTLP_METRICS_ENDPOINT`, `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`, `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT`) is used unchanged and needs the full path. The native root store and a private CA (`SSL_CERT_FILE`) are honoured. |
| `OTEL_METRIC_EXPORT_INTERVAL` | no | `60000` (ms) | Push interval of the `otlp` metrics exporter. |
| `OTEL_SERVICE_NAME` | no | `dark-factory-control-plane` / `dark-factory-gateway` | `service.name`. |
| `OTEL_RESOURCE_ATTRIBUTES` | no | none | Extra resource attributes. |

Every metric, span and exported log record carries the resource attributes `service.name`, `service.version` and
`service.instance.id` (pod name, else host name). `service.version` is the release version the binary was built
with, `dev` for unstamped builds. Build-time variable `DF_VERSION` (optional, default `dev`; an empty value also
gives `dev`): Bazel sets it from `--//build:version=<version>`, plain cargo with `DF_VERSION=<version> cargo build`.
`OTEL_RESOURCE_ATTRIBUTES=service.version=…` overrides it.

Export failures never affect the component; the SDK logs them at ERROR once per export interval. On shutdown
pending exports are flushed within the shutdown grace period (30 s) counted from the signal: what the
listeners did not use is left for the flush.

## Instruments

Recording is best-effort: the control plane records after the transaction that persists a message committed,
never for replayed messages, so a crash between commit and recording loses the sample. Run instruments carry
`project` (project key) and `persona` (persona handle). Prometheus renders `df.agent.turns` as `df_agent_turns_total` and appends the unit
(`df_run_duration_seconds`).

### Control plane

| Instrument | Type | Unit | Attributes | Source |
|------------|------|------|------------|--------|
| `df.runs.ended` | counter | | `project`, `persona`, `outcome` | `RunReport` |
| `df.run.duration` | histogram | s | `project`, `persona`, `outcome` | run start to `RunReport` |
| `df.agent.turns` | counter | | `project`, `persona`, `stop_reason` | `TurnEnded` |
| `df.agent.stalls` | counter | | `project`, `persona`, `model` | a turn end that stalls the task: the agent stopped without a Completion and nothing else continues it; every stall counts, also one the parent is not told of |
| `df.agent.tokens` | counter | | `project`, `persona`, `model`, `token_type` (`input`, `output`, `cache_read`, `cache_write`) | stored gateway usage records (a record that is stored twice counts once) |
| `df.minion.tokens` | counter | | `job` (`task-title`, `persona-description`, `skill-description`, `continuation-summary`), `model`, `token_type` (as `df.agent.tokens`) | stored gateway usage records of the factory minion; these tokens are not counted in `df.agent.tokens` |
| `df.minion.jobs` | counter | | `job`, `outcome` (`ok`, `failed`, `rejected_output`, `skipped`) | every factory minion job: `skipped` when the minion was off, `rejected_output` when the model's answer was empty or malformed |
| `df.continuation.summaries` | counter | | `strategy` (`mechanical`, `minion`), `source` (`stored`, `mechanical`) | continuation summaries sent in an `Assign`; `minion` with source `mechanical` means no summary was stored yet |
| `df.continuation.summary_bytes` | histogram | By | `strategy` | size of each continuation summary sent in an `Assign` (cap 64 KiB) |
| `df.continuation.dropped_entries` | histogram | | `strategy` | entries a continuation summary left out to fit the cap (0 when none) |
| `df.agent.tool_calls` | counter | | `project`, `persona`, `kind`, `origin`, `status` (`completed`, `failed`) | terminal status of a tool call |
| `df.agent.pushes` | counter | | `project`, `persona`, `target`, `status` | `PushReport` |
| `df.agent.runtime.duration` | histogram | s | `project`, `persona`, `operation`, `result` (`ok`, `error`) | `RuntimeTiming` |
| `df.agent.runtime.rejected` | counter | | `project`, `persona`, `operation` | `RuntimeTiming` with a duration of zero or more than 7 days |
| `df.agent.connections` | up-down counter | | `project`, `persona` | open agent channel streams |
| `df.agent.reconnects` | counter | | `project`, `persona` | streams of runs that had one before |
| `df.transcript.deltas` | counter | | | live text notifications published for streaming items (at most one per item every 150 ms, split below the 8,000-byte `NOTIFY` limit) |
| `df.transcript.delta_bytes` | counter | By | | text bytes in those notifications |
| `df.transcript.dropped_events` | counter | | `project`, `persona`, `reason` (`run_ended`) | runtime transcript events of an ended run that were acknowledged and not stored |
| `df.outbox.jobs` | counter | | `kind` (`pr.mark_draft`, `pr.sync`, `lifecycle_event.deliver`), `result` (`done`, `retry`, `gave_up`) | every outbox job attempt, on the leader |
| `df.lifecycle_event.deliveries` | counter | | `result` (`delivered`, `failed`, `refused`) | every lifecycle event delivery attempt; given-up deliveries are counted by `df.outbox.jobs{kind="lifecycle_event.deliver",result="gave_up"}` |
| `df.webhook.requests` | counter | | `plugin`, `outcome` (`accepted`, `unauthorized`, `not_found`, `too_large`, `invalid`, `error`) | every request to `POST /webhooks/{plugin}`; Prometheus: `df_webhook_requests_total` |
| `df.storage.size` | gauge | By | `kind` (`transcript_blob`, `artifact`, `session_snapshot`), `project` | stored content bytes per kind and project, on the leader only (see below) |
| `df.storage.table_size` | gauge | By | `table` | on-disk size (heap, TOAST and indexes) of each content table, on the leader only (see below) |

`operation` is one of `workspace_prepare`, `harness_start`, `turn`, `push`, `finalize`. `outcome`,
`stop_reason`, `kind`, `origin`, `target` and `status` are the lower-case protobuf enum names without
prefix (`end_turn`, `task_branch`); unknown numbers are `unspecified`. The `kind` of `df.outbox.jobs` is the
outbox job kind instead. `refused` means the project subscription's host is not a public address.
`plugin` of `df.webhook.requests` is the plugin name under `plugins` for a loaded plugin, or `unknown`
for any other name.

Attributes that originate from the sandbox are bounded: `model` is cut to 64 bytes and after 32 distinct
values per process further ones are `other`. `persona` is the operator-defined persona handle, read from the
database; it is not sandbox-originated and not bounded. Run ids, task keys, tool titles, repository URLs and
hosts are never attributes.

The share of stalls per persona — `df.agent.stalls` divided by the turns that ended with `end_turn` — shows
which personas and prompts need work. `df.agent.turns` carries no `model`, so per model there is only the
number of stalls:

```promql
sum by (project, persona) (rate(df_agent_stalls_total[1h]))
  / sum by (project, persona) (rate(df_agent_turns_total{stop_reason="end_turn"}[1h]))
```

`df.storage.size` and `df.storage.table_size` are observable gauges that only the leader replica reports: a
loop refreshes the cached values every 15 minutes and when the replica becomes leader, and a scrape reads the
cache without querying the database. When the replica loses leadership the cache is cleared and the gauges
report nothing. The sums read metadata columns (sizes, keys), never the content itself, and deleted tasks
contribute nothing once the purge has removed their rows. `kind` is `transcript_blob` (the blobs reached
through `blob_refs`: a blob shared by two tasks of one project counts once, shared by two projects it counts
in both), `artifact` (artifact content) or `session_snapshot` (the session snapshots of read-only workspaces).
`table` is one of `transcript_items`, `blobs`, `blob_refs`, `task_artifacts`, `task_session_states`,
`stored_blobs`, `tool_calls`, `model_usage`, `audit_log`, `image_build_logs`. Prometheus renders the
instruments as `df_storage_size_bytes` and `df_storage_table_size_bytes`.

### Gateway

| Instrument | Type | Unit | Attributes | Meaning |
|------------|------|------|------------|---------|
| `df.gateway.connections` | counter | | `decision` (`allowed`, `denied`), `reason` (deny reason or `none`) | proxy requests by final decision, counted when they end |
| `df.gateway.active_connections` | up-down counter | | | requests connected to their destination |
| `df.gateway.bytes` | counter | By | `direction` (`upstream`: sandbox to destination, `downstream`) | relayed bytes |
| `df.gateway.policy_version` | gauge | | | version of the last applied allowlist snapshot |
| `df.gateway.inference.requests` | counter | | `wire_api` (`anthropic-messages`, `openai-chat`, `openai-responses`), `status_class` (`2xx`, `4xx`, `5xx`, `error`) | model requests of the inference endpoint, counted when their response ends |
| `df.gateway.inference.duration` | histogram | s | `wire_api` | time from the request to the end of its response |
| `df.gateway.inference.usage_dropped` | counter | | | usage records dropped because the buffer was full or the control plane refused them |
| `df.gateway.mcp.calls_dropped` | counter | | | [MCP call records](../security/mcp-endpoint.md#records-and-logs) dropped because the buffer was full or the control plane refused them |

## Spans

Only with `OTEL_TRACES_EXPORTER=otlp`. Attributes never contain credentials, prompts or tool input/output.

| Span | Attributes |
|------|------------|
| `http.request` | `http.request.method`, `http.route`, `http.response.status_code` (UI and health listeners of the control plane and the gateway; the `/metrics` scrape endpoint gets no span; the span ends when the handler returns the response, so its duration is the server time up to the response headers — the streaming of the body is `http.response.body` below) |
| `http.response.body` | `http.response.body.size` (bytes sent) (from the response headers to the last byte of a non-SSE response, a child of `http.request`; the compression of the response runs on its polls and shows as its `busy_ns`, the wait for the client as `idle_ns`) |
| `agent.session` | `run_id` |
| `agent.persist_batch` | `messages` (count) |
| `gateway.connect` | `method`, `decision`, `host` (allowed requests only) |
| `<query summary>` | `db.system.name` (`postgresql`), `db.query.text` (the statement with placeholders, never bound values), `db.response.returned_rows` (one per SQL query that runs inside another span; the name is the summary `sqlx` reports, the span covers the query and is a child of the surrounding span) |
| `db.acquire` | `db.system.name` (`postgresql`) (one per wait of 1 ms or longer for a connection of the database pool inside another span; the span covers the wait and is a child of the surrounding span) |
| `transcript.load` | `transcript.items` (count of the transcript items; the run dividers of the view are not counted) (reading and folding the transcript of a task or chat page; the query spans of the read are its children) |
| `transcript.render` | `transcript.items` (count, as in `transcript.load`), `transcript.html_bytes`, `markdown.calls`, `markdown.secs`, `highlight.calls`, `highlight.secs`, `diff_line.calls`, `diff_line.secs`, `diff_word.calls`, `diff_word.secs` (rendering the transcript of a task or chat page; a tool call row renders without its content, which loads when the row is opened, so the phase attributes cover the visible messages and thoughts only; the phase times are exclusive — the highlighting inside a Markdown fence or a diff counts as highlighting only — so they add up to at most the duration of the span, and the rest is HTML building) |
| `syntax.highlight` | `syntax.name` (the name of the language table, not the file extension or fence language), `input.bytes` (DEBUG level: one per highlighted fence, file or diff side — a call of `highlight::parts` that attempts the highlighting; a text skipped before it creates no span: over 64 KiB, an unknown language, a grammar that does not load, a budget already spent —, exported only with `RUST_LOG=info,df_web=debug` or looser; a transcript can have thousands of items, so these spans exist per call, not per item) |

Spans of the runtime and trace context propagation over the agent channel are not part of this.

## How to enable tracing

1. Run an OTLP collector (gRPC on port 4317, HTTP on 4318) that Jaeger, Tempo or similar reads from.
2. Set the endpoint and enable traces, in Helm:

   ```yaml
   telemetry:
     traces:
       enabled: true
       sampler: parentbased_traceidratio
       samplerArg: '0.1'
     otlp:
       endpoint: https://otel-collector.observability.svc:4317
   ```

   or as variables: `OTEL_TRACES_EXPORTER=otlp`, `OTEL_EXPORTER_OTLP_ENDPOINT=...`.
   Over HTTP instead of gRPC: `protocol: http/protobuf` with `endpoint: http://otel-collector.observability.svc:4318`
   (or `OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf` and an `http://` or `https://` endpoint; over HTTP the
   scheme is required and `OTEL_EXPORTER_OTLP_INSECURE` is ignored).
3. Look for `service.name` `dark-factory-control-plane` and `dark-factory-gateway`.

Spans pass the same `RUST_LOG` filter as log events: `RUST_LOG=info` exports the INFO spans listed above.
The query and `db.acquire` spans are the exception: they are exported whatever `RUST_LOG` says about the
`sqlx` targets, as long as the span they belong to is exported, and enabling tracing does not change which
events the log contains. Each SQL query adds one span and each wait for a connection of 1 ms or longer adds
one, so a request that runs many queries exports many spans; the sampler decides per request (parent-based):
a request that is not sampled exports no query spans either.

## Send logs to the collector

Only with `OTEL_LOGS_EXPORTER=otlp` (Helm: `telemetry.logs.enabled: true`, which requires
`telemetry.otlp.endpoint`). The control plane and the gateway then send their log events over OTLP as
well, next to stdout: **stdout does not change**, and no log call in the code changes. `migrate` and the
sandbox runtime never export logs.

- The export carries the events `RUST_LOG` lets through, with the time the SDK observed the event (a
  `tracing` event has no timestamp of its own), the level, the target, the message and the fields. The
  events of the libraries that do the export (`opentelemetry_*`, `tonic`, `hyper`, `h2`, `tower`,
  `reqwest`, `rustls`) stay on stdout only, so the export cannot feed on itself; a slow `sqlx` query event
  is exported like any other event.
- A log event inside a span carries the trace ID and the span ID of that span, so the collector links it
  to the trace; an event outside of a span has neither. Mind the sampler: a request that is not sampled
  has the trace ID in its log events but no trace in the backend.
- A collector that does not answer never blocks or slows the component: the export queue drops what does
  not fit (stdout has every event), and export failures are logged on stdout. On shutdown the pending
  events are flushed last, after metrics and spans, within the grace period.

There are now two ways to collect the logs of these pods: the node's log agent reads stdout, and the OTLP
export sends the events to the collector. With both on, every line arrives twice — turn off one of the two
ways for these pods (keep stdout for the node agent and leave `telemetry.logs.enabled` off, or enable the
export and exclude these pods from the node agent).

## Find out why a view is slow

1. Enable tracing (above) and open the trace of the slow request in Jaeger, Tempo or similar.
2. Open its `http.request` span and look at the children:
   - one `<query summary>` span that covers most of the request: that query is the problem; `db.query.text`
     is the statement (with placeholders, never bound values) and `db.response.returned_rows` its row count;
   - many query spans: the view runs too many queries;
   - a high `db.response.returned_rows`: the query returns more rows than the view needs;
   - a `db.acquire` span: the request waited for a connection of the pool, which is busy.
3. For a task or chat page, compare the children with the duration of `http.request`:
   - `transcript.load` covers reading and folding the transcript, `transcript.items` its item count; the
     query spans below it show the database time;
   - `transcript.render` covers rendering it, `transcript.html_bytes` the size of the HTML. Its phase
     attributes say where the render time went: `markdown.secs` (Markdown), `highlight.secs` (syntax
     highlighting), `diff_line.secs` and `diff_word.secs` (line and word diff), each with its `*.calls`
     count. The times are exclusive — highlighting inside a fence or a diff counts only as highlighting —
     so whatever of the span's duration they do not cover is HTML building. A tool call row renders
     without its content, so these attributes cover the visible messages and thoughts only; the content
     of a row is rendered by the request that loads it when the row is opened, whose own `http.request`
     span (route `/tasks/{key}/tool-calls/{item}` or `/chats/{key}/tool-calls/{item}`) carries the
     `syntax.highlight` spans of that content below it;
   - `http.response.body` covers the streaming of the response body, `http.response.body.size` the
     bytes sent; the compression runs on its polls and shows as its `busy_ns`, the wait for the
     client as `idle_ns`. `http.request` ends when the handler returns the response, so the server
     time without the sending is `http.request` itself, and a slow client lengthens
     `http.response.body`, not `http.request`;
   - the time of `http.request` that neither child covers is the rest of the page.
4. Every span carries `busy_ns` and `idle_ns`: the wall-clock time the span was entered — on an
   overloaded node this includes waiting for a CPU core — and the time it was open but not entered.
   A span entered on each poll of a stream shows working and waiting time separately; for the
   synchronous render spans `busy_ns` is the interesting one.
5. If `highlight.secs` is large, restart the control plane with `RUST_LOG=info,df_web=debug` and look at the
   `syntax.highlight` spans below `transcript.render` (and below the `http.request` span of a load of a
   tool call row, for its content): `syntax.name` is the language (the name of the language table,
   not the extension or fence language the agent wrote) and `input.bytes` the size of the highlighted text,
   so the slow language and the oversized blocks show directly. At the default level these spans are
   disabled and cost nothing.
