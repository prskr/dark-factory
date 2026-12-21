---
title: Inference endpoint
weight: 3
---

Harnesses reach their model provider only through the gateway's inference endpoint. The endpoint
holds the provider credential, so no model credential exists in a sandbox, and it measures the token
usage of every request. The same listener serves the [Git proxy](git-proxy.md).

```mermaid
flowchart LR
  H["Harness<br/>(sandbox)"] -- "https://gateway:8443/inference/v1/messages<br/>placeholder key" --> E["Inference endpoint"]
  E -- "source IP → run → model provider" --> E
  E -- "provider credential, streamed" --> M["Model provider"]
  E -- "usage records, batched" --> CP["Control plane"]
```

## Endpoint and caller

The endpoint serves `https://<gateway>:8443/inference/` with a certificate of the instance CA.
The path after `/inference` is the path of the upstream API. It identifies the run by the source
pod IP and answers `403` for an unknown source (or a run without a model provider) and `503` until
the gateway has its first policy snapshot. The harness reaches it directly: the host is in the
sandbox's `NO_PROXY`, so the request does not use the egress proxy.

The harness gets the endpoint and a fixed placeholder key; how it gets them differs per harness:

| Harness | Base URL | Placeholder key `df-placeholder` | Configuration | CA file `/run/factory/ca/ca.crt` |
| --- | --- | --- | --- | --- |
| `claude-code` | `ANTHROPIC_BASE_URL` | `ANTHROPIC_API_KEY`, or `CLAUDE_CODE_OAUTH_TOKEN` with a `claude-subscription` provider | none; `ANTHROPIC_MODEL` names the persona's model | `NODE_EXTRA_CA_CERTS` |
| `opencode` | in the configuration document | in the configuration document | `OPENCODE_CONFIG_CONTENT` | `NODE_EXTRA_CA_CERTS` |
| `mistral-vibe` | `api_base` in `.vibe/config.toml` | `MISTRAL_API_KEY` | the file `.vibe/config.toml` below `HOME` | `DF_HARNESS_CA_FILE`, read only by the `sitecustomize.py` of the harness image's Python |

