# inference-endpoint Specification

## Purpose
The gateway's endpoint for model traffic: it identifies the calling run, forwards requests of the supported wire APIs to the run's model provider with the provider credential, streams the answers back and measures usage, so that no model credential is needed in a sandbox.

## Requirements

### Requirement: Inference endpoint
The gateway SHALL serve model traffic under `https://<gateway host>:<git port>/inference/` with the certificate of the instance CA, on the same listener as the Git proxy. The path after `/inference` is the path of the upstream API.

#### Scenario: Anthropic request
- **WHEN** the harness of run R sends `POST https://<gateway>:8443/inference/v1/messages`
- **THEN** the gateway forwards it to the run's model provider as `POST <anthropic-messages upstream URL>/v1/messages`

### Requirement: Caller identification
The endpoint SHALL identify the run by source pod IP from the latest policy snapshot. It SHALL answer 403 for unknown sources and for a known sandbox whose run has no inference route, and 503 until the first snapshot arrived, and SHALL contact no upstream in these cases.

#### Scenario: Unknown pod
- **WHEN** a pod that isn't an active sandbox sends `POST /inference/v1/messages`
- **THEN** the gateway answers 403 and contacts no upstream

#### Scenario: Gateway just started
- **WHEN** a request arrives before the gateway received its first snapshot
- **THEN** the gateway answers 503

#### Scenario: Run without a model provider
- **WHEN** a known sandbox whose run has no inference route sends `POST /inference/v1/messages`
- **THEN** the gateway answers 403 (`no model provider`) and contacts no upstream

### Requirement: Wire APIs and paths
The endpoint SHALL forward only these paths, and only for wire APIs the run's model provider offers: Anthropic Messages `POST /v1/messages`, `POST /v1/messages/count_tokens`, `GET /v1/models`; OpenAI Chat Completions `POST /v1/chat/completions`, `GET /v1/models`; OpenAI Responses `POST /v1/responses`, `GET /v1/models`. Query strings SHALL be kept. Every other method or path SHALL get 404 without contacting an upstream.

#### Scenario: API the provider doesn't offer
- **WHEN** the run's provider offers only Anthropic Messages and the harness sends `POST /inference/v1/chat/completions`
- **THEN** the gateway answers 404 and contacts no upstream

#### Scenario: Path outside the list
- **WHEN** the harness sends `POST /inference/v1/messages/batches`
- **THEN** the gateway answers 404

#### Scenario: Query string kept
- **WHEN** Claude Code sends `POST /inference/v1/messages?beta=true`
- **THEN** the upstream request is `POST <upstream>/v1/messages?beta=true`

#### Scenario: Models of a provider with two APIs
- **WHEN** the run's provider offers OpenAI Chat Completions and Anthropic Messages with different upstream URLs and the harness sends `GET /inference/v1/models`
- **THEN** the request goes to the upstream URL of the wire API chosen for the run

### Requirement: Client credentials are stripped
The endpoint SHALL remove `Authorization`, `Proxy-Authorization`, `x-api-key`, `api-key` and the provider's credential header from every request before forwarding it.

#### Scenario: Placeholder key
- **WHEN** the harness sends `x-api-key: df-placeholder`
- **THEN** the upstream request does not contain `df-placeholder`

### Requirement: Provider headers replace client headers
The endpoint SHALL forward all other client headers except hop-by-hop headers, `Host` and `Content-Length`, SHALL replace `Accept-Encoding` with `identity` so that usage can be read from the response, and SHALL set the run's rendered provider headers, replacing client headers of the same name.

#### Scenario: Compression not requested upstream
- **WHEN** the harness sends `Accept-Encoding: gzip, br`
- **THEN** the upstream request carries `Accept-Encoding: identity`

#### Scenario: Client sends its own session header
- **WHEN** the provider sets `x-opencode-session: 3f1c…` for the run and the harness sends `x-opencode-session: abc`
- **THEN** the upstream request carries only `x-opencode-session: 3f1c…`

