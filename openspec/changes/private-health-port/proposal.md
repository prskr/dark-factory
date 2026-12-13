# Proposal

## Why

The control plane serves `/healthz` and `/readyz` on its UI port (`controlPlane.ports.http`, 8080), the port the HTTPRoute and the ingress controller publish. Anyone on the internet can call `/readyz` and make the control plane ping its database. Probes are for the kubelet only; they must not be reachable through the ingress. Found in the MCP proxy review (DF-26, PR #336).

## What Changes

- **BREAKING (probe paths):** The control plane serves `/healthz` and `/readyz` only on a new **health port** (instance config `server.healthPort`, Helm `controlPlane.ports.health`, default `8081`). The UI port answers `404` for both paths.
- **BREAKING (value default):** The gateway's health port default (`gateway.healthPort`, Helm `gateway.ports.health`) moves from `8080` to `8081`, so both binaries have the same health port number (design D2, D7).
- The health port is plain HTTP, like the gateway's existing one. Both binaries use the same approach. gRPC health checks (`grpc.health.v1`) were compared and rejected: the kubelet's gRPC probe cannot do mTLS, so it would need its own plaintext listener anyway (design D1, ADR-0072).
- The health port is not in any Service, not in the HTTPRoute, and no NetworkPolicy rule allows it. The kubelet reaches it as node traffic, which Kubernetes NetworkPolicy always allows. The docs name the CNI setting for clusters that filter host traffic (Cilium, design D4).
- Bind errors of the control plane and gateway listeners name the configuration key and port.
- The Helm probes of the control plane target the health port. The readiness probe gets `timeoutSeconds: 3`, longer than the database ping timeout of `/readyz` (2 s); today the kubelet default of 1 s cuts the ping short.
- `/readyz` keeps its behavior: the control plane pings the database with a 2 s timeout on every call, the gateway is ready after its first policy snapshot. No cached result.
- Metrics stay where they are: the Prometheus endpoint has its own port (`telemetry.metrics.port`, 9464), reachable only from `networkPolicy.metricsScraper` (design D7, Q1).
- Other routes without login stay on the UI port: static assets, `/lifecycle-events/public-key`, `/login`, `/auth/callback`, `/logout`, `/webhooks/{plugin}`.
- Docs: Helm README, values comments, crate READMEs of `df-web` and `df-gateway`, published pages (architecture, authentication, telemetry, upgrades) and `docs/authorization.md` describe the health ports.

### Tech debt fixed

The change touches the files of four register entries; it fixes and deletes three of them, and narrows the fourth (design D8–D10).

- **TD-9 "Session teardown is awaited inline"** (`crates/df-agent-channel/src/session.rs`): after a `RunReport` the teardown runs in the session's task set, bounded by the same drain budget as the tool calls (D8), instead of being awaited before the next message.

- **TD-17 "Tool-call timeouts and drain budgets"** (`crates/dark-factory/src/main.rs`, `crates/df-agent-channel`): every tool-call handler is bounded by a timeout and stores a timeout error as its result; the session drain derives from one budget that fits into `SHUTDOWN_GRACE`, and a call still running when the drain ends stores an error instead of staying "in progress". On shutdown the minion's outbox dispatcher cancels its in-flight job and releases the lease, so the next leader retries at once.
- **TD-34 "`df-core` config defaults don't match the chart"** (`crates/df-core/src/config.rs`), narrowed and kept open: the crate owns defaults. Values that depend on the release (`sandbox.runtimeImage`, `sandbox.issuerName`) lose their crate default and are required; the secret store plugin limits and `dataKey` keep their crate default, and the chart renders them only when the operator sets them. **BREAKING (instance config):** a config without `runtimeImage` or `issuerName` fails to load; the chart always renders both. The entry stays for the two values it no longer covers, `sandbox.readOnlyDataSizeLimit` and `runs.chatKeepAliveSeconds`, which still default in both the crate and `values.yaml` (added by `read-only-workspace-emptydir` while this change was in flight).
- Out of scope: **TD-93** "The e2e review comment comes from the bot account" (`flow.rs`) and **TD-122** "The live appearance of the Artifacts tab has no browser test" (`delegation.rs`). They concern other test files of `crates/df-e2e/tests/`; this change only adds the skip marker to three files and does not touch those tests.
- Out of scope: **TD-20** "Client CA file depends on the issuer" (`configmap.yaml`, `values.yaml`), **TD-99** "Chart default values reference the test project image" (`values.yaml`, `_helpers.tpl`) and **TD-127** "The GitHub plugin's default `extraHosts` admit every Azure storage account" (`values.yaml`). This change edits those chart files only for the health port, the wording of the UI-port docs and TD-34; it does not touch the debt of these entries.
- Out of scope: **TD-84** "`request_approval` copies the raise logic of `ask_question`" (`tools.rs`). TD-17 adds the call timeout and the interrupt to `tools.rs`; the two raise functions are not touched.
- **TD-137 "The e2e runner keeps its excluded tests by hand"** (`deploy/e2e/e2e-local.sh`): a test binary marks itself with a first-line `//! e2e-local: skip: <reason>`; the runner reads the marker instead of its name list.

## Capabilities

### New Capabilities

- `health-probes`: liveness and readiness endpoints of the control plane and the gateway, what they check, and that they are served only on a private health port.

### Modified Capabilities

- `helm-deployment`: the instance network policies leave the health ports closed to every pod; new requirements for the probe wiring (health port values, probes, no Service or HTTPRoute port) and for distinct health ports (the render fails when a health port equals another port of the same component).
- `e2e-runner`: test discovery skips binaries that carry the skip marker, instead of a name list in the runner (TD-137).

## Impact

- **Code:** `crates/df-core/src/config.rs` (`ServerConfig::health_port`, gateway default `8081`), `crates/df-web/src/lib.rs` (probe routes leave `base_router`, own health router), `crates/dark-factory/src/main.rs` (health listener of `serve`, bind error context for `serve` and `gateway`, tests), `crates/df-gateway` (a test only, no behavior change), `docs/authorization.md`.
- **Helm:** `values.yaml`, `values.schema.json`, `templates/configmap.yaml`, `templates/control-plane-deployment.yaml`, `templates/_helpers.tpl` (port clash check), `tests/control_plane_test.yaml`, `tests/gateway_test.yaml`, `README.md`. The new value `controlPlane.ports.health` has a default, so existing values files need no change (Helm merges value maps), unless they already use `8081` for another port of the same component; the render then fails and names both keys. Breaking: the probe paths left the UI port, and the gateway's health port default is now `8081`.
- **Tech debt code (D8–D10):** `crates/df-agent-channel/src/{session.rs,server.rs}` (tool-call timeout, drain budget), `crates/df-minion/src/outbox.rs` and the outbox dispatcher (lease release on shutdown), `crates/df-core/src/config.rs`, `config/secret_store.rs`, `config/data_key.rs`, the chart's `values.yaml`, `values.schema.json`, `templates/_helpers.tpl`, `templates/configmap.yaml`, `deploy/e2e/e2e-local.sh` and the three marked test files `seed.rs`, `demo_seed.rs`, `unlanded_lookup.rs` of `df-e2e`. `docs/tech-debt/TD-17.md`, `TD-34.md`, `TD-137.md` are deleted.
- **Dependencies:** none added (no `tonic-health`).
- **E2E and local dev:** nothing waits on the control plane's `/healthz` outside Kubernetes probes; `helm --wait` in `deploy/e2e/e2e-local.sh` follows the readiness probe and needs no change. `compose.yml` is not affected. `just serve-local` opens the health port on `8081`.
- **Domain model:** unchanged (no glossary term added or changed). Adds ADR-0072 "Health probes on a private HTTP port".
