# Design

## Context

See proposal.md, "Why". Current state, checked on 2026-11-27:

| | Control plane | Gateway |
|---|---|---|
| Probe routes | `df_web::base_routes` (`crates/df-web/src/lib.rs`), merged into every UI router | `df_gateway::health::router` (`crates/df-gateway/src/health.rs`) |
| Port | UI port `server.httpPort` / `controlPlane.ports.http` (8080) | `gateway.healthPort` / `gateway.ports.health` (8080), own listener |
| In a Service | yes (`control-plane-service.yaml`, port `http`); HTTPRoute backend | no (`gateway-service.yaml` has proxy, git, internal-grpc, metrics) |
| NetworkPolicy | UI port open to the ingress controller, or to every source with `ingressController.allowAll` | no rule for the health port |
| `/readyz` | database ping, `READY_TIMEOUT` 2 s, no cache | first policy snapshot received (`watch` borrow) |
| Probe timeout | kubelet default `timeoutSeconds: 1` (not set in the template) | default 1 s, check is a memory read |

So the gateway already has what this change wants; it only gets the same port number as the control plane (D2). Metrics: `df-telemetry` serves `GET /metrics` on its own listener (`OTEL_EXPORTER_PROMETHEUS_PORT`, default 9464, `telemetry.metrics.port`), started before the command runs. It is in both Services as port `metrics`, and the NetworkPolicy opens it only to `networkPolicy.metricsScraper`. Nothing else serves for scraping.

The kubelet's gRPC probe, checked against the Kubernetes docs (kubernetes/website, `configure-liveness-readiness-startup-probes.md`, main branch, 2026-11-27): stable since v1.27; "The probes connect over plaintext by default"; a `mode: TLS` behind the feature gate `GRPCContainerProbeTLS` connects with `InsecureSkipVerify` and "Certificate verification is not supported"; no client certificates; "gRPC probes do not support named ports". The feature gate list (kubernetes.io, v1.37 docs) shows `GRPCContainerProbeTLS` as alpha since 1.37, default `false`.

NetworkPolicy, checked against the Kubernetes docs (`network-policies.md`, same date): "traffic to and from the node where a Pod is running is always allowed", and an isolated pod accepts "those from the pod's node and those allowed by the `ingress` list". The gateway's health port works today without any rule, in the e2e kind cluster as well.

## Goals / Non-Goals

**Goals:**

- `/healthz` and `/readyz` of both binaries are reachable only by the kubelet (and other node-local traffic), never through the ingress, the Services or from sandboxes.
- One approach for both binaries.

**Non-Goals:**

- Moving other routes without login off the UI port. Not wanted: they must stay public (rejected).
- Moving `/metrics` onto the health port (D7, Q1: kept separate, rejected).
- A NetworkPolicy value for probe sources (D7, Q3: not now, rejected).
- A startup probe or a deeper readiness check (forge plugins, cluster API). Not wanted now: readiness gates traffic to the UI and agent port, and only the database blocks both (rejected).
- gRPC health service for clients of the internal gRPC ports (rejected, D1).

## Decisions

### D1. Private HTTP health port for both binaries, not gRPC health

Compared:

| | Private HTTP port | gRPC `grpc.health.v1` |
|---|---|---|
| Listener | one plain HTTP listener per binary; the gateway has it already | needs a plaintext gRPC listener: the kubelet cannot present a client certificate, and our gRPC ports (agent 9443, internal 9444) require one from the instance CA. Even with `mode: TLS` it would fail the mTLS handshake. So it is a private port as well |
| Dependency | none (axum is in both crates) | `tonic-health` and a second tonic server per binary |
| Liveness / readiness | two paths: `/healthz`, `/readyz` | service `""` for liveness (`SERVING` once started), a named service, for example `dark_factory.Readiness`, for readiness, selected with `probe.grpc.service` |
| Per-call check | the handler pings the database on each call | `tonic-health`'s `HealthReporter` stores a status that someone sets; a database ping per call needs an own `Health` implementation, otherwise a background task and a cached, possibly stale status |
| Probe spec | `httpGet` with named port | `grpc.port` must be a number (no named ports) |
| Manual checks | `curl` | `grpcurl` or `grpc_health_probe`, not in the images |
| Who else uses it | nobody | nobody: the gateway's `PolicyWatch` and the control plane's `Tail` already reconnect on failure; no client-side load balancing reads health |