#### Scenario: Harness header passes through
- **WHEN** Claude Code sends `anthropic-beta: oauth-2025-04-20,claude-code-20250219`
- **THEN** the upstream request carries the same `anthropic-beta` header

#### Scenario: Mistral Vibe identifies itself upstream
- **WHEN** Vibe sends a Chat Completions request with its own `User-Agent` and model `mistral-large-4` to a provider at `https://api.mistral.ai`
- **THEN** the upstream request carries the same `User-Agent` and the body names model `mistral-large-4`

### Requirement: Credential injection
The endpoint SHALL inject the provider credential after all other header changes, as defined by its credential scheme, and SHALL never return the credential to the client or write it to logs.

#### Scenario: Claude subscription
- **WHEN** the run's provider has scheme `claude-subscription`
- **THEN** the upstream request carries `Authorization: Bearer <token>` and no `x-api-key`

#### Scenario: Custom header
- **WHEN** the provider has scheme `header` with name `api-key` and no prefix
- **THEN** the upstream request carries `api-key: <key>`

#### Scenario: Credential missing from the snapshot
- **WHEN** the run's provider credential is not in the snapshot (unresolvable Secret)
- **THEN** the gateway answers 502 with a fixed message and contacts no upstream

### Requirement: Streaming pass-through
The endpoint SHALL send request bodies upstream and response bodies back as they arrive, without buffering the whole body and without changing them. Upstream responses SHALL be relayed with their status and headers, hop-by-hop headers and `Content-Length` removed (the gateway re-frames the body).

#### Scenario: Streamed answer
- **WHEN** the upstream answers with `text/event-stream` and sends an event
- **THEN** the harness receives that event before the upstream response ends

#### Scenario: Rate limit relayed
- **WHEN** the upstream answers 429 with `retry-after: 30`
- **THEN** the harness receives 429 with `retry-after: 30`

### Requirement: Unreachable upstream
The endpoint SHALL answer 502 with a fixed message when the upstream cannot be connected to or the TLS handshake fails, with a connect timeout of 10 s, and report a usage record with unknown usage.

#### Scenario: Provider host down
- **WHEN** the upstream host refuses the connection
- **THEN** the harness receives 502 and a usage record with unknown usage is reported

### Requirement: Stalled requests and responses
The endpoint SHALL answer 504 when the upstream sends no response head within 10 min after sending the request started (the upload counts), SHALL answer 408 when the sandbox's request body pauses for 60 s, and SHALL end a response whose body pauses for 5 min. The 504 and 408 answers SHALL be reported as usage records with unknown usage. There SHALL be no limit on the total duration of a response.

#### Scenario: No response head
- **WHEN** the upstream accepts the request but sends no response head for 10 min
- **THEN** the harness receives 504 and a usage record with unknown usage is reported

#### Scenario: Stalled upload
- **WHEN** the harness stops sending its request body for 60 s
- **THEN** the harness receives 408 and a usage record with unknown usage is reported

### Requirement: Plain-HTTP model upstreams only when allowed
The endpoint SHALL connect to an `http://` upstream without TLS only when the instance setting `network.allowPlainHttp` is on. With the setting off it SHALL answer 502 (`df: invalid model provider URL`) without connecting.

#### Scenario: Plain-HTTP upstream not allowed
- **WHEN** `network.allowPlainHttp` is off and the run's upstream URL is `http://llm.internal:8080`
- **THEN** the harness receives 502 and the gateway opens no connection

### Requirement: Usage measurement
For every request to `/v1/messages`, `/v1/chat/completions` or `/v1/responses` the gateway SHALL read token usage from a copy of the response without delaying it: from the final usage events of a stream or from the `usage` object of a JSON body, together with the model named in the response. A response without usage SHALL be reported with usage unknown.

