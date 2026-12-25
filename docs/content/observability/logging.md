---
title: Logging
weight: 1
---

All components (control plane `serve`, `migrate`, `gateway`, and the sandbox runtime `factory-agent run`)
share the same two settings.

| Variable | Required | Default | Effect |
|----------|----------|---------|--------|
| `DF_LOG_FORMAT` | no | `text` | `text`: human-readable lines. `json`: one JSON object per line with `timestamp`, `level`, `target` and `fields` (`fields.message` is the message). Also available as `--log-format`. An unknown value makes the process exit with an error naming the variable. |
| `RUST_LOG` | no | `info` | Log level in `EnvFilter` syntax (`info`, `debug`, `info,df_web=debug`). Unset, empty or invalid values log at `info`; an invalid value also logs a warning naming `RUST_LOG`. |

Clap usage errors are printed to stderr as plain text in both formats.

The control plane and the gateway can additionally send their log events to an OTel collector, with the
trace ID of the surrounding span; stdout does not change. See
[Send logs to the collector](telemetry.md#send-logs-to-the-collector).

## Per-component levels

| Component | Level source |
|-----------|--------------|
| Control plane, migrate | `RUST_LOG` (Helm: `controlPlane.logLevel`) |
| Gateway | `RUST_LOG` (Helm: `gateway.logLevel`) |
| Sandbox runtime | instance config `sandbox.logLevel` (default `info`), set by the control plane as the sandbox's `RUST_LOG` |

The control plane sets `DF_LOG_FORMAT` in every sandbox to its own effective format. Helm values:
`logging.format` (all components), see `deploy/helm/dark-factory/README.md`.

## Sandbox session events

`factory-agent` logs the session at INFO so a run can be followed from the pod log: run assigned,
harness started, harness session ready, prompt received, turn started, user message delivered, tool
call (`title`, `kind`, `origin`, `input`), tool call status changed, plan updated, turn ended, notices
(WARN for warning and error notices), push reports and the run report.

- `input` is the tool's raw input cut to 512 bytes (`input_truncated=true` when cut). Operators who
  cannot accept tool input in logs set `sandbox.logLevel: warn`.
- Agent message and thought chunks are logged at DEBUG only.
- Tool output, tool content, prompt content and credentials are never logged.

## Gateway inference logs

When a model provider answers with an error status (4xx or 5xx), the gateway logs one WARN per
request — `model provider answered with an error` for a sandbox run, `minion model provider
answered with an error` for a minion call — with the fields `status`, `host` (the upstream host),
`provider_request_id` (the provider's `x-request-id`, `mistral-correlation-id` or `request-id`
header, when present) and `excerpt` (the error body, capped at 1 KiB and cut on a character
boundary), plus `run_id` (run path) or `minion_job` and `minion_task_id` (minion path). The
sandbox still receives the provider's status and complete body unchanged, and a minion call's
gRPC status never carries the upstream body. Request headers and the provider credential are
never logged. An unserved inference path and a wire API the provider does not offer are logged as
WARN (`inference path not served`, `wire API not offered by the provider`) although the sandbox
gets a 404. A `mistral-vibe` run on a provider of kind `mistral` makes two such requests at
start — the managed-config fetch (`<inference endpoint>/api/v1/code/managed-config`) and the
model-card fetch (`<inference endpoint>/v1/models/<model>`) — which the gateway answers with 404
and logs as warnings; Vibe continues without them (see
[Run a persona with Mistral Vibe](../using/mistral-vibe.md)).