gRPC adds a dependency and a listener and gains nothing, because the probe would still need a private plaintext port. Decision: a private plain HTTP health port in both binaries, same paths as today. Recorded as ADR-0072.

### D2. Ports and names

- Control plane: new `server.healthPort` (`ServerConfig::health_port`, default `8081`), Helm `controlPlane.ports.health: 8081`, container port name `health`. `8081` because the UI keeps `8080`.
- Gateway: `gateway.healthPort` and `gateway.ports.health` move from `8080` to `8081` (port name `health` unchanged). No technical reason; one health port number for both binaries keeps operators from mixing up the gateway's health port with the control plane's UI port (D7, Q2). The risk is low: the chart renders the probes, the config and the HTTPRoute, so a release with default values changes in step.
- `df-core`: one `default_health_port()` (`8081`) for `ServerConfig::health_port` and `GatewayConfig::health_port`; `GatewayConfig` no longer uses `default_http_port()`.
- Same port name `health`, same number and same paths in both Deployments, so probes, docs and tests read the same.
- A health port equal to another port of the same component: the chart fails the render with an error naming both keys (for example an existing values file with `controlPlane.ports.http: 8081`), so a Helm upgrade stops before any pod restarts. The binary does not validate its config for this; outside Helm, the bind fails with "address in use". Today `bind_listener` adds no context, so the log names no port. Each bind in `run_serve_command` and `run_gateway_command` gets context with the key and port (`failed to bind server.healthPort 8081`).

### D3. Where the code lives

- `df-web`: `base_router` loses `/healthz` and `/readyz` (it keeps assets and the lifecycle key) and its now unused `pool` parameter (callers in `dark-factory/src/main.rs`, `df-web/src/lifecycle_events.rs` and the `lib.rs` tests). A new `df_web::health_router(pool)` returns only the two probe routes with the existing `readyz` handler and `READY_TIMEOUT`. It stays in `df-web` because `readyz` and its test helpers are there; a move to its own crate is not worth it for two routes.
- `dark-factory serve`: binds `server.healthPort` next to the other listeners in `run_serve_command`, passes it into `serve`, and spawns `serve_health(listener, health_router)` under `until_stopped` like `serve_ui`, after the startup checks. The `request_span` layer stays on, so the `telemetry` spec ("spans for … health endpoints") still holds.
- The UI router answers an unknown path with `404` even without a session (an explicit fallback; before, the login guard turned every unknown path into a redirect to the login). Needed so the probes are `404` on the UI port, and harmless: no unknown path leaks anything.
- Gateway: no code change apart from the default port (D2).

### D4. Network policy and CNIs

No allow rule for the health ports. Kubernetes NetworkPolicy always allows traffic from the pod's own node, which is where the kubelet probes from; an `ipBlock` for node CIDRs would also open the port to every pod with `hostNetwork` on any node and needs a cluster-specific value. Pods of the release namespace and the sandboxes cannot reach the port because no rule names it.

Cilium (checked in `cilium/cilium` branch `main` on 2026-11-27, `pkg/option/config.go` and `daemon/cmd/daemon.go`, and again against release 1.20 (v1.20.5) on 2026-12-13, `daemon/cmd/daemon.go` and `Documentation/security/policy/layer3.rst`; the published docs name 1.20): `allow-localhost` defaults to `auto`, which becomes `always` on Kubernetes, so traffic from the local host reaches the pods and probes work. Only a cluster set to `allow-localhost: policy` needs a `CiliumNetworkPolicy` with `fromEntities: [host]` for the health port; `remote-node` is not needed and would open the port to other nodes. The chart renders no Cilium objects; the Helm README and the security page say what to add.

Node traffic also includes pods with `hostNetwork` on the same node: they can reach the health port. They can call `/readyz`, nothing more.

With `networkPolicy.enabled: false` every pod of the cluster can reach the health port by pod IP. That is the same as today for every port; the docs say so.

### D5. What `/readyz` checks and how often

- Control plane: database ping on every call, 2 s timeout (`READY_TIMEOUT`), no cache. The readiness probe runs every 5 s per pod: 0.2 pings per second per replica, cheap. A cache only helps against callers we no longer have (the internet).
- Helm: readiness `timeoutSeconds: 3` (> 2 s), so the kubelet gets the `503` instead of timing out on its default 1 s. Liveness keeps the default timeout (no dependency).
- Gateway: unchanged (first policy snapshot).