#### Scenario: Streamed Anthropic message
- **WHEN** a streamed `/v1/messages` response reports 120 input and 15 cache-read tokens in `message_start` and 40 output tokens in its final `message_delta`
- **THEN** the gateway reports one record with model from `message_start`, input 120, cache read 15 and output 40

#### Scenario: Chat completion stream without usage
- **WHEN** a streamed `/v1/chat/completions` response contains no `usage` chunk
- **THEN** the gateway reports one record with usage unknown

#### Scenario: Count tokens
- **WHEN** the harness calls `POST /v1/messages/count_tokens`
- **THEN** no usage record is reported for that request

### Requirement: Usage is reported to the control plane
The gateway SHALL report usage records to the control plane in batches and retry failed reports. When its buffer of unsent records is full it SHALL drop the oldest records and count them in `df.gateway.inference.usage_dropped`. Records the control plane refuses as invalid SHALL NOT be retried and SHALL be counted in `df.gateway.inference.usage_dropped` as well.

#### Scenario: Control plane briefly unreachable
- **WHEN** the control plane is unreachable for 10 s while runs make model requests
- **THEN** the records of those requests are delivered after it is reachable again

### Requirement: Model calls of the control plane
Every gateway pod SHALL serve the provider-neutral `Inference.Complete` on its internal mTLS port, only for the control plane's client certificate. It SHALL build a non-streaming, tool-less request of the minion route's wire API from instructions, input, output token limit and the route's model, send it like an inference endpoint request (credential, timeouts, usage), and return the output text and whether it was cut at the limit.

#### Scenario: Anthropic model
- **WHEN** the minion route uses Anthropic Messages with model `claude-haiku-5-5` and `Complete` arrives with instructions, input and a ceiling of 2048 tokens
- **THEN** the gateway sends one `POST <upstream>/v1/messages` with `content-type: application/json`, `anthropic-version: 2023-06-01`, `model: claude-haiku-5-5`, `system` set to the instructions, one user message with the input, `max_tokens: 2048`, no `tools` and no `stream: true`, and returns the text of the `text` blocks

#### Scenario: Responses model
- **WHEN** the minion route uses OpenAI Responses
- **THEN** the upstream request is `POST <upstream>/v1/responses` with `instructions`, `input`, `max_output_tokens`, `store: false` and no `tools`

### Requirement: Only the control plane may call Complete
The gateway SHALL serve `Complete` only to a peer whose certificate has the control plane's DNS name, checked like for `Tail`, and SHALL answer every other peer, including sandbox pods with a certificate of the instance CA, with `PERMISSION_DENIED` without contacting an upstream. Without a configured control-plane name, the gateway SHALL NOT serve `Complete` at all.

#### Scenario: Sandbox calls Complete
- **WHEN** a sandbox pod with its instance CA certificate calls `Complete` on the gateway's internal port
- **THEN** the call ends with `PERMISSION_DENIED` and no upstream is contacted

#### Scenario: No control-plane name configured
- **WHEN** a gateway pod starts without a control-plane name
- **THEN** it does not serve `Complete`, and a call ends with `UNIMPLEMENTED`

### Requirement: Complete times out before its caller
The gateway SHALL end the upstream part of a `Complete` call 2 s before the call's gRPC deadline, answer `DEADLINE_EXCEEDED`, and report a usage record with unknown usage for every call that ends without a response, also when the caller goes away.

#### Scenario: Slow provider
- **WHEN** the control plane calls `Complete` with a 60 s deadline and the provider sends no response head
- **THEN** after 58 s the gateway answers `DEADLINE_EXCEEDED` and reports one usage record with unknown usage

### Requirement: Provider headers per control-plane call
For each `Complete` request the gateway SHALL render the minion route's header templates with every run variable (`task_id`, `task_key`, `run_id`, `project_key`, `persona_id`) set to `minion-<request ID>`, where the request ID is the new UUIDv7 of the call's usage record, and SHALL set them with the same rules as the rendered provider headers of a run, before the credential.

