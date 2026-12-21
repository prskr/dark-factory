# fake-model-server

The fake OpenAI-compatible model server of the Mistral Vibe live test (task 7.6 of change
`mistral-vibe-harness`). Never pushed; the live test (`:live_test` of
`deploy/images/mistral-vibe-harness`) loads it into the local daemon with `:load` and runs it
as `df-fake-model-server:test`.

- Base: the pinned `debian:trixie-slim` (`@debian_trixie_slim`) plus the shared
  `//deploy/images/trixie-python` rootfs (python3, ca-certificates, openssl from pinned
  snapshot.debian.org packages).
- `server.py` (standard library only): HTTPS `POST /v1/chat/completions` with scripted
  answers — assistant text, tool calls (SSE-streamed, Vibe requests `"stream": true`), or a
  429 with `Retry-After: 20` and the Mistral-style body of
  `openspec/changes/archive/2026-12-21-mistral-vibe-harness/spike/vibe-acp-429.json` —
  `GET /v1/models`, a
  request log (JSON lines) and a logging DNS server (UDP 53) that resolves only the names in
  `FAKE_DNS_ANSWERS` and refuses unknown names. A known name asked for another record type
  (AAAA) gets NOERROR with no answers, not REFUSED — REFUSED makes Bun retry the lookup until
  the run's budget ends (EAI_AGAIN), while glibc tolerates it (found by the OpenCode live
  test, task 10.5 of change `mistral-vibe-harness`). Each chat completion pops the first
  script entry that fits the request; an entry may carry `"for": "tools"` or `"for":
  "no-tools"` to answer requests that race each other (OpenCode's session-title request has
  no tools) apart, and entries without `for` keep their positional meaning. Configuration is entirely through
  environment variables; see the docstring of `server.py`. `FAKE_MODE=mistral` answers in
  Mistral's dialect (design D10 of change `mistral-vibe-harness`): a scripted `thinking` text
  becomes a `thinking` content chunk ahead of the `text` chunk, `content` is the list of
  chunks (in streaming the same chunks arrive in `delta.content`), and an assistant message
  carrying `reasoning_content` is rejected with 422 `extra_forbidden` like api.mistral.ai,
  while the fields Mistral accepts (`metadata`, `parallel_tool_calls`, `prefix`, `thinking`
  chunks) are not rejected.
- `certs/`: the two test CAs and the server certificates, issued like the chart's
  cert-manager CA issuer issues the instance CA (ECDSA P-384, critical basicConstraints
  CA:TRUE, critical keyUsage with keyCertSign/cRLSign, SKID/AKID; the leaves carry
  serverAuth EKU and DNS SANs). `model-server.crt` is signed by the instance test CA
  (`instance-ca.crt`, the CA the live test gives the harness only through
  `DF_HARNESS_CA_FILE`), `model-server-2.crt` by the second test CA (`second-ca.crt`, the CA
  in the vibe-test-project system store). The CA private keys are not checked in; only the
  leaf keys the server needs. The leaf keys carry a `kingfisher:ignore` comment: they are
  deliberate test keys of an image that is never pushed and sign nothing but local test TLS.

Targets: `:image` (index over amd64 + arm64), `:oci_layout`, `:digest`, `:load` (loads
`df-fake-model-server:test` into the local daemon; the loader is built for the host
platform).