### D6. Tests and e2e

- Unit tests in `crates/dark-factory/src/main.rs` (`ui_port_requires_login_when_auth_is_configured`, `ui_is_disabled_without_auth_but_health_stays_up`, and the `serve` tests `serve_runs_the_agent_port_next_to_the_ui_port` and `serve_starts_with_the_charts_rbac` that call `/healthz` on the UI listener) move to the health listener and gain assertions that the UI port answers `404` for `/healthz` and `/readyz`, with and without `auth`.
- `crates/df-web/src/auth/tests.rs` (`health_and_assets_need_no_login`) keeps the assets check on the UI router, asserts `404` there for the probe paths, and tests the probes on the health router.
- Helm unit tests (`deploy/helm/dark-factory/tests/control_plane_test.yaml`, `gateway_test.yaml`): probe port `health` in both Deployments, `timeoutSeconds: 3`, Services without `health`, NetworkPolicies without the health port and with `ports` on every rule (defaults and `allowAll`), schema rejects `controlPlane.ports.health: null`.
- Readiness timeout without a container: a `PgPool::connect_lazy` aimed at a TCP listener that accepts and stays silent makes the ping exceed `READY_TIMEOUT`.
- E2E: `deploy/e2e/e2e-local.sh` waits through `helm --wait` (readiness probes) and uses the UI port only for the UI and webhooks; no change. `compose.yml` and `dev/config.yaml` set no ports; no change. Nothing in `deploy/e2e`, `deploy/values-e2e.yaml`, `dev/`, `compose.yml`, the `Justfile` or `crates/df-e2e` uses the gateway's health port (checked 2026-12-10; their `8080`s are the control plane UI, the event receiver and the fake upstream), and `just serve-local` runs no gateway, so the gateway's move to `8081` needs no change there. The e2e suite gets no new test: the Rust and Helm tests cover the behavior, and the e2e cluster proves the probes work when the release becomes ready.

### D7. Decisions on the open questions

Decided by Peter Kurfer on 2026-12-10.

- **Q1. Metrics on the health port? No.** `/metrics` keeps its own port (`telemetry.metrics.port`, 9464). It is already private (NetworkPolicy: scraper only), it follows the OpenTelemetry variables `OTEL_EXPORTER_PROMETHEUS_HOST`/`_PORT` that operators know, `df-telemetry` starts it before the command and config are loaded, and its audience (the scraper namespace) differs from the health port's (node only). Merging would open `/readyz` to the scraper namespace and tie `df-telemetry` to both binaries' listeners.
- **Q2. Gateway health port `8081`? Yes.** Both binaries use `8081` (D2). There is no technical reason; one number prevents operator mistakes, and the chart renders the probes, the config and the HTTPRoute, so the risk of a broken deployment is low. **Breaking value change** (pre-MVP, accepted): the default of `gateway.ports.health` and `gateway.healthPort` changes from `8080` to `8081`. `8081` clashes with no other gateway port: proxy `3128`, Git `8443`, internal gRPC `9444`, metrics `9464`. The values schema needs no change (`gateway.ports.health` is already required, any port is valid), and the NetworkPolicy gets no rule for it (D4).
- **Q3. NetworkPolicy value for probe sources? No.** No `networkPolicy.probeSources` (a list of `ipBlock`s) for CNIs that filter node traffic; the docs name the CNI setting instead (D4).

### D8. TD-17: tool-call timeouts and one drain budget

Checked on 2026-12-12: `FORGE_TIMEOUT` no longer exists; `session.rs` has `DRAIN_TIMEOUT` (60 s), `server.rs` `SESSION_DRAIN` (20 s), `main.rs` `SHUTDOWN_GRACE` (30 s), the chart `terminationGracePeriodSeconds: 40`. The drain of a session believes it has 60 s, `stop_sessions` aborts it after 20 s.