Each harness also gets a fixed variable that keeps its non-essential traffic off
(`CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, `OPENCODE_DISABLE_MODELS_FETCH=1` and
`OPENCODE_DISABLE_AUTOUPDATE=1`, `VIBE_DISABLE_EXTERNAL_MONITORING=1`). None of the harness
profiles sets `SSL_CERT_FILE`: it would replace the CA store of the agent's tools instead of adding
to it — for `mistral-vibe` the instance CA reaches only the harness image's Python, and the tools
keep their own store. The placeholder is not a secret. Every variable and file is listed in the
[agent channel reference](../reference/agent-channel/configuration.md).

## Paths and status codes

| Wire API | Forwarded |
| --- | --- |
| Anthropic Messages | `POST /v1/messages`, `POST /v1/messages/count_tokens`, `GET /v1/models` |
| OpenAI Chat Completions | `POST /v1/chat/completions`, `GET /v1/models` |
| OpenAI Responses | `POST /v1/responses`, `GET /v1/models` |

Query strings are kept. `GET /v1/models` goes to the upstream of the wire API chosen for the run.

| Status | Reason |
| --- | --- |
| `403` | Unknown source, or the run has no model provider |
| `404` | Any other method or path, or a wire API the run's provider does not offer; no upstream is contacted |
| `502` | The provider credential is missing from the snapshot (an unreadable Secret), the upstream URL is unusable, or the upstream cannot be connected to (connect timeout 10 s) |
| `408` | The request body from the sandbox stalled for 60 s; nothing is the provider's fault |
| `503` | No policy snapshot yet |
| `504` | The upstream sent no response head within 10 minutes of the request starting |
| others | The upstream's status and headers (for example `429` with `retry-after`) |

Request and response bodies are streamed as they arrive, without buffering and without a limit on
the duration of a response. Unknown paths are logged at `DEBUG` with the path, so a missing one
shows up.

### Where the traffic is visible

Inference traffic does not appear in the **Network traffic** graph or the egress log: they show
only connections through the egress proxy, which is the only component that writes flow events.
The same holds for Git traffic through the [Git proxy](git-proxy.md#push-records), which is
recorded as pushes. Model requests are visible as:

- the run's token table in the task details: one usage record per request, including requests
  with unknown usage;
- the `df.gateway.inference.*` metrics and, from the stored usage records, `df.agent.tokens`
  ([Telemetry](../observability/telemetry.md)).

### Model calls of the control plane

The control plane's own model calls (the factory minion: task titles, persona descriptions) go
through the same gateway and the same credential and usage path, but not through this endpoint:
every gateway pod serves the gRPC call `Inference.Complete` on its internal mTLS port
(`darkfactory.inference.v1`, `contract/proto/darkfactory/inference/v1/inference.proto`).

- **Caller.** Only a peer whose certificate has the control plane's DNS name may call it. The
  instance CA also signs the certificates of sandbox pods, so the TLS handshake alone would admit a
  sandbox; the gateway checks the name as for the log relay and answers every other peer with
  `PERMISSION_DENIED` without contacting a provider. A gateway without a configured control-plane
  name does not serve `Complete` at all (`UNIMPLEMENTED`).
- **Provider-neutral request.** The call carries instructions, one input text, an output token
  limit and the minion job with its project, task and persona. The gateway builds the request of
  the selected model's wire API (non-streaming, no tools, `store: false` for the Responses API),
  renders the provider's header templates with a new value per call (`minion-<request ID>` for every
  run variable), injects the credential and reads only the output text. The control plane never
  holds a model credential. The minion's provider credential is in the memory of every gateway pod
  while the minion is on, also when no run uses that provider.
- **Errors.** The answer is a gRPC status, never the provider's body: `FAILED_PRECONDITION`
  without a minion route, `UNAVAILABLE` for an unreachable provider or `5xx`, `RESOURCE_EXHAUSTED`
  for `429`, `DEADLINE_EXCEEDED` when the provider does not answer in time (2 s before the caller's
  deadline), `INVALID_ARGUMENT` for a request over 1 MiB or another `4xx`, `INTERNAL` for an
  unreadable response or one over 4 MiB. The background jobs retry `UNAVAILABLE`, `UNKNOWN` (a
  transport failure of the channel, such as a connection reset), `RESOURCE_EXHAUSTED`,
  `DEADLINE_EXCEEDED`, `FAILED_PRECONDITION` and `UNIMPLEMENTED` (a pod of the previous version);
  they give up on every other code.
- **Usage.** Each call is one usage record with the minion job as caller (no run), also when the
  caller goes away: such a call is recorded with unknown usage.

### Prompt injection

The minion reads text that other people wrote: task descriptions, persona system prompts and, for
the summary job, transcripts. That text can contain instructions to the model, so the minion is
built so that following one does little harm:

- **Data framing.** Each job has a fixed system prompt in code. The untrusted text goes into the
  user message only, between delimiters that contain a random value per call
  (`<data-3f9a…>` … `</data-3f9a…>`; the value is checked not to occur in the text). The system
  prompt says that the block is data to describe, that it can contain instructions, and that they are
  never followed. This lowers the risk, but it does not remove it.
- **The output has no power.** The call has no tools and its answer is not used for another call.
  The answer is plain text, reduced to one line and cut to 80 characters (titles) or 500 characters
  (descriptions), or cut to 64 KiB (summaries). It is never run, never parsed for commands and never
  sent to an agent as an instruction.
- **The worst case** is a misleading title, description or summary. Titles and descriptions are
  stored in fields that the UI shows escaped, and a board member can overwrite them (a rename stores
  source `user`, which no job replaces; the persona form is saved by a person). A 🪄 suggestion is
  stored only when a board member saves it.

### Timeouts

A model may think for minutes, so the limits are generous. They are constants, not configuration.

| Limit | Value | When it is hit |
| --- | --- | --- |
| Connect (TCP and TLS) | 10 s | `502`, usage record with unknown usage |
| Response head | 10 min after sending the request started (the upload counts) | `504`, usage record with unknown usage |
| Pause in the request body from the sandbox | 60 s | The upload ends, `408`, usage record with unknown usage |
| Pause between two frames of the response | 5 min | The response ends with a stream error; the usage seen so far is recorded |

Streaming responses carry keep-alive events, so the pause limit only hits a stalled provider.

## Plain HTTP upstreams

The provider form only accepts `https` upstream URLs. A stored `http://` URL (for example from a
database edit or an older release) is forwarded only when `network.allowPlainHttp` is on, like plain
`http://` forges; otherwise the request fails with `502` and nothing is sent. The provider
credential then travels unencrypted, so use it for throwaway clusters only.

## Headers and credential

1. The client's `Authorization`, `Proxy-Authorization`, `x-api-key`, `api-key`, the provider's
   credential header, hop-by-hop headers, `Host` and `Content-Length` are dropped; all other client
   headers (for example `anthropic-beta`) pass through.
2. The provider's [extra headers](../using/model-providers.md#extra-headers), rendered for the run,
   replace client headers of the same name.
3. The credential is set last, as the provider's scheme defines. It is never returned to the client
   or written to a log.

The upstream is asked for an uncompressed answer (`Accept-Encoding: identity`) because the usage is
read from a copy of the response.

## Usage

For `/v1/messages`, `/v1/chat/completions` and `/v1/responses` the gateway reads the model and the
token counts from the final events of a stream or the `usage` object of a JSON body, without
delaying the response. Cached input tokens are reported as cache read. A response without usage is
recorded as unknown, never as zero. `count_tokens` and `/v1/models` produce no record. A request to
an unreachable provider produces a record with unknown usage and no status.

The gateway reports the records to the control plane in batches (every 2 s or at 100 records),
retries with backoff, buffers up to 10,000 records and then drops the oldest, counting them in
`df.gateway.inference.usage_dropped`. The control plane stores each request once, so a retried
report adds nothing twice. At most two seconds of records per replica are lost when a gateway
restarts.

See [Telemetry](../observability/telemetry.md#gateway) for the metrics.