#### Scenario: Two minion calls
- **WHEN** the minion's provider has the header `x-opencode-session: {{ task_id | sha256 }}` and two `Complete` requests arrive
- **THEN** each upstream request carries an `x-opencode-session` value, and the two values differ

### Requirement: Errors of control-plane calls
The gateway SHALL answer a failed `Complete` request with a gRPC status, never with the upstream body: `FAILED_PRECONDITION` without a minion route or its credential, `UNAVAILABLE` when the upstream cannot be reached or answers `5xx` or stalls, `RESOURCE_EXHAUSTED` for `429`, `DEADLINE_EXCEEDED` when the upstream does not answer in time, `INVALID_ARGUMENT` for a request over 1 MiB or another upstream `4xx`, and `INTERNAL` for a response it cannot read or one over 4 MiB.

#### Scenario: Minion off
- **WHEN** `Complete` arrives and the snapshot has no minion route
- **THEN** the gateway answers `FAILED_PRECONDITION` and contacts no upstream

#### Scenario: Rate limit
- **WHEN** the upstream answers a `Complete` request with `429`
- **THEN** the gateway answers `RESOURCE_EXHAUSTED`

#### Scenario: Large response
- **WHEN** the upstream answers a `Complete` request with a 5 MiB body
- **THEN** the gateway answers `INTERNAL`

### Requirement: Minion route in the snapshot
The policy snapshot SHALL carry a minion route when the minion is on: the selected model's wire API, upstream URL, model ID and max output tokens, the setting's reasoning effort, the provider's credential reference and scheme, its header templates unrendered, and the provider credential. Without a minion setting the snapshot SHALL carry no minion route and no credential for it.

#### Scenario: Minion turned on
- **WHEN** a board member selects model `claude-haiku-5-5` of provider "Anthropic work" for the minion
- **THEN** the next snapshot carries a minion route for Anthropic Messages of "Anthropic work" with model `claude-haiku-5-5` and its credential, also when no run uses that provider

### Requirement: Reasoning effort of control-plane calls
When the minion route has a reasoning effort, the gateway SHALL send it unchanged as `reasoning.effort` on OpenAI Responses, as `reasoning_effort` on OpenAI Chat Completions and as `output_config.effort` on Anthropic Messages. Without one, the request SHALL have no reasoning or effort field. The gateway SHALL never send a `thinking` parameter.

#### Scenario: Responses with effort
- **WHEN** the minion route uses OpenAI Responses with reasoning effort `minimal`
- **THEN** the upstream request body has `"reasoning": {"effort": "minimal"}`

#### Scenario: Chat Completions with effort
- **WHEN** the minion route uses OpenAI Chat Completions with reasoning effort `low`
- **THEN** the upstream request body has `"reasoning_effort": "low"`

#### Scenario: Claude with effort
- **WHEN** the minion route uses Anthropic Messages with reasoning effort `low`
- **THEN** the upstream request body has `"output_config": {"effort": "low"}` and no `thinking`

#### Scenario: No effort set
- **WHEN** the minion route has no reasoning effort
- **THEN** the upstream request body has none of `reasoning`, `reasoning_effort` and `output_config`

#### Scenario: Rejected effort
- **WHEN** the minion route has reasoning effort `none` and the upstream answers `400`
- **THEN** the gateway answers `INVALID_ARGUMENT` with a status message that says to check the minion's reasoning effort

### Requirement: Usage records name their caller
Each usage record the gateway reports SHALL name its caller: the run for inference endpoint requests, or the minion job with its project, task and persona for `Complete` requests.

#### Scenario: Minion record
- **WHEN** a `Complete` request of job `task-title` for task `DF-7` gets a response with usage
- **THEN** the gateway reports one record with caller minion, job `task-title`, the task and project of `DF-7` and no run