- Every tool-call handler runs under a named timeout (`TOOL_CALL_TIMEOUT`). On expiry the call's row gets an error result ("timed out after …"), so a re-sent call reads that error instead of "still in progress".
- One budget: `SESSION_DRAIN` stays the outer bound below `SHUTDOWN_GRACE`; `DRAIN_TIMEOUT` is derived from it (smaller, so the session stores its results before `stop_sessions` aborts it). A call still running when the drain ends is aborted and stores an error result ("interrupted by shutdown"). The effect may have happened; the agent sees an error instead of losing the result silently.
- TD-9 (user decision 2026-12-12): after a `RunReport` the session spawns `runs::teardown` into its task set instead of awaiting it, so the next messages are read and acked at once; the drain covers it like the tool calls.
- Minion outbox (user decision 2026-12-12): on shutdown the dispatcher cancels its in-flight job and releases the job's lease, so the next leader retries at once instead of after the 120 s lease. This applies to every outbox dispatcher and every job kind, not only the minion's. The cancelled attempt does not count toward the attempt limit (the release gives the attempt back), and the release only takes effect while the claim is still the dispatcher's own: a job whose lease expired and was claimed again is left to that claim (the attempt count moved on), and a job that no longer holds a lease (already released) is left alone, so a count that has come back to the first claim's value is not decremented twice. A repeated model call (billed twice) stays possible; the job's write is conditional, so the result is written once. Rejected: a longer `SHUTDOWN_GRACE` that fits a 90 s call (slow rollouts for every pod).

### D9. TD-34: the crate owns the defaults

User decision 2026-12-12. A default lives in one place:

- Values that depend on the release cannot have a correct crate default: `sandbox.runtimeImage` (follows `appVersion`) and `issuerName` (follows the release name). They lose their default and are required; a config without them fails to load and names the key. The chart renders both already.
- The secret store plugin limits (`callTimeoutSeconds` 30, `memoryMib` 64) and `dataKey` (`id` 1, `algorithm` `xchacha20poly1305`) keep their default in `df-core` only. `values.yaml` and `values.schema.json` drop the defaults (the keys stay documented and optional), `_helpers.tpl` drops `| default 30` / `| default 64`, and `configmap.yaml` renders a key only when the operator sets it.
- Tests that built on `Default::default()` set the two required values explicitly (a test helper may provide them).
- The entry stays open for `sandbox.readOnlyDataSizeLimit` (`10Gi`) and `runs.chatKeepAliveSeconds` (1800): both still default in `df-core` and in `values.yaml`, and the chart renders both unconditionally. They came in with `read-only-workspace-emptydir` while this change was in flight, so this change does not decide them.
- Rejected: the chart owns every default (every rendered key required in the crate; bigger change, no gain) and generating values and schema from the crate (tooling for a handful of keys).

### D10. TD-137: test binaries mark themselves

User decision 2026-12-12. A test binary under `crates/df-e2e/tests/` that `just e2e-local` must not run starts with the line `//! e2e-local: skip: <reason>`. `discover_tests` in `deploy/e2e/e2e-local.sh` reads the first line of each file instead of the `excluded_tests` list, which is removed. Today's three entries (`seed`, `demo_seed`, `unlanded_lookup`) move to markers with their reasons. Skill `e2e` and `docs/demo.md` name the marker where they mention exclusions. Rejected: a file name prefix (renames touch CI, docs and `cargo test --test` calls).

## Risks / Trade-offs

- [A CNI or cluster policy filters node traffic, so probes fail and pods never become ready] → Visible at once on install (pods not ready, probe events). Docs name the Cilium setting (D4). Same risk exists today for the gateway, without reports.
- [Operators or monitoring call `https://<publicUrl>/healthz` today for uptime checks] → Pre-MVP, no installations. The upgrade notes say to check a static asset (`/assets/logo.svg`, served with and without `auth` and without a call to the OIDC provider) or the metrics.
- [An existing values file already uses `8081` for another port, or someone sets a health port equal to another port] → The Helm render fails and names both keys; without Helm, the bind fails with a log line that names `server.healthPort` or `gateway.healthPort` and the port (D2).

## Migration Plan

1. Release with the new value `controlPlane.ports.health` (default `8081`; the schema requires it) and the new default `gateway.ports.health: 8081`. Helm merges value maps, so a values file that lists `controlPlane.ports` without `health` still gets the default: no values change is needed, unless it already uses `8081` for another port of the same component; then the render fails and the operator sets a different health port. A values file that sets `gateway.ports.health: 8080` explicitly keeps working on `8080`.
2. The upgrade notes (`docs/content/operations/upgrades.md`) say that `/healthz` and `/readyz` are gone from the UI port, that both health ports are now `8081`, that a probe or check outside the chart aimed at the gateway's `8080` must move, and that values files using `8081` for another port must set a different health port.
3. Rollback: the previous chart and image restore the probes on the UI port and the gateway's `8080`; no data involved.
