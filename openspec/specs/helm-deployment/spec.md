# helm-deployment Specification

## Purpose

Defines what one Helm release creates for a Dark Factory instance and the exact permissions each component receives, following `design/deployment.md` and ADR-0031.

## Requirements

### Requirement: One release is one instance
A release SHALL create the control plane Deployment, the gateway Deployment (`gateway.replicas`, default 1), their Services (incl. a headless Service for gateway pods), the instance config file and ServiceAccounts. Cluster-scoped objects SHALL be prefixed with the release name and only created where enabled.

#### Scenario: Two instances in one cluster
- **WHEN** two releases with different names and namespaces are installed
- **THEN** no object of one release conflicts with an object of the other

### Requirement: Gateway replicas
The chart SHALL run `gateway.replicas` gateway pods, default 1. The values schema SHALL accept any integer of at least 1 and reject smaller values.

#### Scenario: Default is one gateway
- **WHEN** the chart is rendered with default values
- **THEN** the gateway Deployment has `replicas: 1`

#### Scenario: Several gateways for high availability
- **WHEN** the chart is rendered with `gateway.replicas: 3`
- **THEN** the gateway Deployment has `replicas: 3`

#### Scenario: Zero replicas rejected
- **WHEN** the chart is rendered with `gateway.replicas: 0`
- **THEN** rendering fails schema validation

### Requirement: Gateway disruption budget
The chart SHALL render the gateway PodDisruptionBudget (`gateway.pdb.minAvailable`) only when `gateway.pdb.enabled` is true (default) and `gateway.replicas` is greater than 1.

#### Scenario: No budget for a single gateway
- **WHEN** the chart is rendered with default values
- **THEN** no PodDisruptionBudget exists for the gateway

#### Scenario: Budget for several gateways
- **WHEN** the chart is rendered with `gateway.replicas: 2`
- **THEN** a PodDisruptionBudget selects the gateway pods with `minAvailable` from `gateway.pdb.minAvailable`

#### Scenario: Budget disabled
- **WHEN** the chart is rendered with `gateway.replicas: 2` and `gateway.pdb.enabled: false`
- **THEN** no PodDisruptionBudget exists for the gateway

### Requirement: Migrations before rollout
The chart SHALL run `dark-factory migrate` as a pre-install/pre-upgrade hook Job with the owner credentials Secret and the optional application password Secret.

#### Scenario: Upgrade with a new migration
- **WHEN** a release is upgraded
- **THEN** the migrate Job completes before the control plane pods are replaced

### Requirement: Sandbox namespace
With `sandboxNamespace.create: true` the chart SHALL create the sandbox namespace with Pod Security Admission `restricted`, a default-deny ingress and egress NetworkPolicy and a ResourceQuota; otherwise it SHALL reference an existing namespace. The sandbox namespace SHALL contain no Secrets other than the image pull secrets an operator places there for `sandbox.imagePullSecrets`.

#### Scenario: Default-deny baseline
- **WHEN** a pod without a run policy starts in the sandbox namespace
- **THEN** it can neither send nor receive any traffic

### Requirement: Least-privilege RBAC
The chart SHALL grant exactly the permissions in `design/deployment.md` §3: the control plane's write access to sandbox resources only in the sandbox namespace; Secret `get`, `create`, `update` and `delete`, and Leases, in the instance namespace; Service/EndpointSlice read in cluster-target namespaces; no Kubernetes API access for gateway and sandboxes. `pods/exec`, `pods/attach` and namespace create/delete SHALL never be granted.

#### Scenario: No exec rights
- **WHEN** `kubectl auth can-i create pods/exec --as=<control plane SA> -n <sandbox ns>` is evaluated
- **THEN** the answer is `no`

#### Scenario: Gateway has no API token
- **WHEN** a gateway pod is inspected
- **THEN** `automountServiceAccountToken` is `false`

#### Scenario: Secret create for generated webhook secrets
- **WHEN** the chart is rendered with default values
- **THEN** the control plane's instance Role allows `create`, `update` and `delete` on `secrets`, and not `patch`, `list` or `watch`

#### Scenario: No Secret create when every secret is provided
- **WHEN** every plugin sets `webhookSecret.existingSecret`
- **THEN** the control plane's instance Role still allows `create`, `update` and `delete` on `secrets`, for persona signing keys and data keys

### Requirement: No Secret access in the sandbox namespace
The chart SHALL grant the control plane no access to Secrets in the sandbox namespace.

#### Scenario: No Secret access with image pull secrets
- **WHEN** the chart is rendered with `sandbox.imagePullSecrets` set
- **THEN** the control plane's sandbox Role grants no verb on `secrets`

### Requirement: Certificates
The chart SHALL create (or reference) a private CA Issuer usable by cert-manager csi-driver, and Certificates for the control plane (agent and internal ports) and the gateway, all issued by that CA. The gateway certificate SHALL include the gateway Service's DNS names used in Git proxy URLs.

#### Scenario: Gateway authenticates to the control plane
- **WHEN** a gateway pod connects to the control plane's internal port
- **THEN** both sides present certificates issued by the instance's private CA

#### Scenario: Git proxy name verified
- **WHEN** a sandbox connects to `df-gateway.df.svc:8443`
- **THEN** the gateway's certificate is valid for that name

### Requirement: Instance network policies
The chart SHALL restrict the instance namespace: control plane ingress only from the sandbox namespace (agent port), gateway pods (internal port) and the ingress controller (UI); gateway ingress only from the sandbox namespace (proxy and Git ports) and control plane pods (internal port). No rule SHALL allow the health ports; the kubelet reaches them as node traffic.

#### Scenario: Sandbox cannot reach the UI port
- **WHEN** a sandbox pod connects to the control plane's UI port
- **THEN** the connection is dropped

#### Scenario: Sandbox reaches the Git port
- **WHEN** a sandbox pod connects to the gateway's Git port
- **THEN** the connection is accepted

#### Scenario: Health ports closed to pods
- **WHEN** the chart is rendered with defaults, and again with `networkPolicy.ingressController.allowAll: true`
- **THEN** every ingress rule of both NetworkPolicies has a `ports` list, no rule of the control plane policy names `controlPlane.ports.health`, and no rule of the gateway policy names `gateway.ports.health`

### Requirement: Probe wiring
The chart SHALL offer `controlPlane.ports.health` and `gateway.ports.health` (default `8081` each), render them as `server.healthPort` and `gateway.healthPort` of the instance configuration, and point the liveness (`/healthz`) and readiness (`/readyz`) probes of both Deployments at them. No Service and no HTTPRoute SHALL expose a health port.

#### Scenario: Control plane probes
- **WHEN** the chart is rendered with defaults
- **THEN** the control plane container declares port `health` 8081, and its liveness and readiness probes call `/healthz` and `/readyz` on port `health`

#### Scenario: Gateway probes
- **WHEN** the chart is rendered with defaults
- **THEN** the gateway container declares port `health` 8081, the instance configuration has `gateway.healthPort: 8081`, and its liveness and readiness probes call `/healthz` and `/readyz` on port `health`

#### Scenario: Health port not published
- **WHEN** the chart is rendered with `httpRoute.enabled: true`
- **THEN** the control plane and gateway Services have no port named `health`, and the HTTPRoute's backend port is `controlPlane.ports.http`

#### Scenario: Health port is required
- **WHEN** the chart is rendered with `controlPlane.ports.health: null`
- **THEN** rendering fails schema validation

### Requirement: Distinct health ports
The chart SHALL fail the render when `controlPlane.ports.health` equals another port of the control plane (`http`, `agent`, `internalGrpc`, `telemetry.metrics.port`) or `gateway.ports.health` equals another port of the gateway (`proxy`, `git`, `internalGrpc`, `telemetry.metrics.port`). The error SHALL name both keys.

#### Scenario: Existing values use 8081
- **WHEN** an existing values file sets `controlPlane.ports.http: 8081` and leaves `controlPlane.ports.health` at its default
- **THEN** rendering fails with an error naming `controlPlane.ports.health` and `controlPlane.ports.http`

#### Scenario: Gateway port clash
- **WHEN** the chart is rendered with `gateway.ports.git: 8081`
- **THEN** rendering fails with an error naming `gateway.ports.health` and `gateway.ports.git`

### Requirement: Readiness probe timeout
The control plane's readiness probe SHALL set `timeoutSeconds` longer than the database ping timeout of `/readyz` (2 seconds), so that the kubelet sees the `503` of a slow database instead of cutting the call short.

#### Scenario: Probe timeout
- **WHEN** the chart is rendered with defaults
- **THEN** the control plane's readiness probe has `timeoutSeconds: 3`

### Requirement: Logging values
The chart SHALL expose `logging.format` (`text` or `json`, default `text`) and the log levels `controlPlane.logLevel`, `gateway.logLevel` and `sandbox.logLevel` (default `info` each). The values schema SHALL reject any other `logging.format`.

#### Scenario: Invalid format rejected
- **WHEN** the chart is rendered with `logging.format: logfmt`
- **THEN** rendering fails schema validation

### Requirement: Logging wiring
The chart SHALL set `DF_LOG_FORMAT` from `logging.format` on the control plane, gateway and migrate containers, `RUST_LOG` from `controlPlane.logLevel` on the control plane and migrate containers, `RUST_LOG` from `gateway.logLevel` on the gateway container, and `sandbox.logLevel` in the instance config.

#### Scenario: JSON logging for the whole instance
- **WHEN** the chart is rendered with `logging.format: json`
- **THEN** the control plane, gateway and migrate containers have `DF_LOG_FORMAT=json`

#### Scenario: Gateway at debug
- **WHEN** the chart is rendered with `gateway.logLevel: debug`
- **THEN** the gateway container has `RUST_LOG=debug` and the control plane container has `RUST_LOG=info`

#### Scenario: Sandbox level in instance config
- **WHEN** the chart is rendered with `sandbox.logLevel: debug`
- **THEN** the instance config contains `sandbox.logLevel: debug`

### Requirement: Sandbox Landlock value
The chart SHALL expose `sandbox.landlock` (`enforce` or `disabled`, default `enforce`) and render it as `sandbox.landlock` in the instance config. The values schema SHALL reject any other value.

#### Scenario: Default
- **WHEN** the chart is rendered without `sandbox.landlock`
- **THEN** the instance config contains `sandbox.landlock: enforce`

#### Scenario: Opt-out
- **WHEN** the chart is rendered with `sandbox.landlock: disabled`
- **THEN** the instance config contains `sandbox.landlock: disabled`

#### Scenario: Invalid value rejected
- **WHEN** the chart is rendered with `sandbox.landlock: best-effort`
- **THEN** rendering fails schema validation

### Requirement: Telemetry values
The chart SHALL expose `telemetry.metrics.exporters` (list of `prometheus` and `otlp`, default `[prometheus]`; empty disables metrics), `telemetry.metrics.port` (default `9464`), `telemetry.traces.enabled` (default `false`), `telemetry.traces.sampler`, `telemetry.traces.samplerArg`, and `telemetry.otlp.endpoint`, `.protocol` (only `grpc`), `.insecure` and `.headersSecret`. The values schema SHALL reject any other `telemetry.otlp.protocol`.

#### Scenario: Unsupported OTLP protocol
- **WHEN** the chart is rendered with `telemetry.otlp.protocol: http/protobuf`
- **THEN** rendering fails schema validation

### Requirement: OTLP endpoint required
When no `telemetry.otlp.endpoint` is set, the values schema SHALL reject selecting the `otlp` exporter and enabling traces; with an endpoint both are valid.

#### Scenario: OTLP without endpoint
- **WHEN** the chart is rendered with `telemetry.traces.enabled: true` and no endpoint
- **THEN** rendering fails schema validation

### Requirement: Telemetry wiring
The chart SHALL render the telemetry values as the standard `OTEL_*` variables on the control plane and gateway containers. `telemetry.otlp.headersSecret` SHALL name an existing Secret whose `headers` key becomes `OTEL_EXPORTER_OTLP_HEADERS`.

#### Scenario: Defaults
- **WHEN** the chart is rendered with default values
- **THEN** control plane and gateway have `OTEL_METRICS_EXPORTER=prometheus`, `OTEL_TRACES_EXPORTER=none` and a `metrics` container port 9464

#### Scenario: OTLP with auth headers
- **WHEN** the chart is rendered with `telemetry.metrics.exporters: [otlp]`, an endpoint and `telemetry.otlp.headersSecret: otel-auth`
- **THEN** `OTEL_EXPORTER_OTLP_HEADERS` is read from Secret `otel-auth`, key `headers`, and no `metrics` port is exposed

### Requirement: Metrics scraping
With `prometheus` among the exporters the control plane and gateway Services SHALL expose a `metrics` port. With `telemetry.metrics.serviceMonitor.enabled: true` the chart SHALL create one `ServiceMonitor` per component with the configured labels and interval.

#### Scenario: ServiceMonitor
- **WHEN** the chart is rendered with `telemetry.metrics.serviceMonitor.enabled: true`, `labels: {release: prometheus}` and `networkPolicy.metricsScraper.namespaceSelector: {kubernetes.io/metadata.name: monitoring}`
- **THEN** a `ServiceMonitor` for control plane and gateway selects their `metrics` port and carries `release: prometheus`

### Requirement: Scraper network access
With network policies enabled the chart SHALL allow ingress to the metrics port only from `networkPolicy.metricsScraper` (namespace and optional pod selector); the sandbox namespace SHALL never be allowed to reach it.

#### Scenario: Scraper ingress
- **WHEN** the chart is rendered with `networkPolicy.metricsScraper.namespaceSelector: {kubernetes.io/metadata.name: monitoring}`
- **THEN** the control plane and gateway NetworkPolicies allow TCP 9464 from the `monitoring` namespace only

### Requirement: Scraper selector validation
A `networkPolicy.metricsScraper.namespaceSelector` that selects the sandbox namespace by `kubernetes.io/metadata.name` SHALL fail the render; other labels the sandbox namespace shares with the selector are not checked (its default-deny egress still applies). With network policies enabled and the `ServiceMonitor`s rendered, an empty `namespaceSelector` SHALL fail the render; with network policies disabled no selector is required.

#### Scenario: Scraper selector names the sandbox namespace
- **WHEN** the chart is rendered with `networkPolicy.metricsScraper.namespaceSelector` set to `kubernetes.io/metadata.name: <sandboxNamespace.name>`
- **THEN** rendering fails

#### Scenario: ServiceMonitor without scraper selector
- **WHEN** the chart is rendered with `telemetry.metrics.serviceMonitor.enabled: true`, `networkPolicy.enabled: true` and an empty `networkPolicy.metricsScraper.namespaceSelector`
- **THEN** rendering fails with an error naming `networkPolicy.metricsScraper.namespaceSelector`

#### Scenario: ServiceMonitor without NetworkPolicy
- **WHEN** the chart is rendered with `telemetry.metrics.serviceMonitor.enabled: true` and `networkPolicy.enabled: false`
- **THEN** both `ServiceMonitor`s render without a scraper selector

### Requirement: Harness image values
The chart SHALL offer `image.harness.<name>.repository`, `.tag` and `.digest` for `claudeCode`, `opencode` and `mistralVibe` (digest wins over tag; an empty tag and an empty digest fail the render, since the tag is the harness version, not the chart version) and render the resulting references as `harness.claudeCode.image`, `harness.opencode.image` and `harness.mistralVibe.image` of the instance configuration.

#### Scenario: Tag
- **WHEN** the repository is `registry.example.org/claude-harness` and the tag `0.95.0`
- **THEN** the instance configuration has `image: "registry.example.org/claude-harness:0.95.0"`

#### Scenario: Digest
- **WHEN** a digest `sha256:…` is set
- **THEN** the reference is `registry.example.org/claude-harness@sha256:…`

#### Scenario: OpenCode image
- **WHEN** `image.harness.opencode.repository` is `registry.example.org/opencode-harness` and the tag `2.2.5`
- **THEN** the instance configuration has `harness.opencode.image: "registry.example.org/opencode-harness:2.2.5"`

#### Scenario: Mistral Vibe image
- **WHEN** `image.harness.mistralVibe.repository` is `registry.example.org/mistral-vibe-harness` and the tag `3.2.4`
- **THEN** the instance configuration has `harness.mistralVibe.image: "registry.example.org/mistral-vibe-harness:3.2.4"`

#### Scenario: Missing harness version
- **WHEN** `image.harness.opencode.tag` and `image.harness.opencode.digest` are empty
- **THEN** the render fails with a message naming `image.harness.opencode.tag`

#### Scenario: Missing Mistral Vibe version
- **WHEN** `image.harness.mistralVibe.tag` and `image.harness.mistralVibe.digest` are empty
- **THEN** the render fails with a message naming `image.harness.mistralVibe.tag`

### Requirement: Image volumes and Kubernetes version
The chart SHALL declare `kubeVersion: ">=1.36.0-0"` and SHALL NOT offer a runtime delivery setting; the runtime and harness images are always delivered as image volumes.

#### Scenario: Older cluster
- **WHEN** the chart is installed on Kubernetes 1.35
- **THEN** Helm refuses the installation with the unsatisfied `kubeVersion`

#### Scenario: No delivery setting
- **WHEN** the chart is rendered
- **THEN** the instance configuration has no `runtimeDelivery` key and `values.yaml` has no `sandboxNamespace.runtimeDelivery`

### Requirement: Plugin images
For each `plugins.<name>` entry with an image, the chart SHALL mount it as a read-only image volume at `/plugins/<name>` in the control plane pod and SHALL write the path `/plugins/<name>/plugin.wasm`, call timeout, memory limit, settings and, when set, `hosts` and `authScheme` to the instance config. An entry without an image SHALL require `path` and render only the config. Default values SHALL configure `forgejo`, and `github` for `github.com`, with plugin images of the chart's app version.

#### Scenario: Default release
- **WHEN** the chart is rendered with default values
- **THEN** the control plane pod has image volumes with the Forgejo and GitHub plugin images mounted read-only at `/plugins/forgejo` and `/plugins/github`, and the instance config sets `plugins.forgejo.path` to `/plugins/forgejo/plugin.wasm` and `plugins.github.path` to `/plugins/github/plugin.wasm`

#### Scenario: Pinned digest
- **WHEN** `plugins.forgejo.image.digest` is set
- **THEN** the image volume references the image by that digest

#### Scenario: Plugin baked into a custom image
- **WHEN** `plugins.forgejo` has no image and `path: /custom/forgejo.wasm`
- **THEN** no image volume is rendered and the instance config sets `plugins.forgejo.path` to `/custom/forgejo.wasm`

#### Scenario: Entry without image or path
- **WHEN** a plugin entry has neither an image nor a path
- **THEN** rendering fails with a message naming the plugin

#### Scenario: Routing values
- **WHEN** `plugins.github.hosts` is set to `[{host: github.com, apiUrl: https://api.github.com}, {host: ghe.example.org, apiUrl: https://ghe.example.org/api/v3}]` and `authScheme` to `bearer`
- **THEN** the instance config contains both routes and `authScheme` unchanged under `plugins.github`

#### Scenario: Default routes
- **WHEN** the chart is rendered with default values
- **THEN** `plugins.forgejo` in the instance config has no `hosts`, so it is the default plugin, and `plugins.github` has `authScheme: bearer` and `hosts: [{host: github.com, apiUrl: https://api.github.com}]`

#### Scenario: Default release has no hosts
- **WHEN** the chart is rendered with default values
- **THEN** `plugins.forgejo` in the instance config has no `hosts`, so it serves every project on a host no other plugin claims

#### Scenario: Entry removed
- **WHEN** `plugins.github` is set to `null`
- **THEN** no `plugin-github` volume is rendered, the instance config has no `github` entry, and projects on `github.com` go to the default plugin

### Requirement: Plugin names
Plugin names under `plugins` SHALL be lowercase DNS labels of at most 54 characters, so that the volume name `plugin-<name>` is a valid DNS label.

#### Scenario: Invalid plugin name
- **WHEN** a plugin entry is named `My_Plugin`
- **THEN** rendering fails with a values schema error naming the plugin

### Requirement: Plugin upgrades without storage
A changed plugin image reference SHALL roll the control plane pods. Plugins SHALL NOT require persistent volumes, and the control plane SHALL stay a Deployment with rolling updates.

#### Scenario: Plugin upgrade
- **WHEN** only the Forgejo plugin digest changes in an upgrade
- **THEN** the control plane Deployment performs a rolling update and no PersistentVolumeClaim is created

### Requirement: Gateway Git settings
The chart SHALL expose the gateway's Git port (default 8443) on the gateway Service and mount an `emptyDir` with a configurable size limit for repository mirrors. The maximum push size SHALL be configurable.

#### Scenario: Default values
- **WHEN** the chart is rendered with default values
- **THEN** the gateway Service has a port `git` 8443 and the gateway pod mounts a mirror `emptyDir` with a size limit

### Requirement: First-party image tags follow the chart version
The control plane, runtime and test project image values SHALL default to an empty tag, so that each renders as `<repository>:<chart appVersion>`. A set digest SHALL win over the tag, and a set tag SHALL win over `appVersion`.

#### Scenario: Default values
- **WHEN** chart `2026.11.0` is rendered with its default values
- **THEN** the control plane image is `ghcr.io/prskr/dark-factory/control-plane:2026.11.0` and the runtime image `ghcr.io/prskr/dark-factory/runtime:2026.11.0`

#### Scenario: Pinned tag
- **WHEN** `image.controlPlane.tag` is `2026.10.3`
- **THEN** the control plane image is `ghcr.io/prskr/dark-factory/control-plane:2026.10.3`

### Requirement: Lifecycle event signing key
With `lifecycleEvents.signingKey.existingSecret` empty, the chart SHALL create a cert-manager Certificate from the chart's issuer with an Ed25519 private key and `rotationPolicy: Never`. With it set, the chart SHALL use that Secret instead. The chart SHALL mount the key (`lifecycleEvents.signingKey.key`, default `tls.key`) into the control plane read-only.

#### Scenario: Default key from cert-manager
- **WHEN** the chart is rendered with default values
- **THEN** a Certificate with `privateKey.algorithm: Ed25519` and `rotationPolicy: Never` exists and its Secret's `tls.key` is mounted into the control plane

#### Scenario: Existing secret
- **WHEN** the chart is rendered with `lifecycleEvents.signingKey.existingSecret: df-events-key`
- **THEN** no signing key Certificate is rendered and key `tls.key` of Secret `df-events-key` is mounted

### Requirement: Instance subscriptions values
The chart SHALL expose `lifecycleEvents.subscriptions`, a list of objects with `url` (required) and `events` (list of event types, default empty), and render it into the control plane configuration. The values schema SHALL reject unknown event types and entries without a URL.

#### Scenario: Subscription rendered
- **WHEN** the chart is rendered with one subscription `{url: http://audit.svc/events, events: [sandbox.destroyed]}`
- **THEN** the control plane configuration contains that subscription

#### Scenario: Unknown event type
- **WHEN** a subscription lists `sandbox.started`
- **THEN** rendering fails schema validation

### Requirement: Extra control plane arguments
The chart SHALL expose `controlPlane.extraArgs`, a list of strings (default empty), and append each value quoted to the control plane's `serve` arguments.

#### Scenario: Extra argument rendered
- **WHEN** the chart is rendered with `controlPlane.extraArgs: [--unrestricted-project-subscriptions]`
- **THEN** the control plane container's arguments end with `serve` followed by `--unrestricted-project-subscriptions`

#### Scenario: Default
- **WHEN** the chart is rendered with default values
- **THEN** the control plane container's arguments end with `serve`

### Requirement: Plugin webhook secrets
`plugins.<name>.webhookSecret` SHALL accept `{existingSecret, key, ref}`, all optional. A set `ref` SHALL render as `webhookSecret.ref` without generation; else `existingSecret` as `k8s://<existingSecret>/<key>` read only (`key` default `secret`); else, with generation, `k8s://<fullname>-webhook-<name>/secret`, or `<generatedPrefix>/<fullname>-webhook-<name>` with `secretStore.generatedPrefix`. The chart SHALL NOT create or mount webhook Secrets.

#### Scenario: Secret reference
- **WHEN** `plugins.forgejo.webhookSecret` is `{existingSecret: forge-webhooks, key: forgejo}`
- **THEN** the instance config has `webhookSecret.ref: "k8s://forge-webhooks/forgejo"` and `generate: false`, and no webhook volume is rendered

#### Scenario: Default values
- **WHEN** the chart is rendered with default values and release name `dark-factory`
- **THEN** the instance config has `webhookSecret.ref: "k8s://dark-factory-webhook-forgejo/secret"` and `generate: true`, and the chart renders no Secret for it

#### Scenario: Explicit reference
- **WHEN** `plugins.forgejo.webhookSecret.ref` is `bao://secret/forge/webhooks#forgejo`
- **THEN** the instance config has that `webhookSecret.ref` and `generate: false`

#### Scenario: Generated in the default store
- **WHEN** `secretStore.generatedPrefix` is `bao://secret/dark-factory`, release name `dark-factory`, and `plugins.forgejo.webhookSecret` is empty
- **THEN** the instance config has `webhookSecret.ref: "bao://secret/dark-factory/dark-factory-webhook-forgejo"` and `generate: true`

#### Scenario: Existing Kubernetes Secret with a plugin default store
- **WHEN** `secretStore.generatedPrefix` is set and `plugins.forgejo.webhookSecret.existingSecret` is `forge-webhooks`
- **THEN** the instance config has `webhookSecret.ref: "k8s://forge-webhooks/secret"` and `generate: false`

#### Scenario: Rendering is stable
- **WHEN** the chart is rendered twice with the same values
- **THEN** both renders are identical

### Requirement: Code theme values
The chart SHALL expose `web.codeTheme.light` (default `InspiredGitHub`) and `web.codeTheme.dark` (default `base16-ocean.dark`) and render them as `web.codeTheme.light` and `web.codeTheme.dark` of the instance configuration. The values schema SHALL reject any name outside the bundled themes: `InspiredGitHub`, `Solarized (light)`, `Solarized (dark)`, `base16-ocean.light`, `base16-ocean.dark`, `base16-eighties.dark`, `base16-mocha.dark`.

#### Scenario: Defaults
- **WHEN** a release is rendered without code theme values
- **THEN** the instance configuration has `codeTheme` with `light: "InspiredGitHub"` and `dark: "base16-ocean.dark"` under `web`

#### Scenario: Theme name with spaces
- **WHEN** `web.codeTheme.dark` is `Solarized (dark)`
- **THEN** the instance configuration has `dark: "Solarized (dark)"`, quoted

#### Scenario: Unknown theme
- **WHEN** `web.codeTheme.light` is `Monokai`
- **THEN** rendering fails with a schema error

### Requirement: Artifact limit values
The chart SHALL expose `artifacts.maxTextBytes` (default 1048576), `artifacts.maxImageBytes` (default 3932160) and `artifacts.maxPerTask` (default 50) and render them under `artifacts` of the instance configuration. The values schema SHALL reject byte limits below 1 or above 8388608 (8 MiB, the most the runtime sends) and a per-task count below 1.

#### Scenario: Defaults
- **WHEN** a release is rendered without artifact values
- **THEN** the instance configuration has `maxTextBytes: 1048576`, `maxImageBytes: 3932160` and `maxPerTask: 50` under `artifacts`

#### Scenario: Image limit above the runtime cap
- **WHEN** `artifacts.maxImageBytes` is 10485760
- **THEN** rendering fails with a schema error

### Requirement: Sandbox image pull secret values
The chart SHALL offer `sandbox.imagePullSecrets` (default `[]`), a list of references `{ name: "<Secret>" }` to existing Secrets in the sandbox namespace, and render their names as `sandbox.imagePullSecrets` of the instance configuration. The chart SHALL NOT create these Secrets and SHALL NOT fall back to `image.pullSecrets`. The values schema SHALL reject an entry without a non-empty `name`.

#### Scenario: Pull secrets set
- **WHEN** `sandbox.imagePullSecrets` is `[{ name: corp-mirror }]`
- **THEN** the instance configuration has `sandbox.imagePullSecrets: ["corp-mirror"]` and the chart renders no Secret named `corp-mirror`

#### Scenario: Default
- **WHEN** the chart is rendered with default values
- **THEN** the instance configuration has no `sandbox.imagePullSecrets` entries

#### Scenario: Independent of the instance pull secrets
- **WHEN** `image.pullSecrets` is `[{ name: release-registry }]` and `sandbox.imagePullSecrets` is empty
- **THEN** the instance configuration has no `sandbox.imagePullSecrets` entries

#### Scenario: Entry without a name
- **WHEN** `sandbox.imagePullSecrets` is `[{ name: "" }]`
- **THEN** the render fails schema validation

### Requirement: Sandbox pod values
The chart SHALL take every setting of the sandbox pod from `sandbox.*` and every setting of the sandbox namespace and its objects from `sandboxNamespace.*`. `sandbox.runtimeClassName` (default `""`) and `sandbox.serviceAccountName` (default `dark-factory-sandbox`) SHALL be rendered as the instance configuration keys of the same name; the chart SHALL create the ServiceAccount under that name. A render with one of the old keys below `sandboxNamespace` SHALL fail with a message naming the new key.

#### Scenario: Runtime class
- **WHEN** the chart is rendered with `sandbox.runtimeClassName: kata`
- **THEN** the instance configuration has `sandbox.runtimeClassName: kata`

#### Scenario: Service account
- **WHEN** the chart is rendered with `sandboxNamespace.create: true` and `sandbox.serviceAccountName: agents`
- **THEN** the instance configuration has `sandbox.serviceAccountName: agents` and the chart renders a ServiceAccount `agents` in the sandbox namespace

#### Scenario: Old keys rejected
- **WHEN** the chart is rendered with `sandboxNamespace.runtimeClassName: kata`
- **THEN** rendering fails with a message that `sandboxNamespace.runtimeClassName` moved to `sandbox.runtimeClassName`; the same holds for `imagePullSecrets` and `serviceAccountName`

### Requirement: Sandbox scheduling values
The chart SHALL offer `sandbox.nodeSelector` (map of label key to value, default `{}`), `sandbox.tolerations` (list of Kubernetes tolerations, default `[]`) and `sandbox.affinity` (Kubernetes affinity, default `{}`) and render them under the same keys in the instance configuration. The values schema SHALL reject a non-string node selector value, a toleration with an unknown field, operator or effect, and an affinity key other than `nodeAffinity`, `podAffinity` and `podAntiAffinity`.

#### Scenario: Dedicated sandbox nodes
- **WHEN** the chart is rendered with `sandbox.nodeSelector: {dark-factory.io/pool: sandbox}` and `sandbox.tolerations: [{key: dark-factory.io/sandbox, operator: Exists, effect: NoSchedule}]`
- **THEN** the instance configuration has the same `sandbox.nodeSelector` and `sandbox.tolerations`

#### Scenario: Soft spread of sandboxes
- **WHEN** the chart is rendered with a `sandbox.affinity` that has a preferred pod anti-affinity on `kubernetes.io/hostname`
- **THEN** the instance configuration has the same `sandbox.affinity`

#### Scenario: Default
- **WHEN** the chart is rendered with default values
- **THEN** the instance configuration has no `sandbox.nodeSelector` entries, no `sandbox.tolerations` entries and no `sandbox.affinity`

#### Scenario: Unknown affinity key rejected
- **WHEN** the chart is rendered with `sandbox.affinity: {antiAffinity: {}}`
- **THEN** rendering fails schema validation

#### Scenario: Unknown operator rejected
- **WHEN** the chart is rendered with a `sandbox.tolerations` entry with operator `In`
- **THEN** rendering fails schema validation

#### Scenario: Non-string label value rejected
- **WHEN** the chart is rendered with `sandbox.nodeSelector: {dedicated: true}`
- **THEN** rendering fails schema validation

### Requirement: Sandbox resource values
The chart SHALL offer `sandbox.resources` with `requests` and `limits` (maps of resource name to quantity) with defaults in `values.yaml`, and render both maps as `sandbox.resources` of the instance configuration, a missing map as empty and every quantity as a string. Overrides follow Helm's value merging. The values schema SHALL reject an unknown key below `sandbox.resources` and a quantity that is neither a string nor a number.

#### Scenario: Default
- **WHEN** the chart is rendered with default values
- **THEN** the instance configuration has `sandbox.resources` with requests `cpu: 250m`, `memory: 512Mi` and limits `cpu: "2"`, `memory: 4Gi`

#### Scenario: Override merges per key
- **WHEN** the chart is rendered with `sandbox.resources.limits.memory: 8Gi`
- **THEN** the instance configuration has `sandbox.resources.limits` `{cpu: "2", memory: 8Gi}` and the default requests

#### Scenario: Entry removed with null
- **WHEN** the chart is rendered with `sandbox.resources.limits.cpu: null` and `sandboxNamespace.create: false`
- **THEN** the instance configuration has `sandbox.resources.limits` `{memory: 4Gi}` without a `cpu` entry

#### Scenario: Map removed with null
- **WHEN** the chart is rendered with `sandbox.resources: {requests: null, limits: null}` and `sandboxNamespace.create: false`
- **THEN** the instance configuration has `sandbox.resources` with empty `requests` and empty `limits`, and sandbox pods get no resources from Dark Factory

#### Scenario: Numeric quantity accepted
- **WHEN** the chart is rendered with `sandbox.resources.limits.cpu: 2` (a number)
- **THEN** the instance configuration has `sandbox.resources.limits.cpu: "2"` (a string)

#### Scenario: Other quantity types rejected
- **WHEN** the chart is rendered with `sandbox.resources.limits.cpu: true`
- **THEN** rendering fails schema validation

### Requirement: Sandbox resources fit the quota
When the chart renders the sandbox namespace (`sandboxNamespace.create: true`) the render SHALL fail unless `sandbox.resources` sets requests and limits for both `cpu` and `memory`, with a message naming the missing keys and the `ResourceQuota`.

#### Scenario: Memory limit removed
- **WHEN** the chart is rendered with `sandboxNamespace.create: true` and `sandbox.resources.limits.memory: null`
- **THEN** rendering fails with a message naming `sandbox.resources.limits.memory`

#### Scenario: Defaults pass
- **WHEN** the chart is rendered with `sandboxNamespace.create: true` and default values
- **THEN** rendering succeeds

#### Scenario: Existing namespace
- **WHEN** the chart is rendered with `sandboxNamespace.create: false` and `sandbox.resources: {requests: null, limits: null}`
- **THEN** rendering succeeds

### Requirement: Control plane and gateway anti-affinity
The chart SHALL give the control plane and the gateway pods a pod anti-affinity against the pods of the same component, release and revision (`pod-template-hash`) on the same node (`kubernetes.io/hostname`), selected by `controlPlane.podAntiAffinity` and `gateway.podAntiAffinity`: `soft` (default, preferred with weight 100), `hard` (required) or `none` (no anti-affinity). The values schema SHALL reject any other value.

#### Scenario: Default soft rule
- **WHEN** the chart is rendered with default values
- **THEN** the control plane and the gateway Deployments each have a preferred pod anti-affinity with topology key `kubernetes.io/hostname` that selects only their own component's pods of the release

#### Scenario: Single-node cluster
- **WHEN** a release with the default values and `gateway.replicas: 2` is installed on a cluster with one node
- **THEN** both gateway pods are scheduled on that node

#### Scenario: Hard rule
- **WHEN** the chart is rendered with `gateway.podAntiAffinity: hard`
- **THEN** the gateway Deployment has a required pod anti-affinity with topology key `kubernetes.io/hostname` and `matchLabelKeys: [pod-template-hash]`

#### Scenario: Hard rule does not block a rollout
- **WHEN** `gateway.podAntiAffinity` is `hard`, `gateway.replicas` is 2, the cluster has 2 nodes with room for one more gateway pod each, and the gateway pod template changes
- **THEN** the rollout completes, because the new pods do not count the old revision's pods; an old and a new gateway pod may share a node until the old one ends

#### Scenario: No rule
- **WHEN** the chart is rendered with `controlPlane.podAntiAffinity: none`
- **THEN** the control plane Deployment has no `affinity`

#### Scenario: Invalid preset rejected
- **WHEN** the chart is rendered with `controlPlane.podAntiAffinity: strict`
- **THEN** rendering fails schema validation

### Requirement: Control plane and gateway affinity override
The chart SHALL offer `controlPlane.affinity` and `gateway.affinity` (default `{}`). A non-empty value SHALL be rendered as the pod's `affinity` as is and replace the anti-affinity preset of that component.

#### Scenario: Zone spreading
- **WHEN** the chart is rendered with a `gateway.affinity` that has a pod anti-affinity with topology key `topology.kubernetes.io/zone`
- **THEN** the gateway Deployment has exactly that `affinity` and no `kubernetes.io/hostname` rule

#### Scenario: Empty override keeps the preset
- **WHEN** the chart is rendered with `controlPlane.affinity: {}`
- **THEN** the control plane Deployment has the anti-affinity of `controlPlane.podAntiAffinity`

### Requirement: No sandbox LimitRange
The chart SHALL NOT create a LimitRange in the sandbox namespace: the size of sandbox pods comes only from `sandbox.resources`. A render with `sandboxNamespace.limitRange` SHALL fail with a message pointing to `sandbox.resources`.

#### Scenario: No LimitRange
- **WHEN** the chart is rendered with `sandboxNamespace.create: true`
- **THEN** it renders a ResourceQuota and no LimitRange in the sandbox namespace

#### Scenario: Removed limitRange value
- **WHEN** the chart is rendered with `sandboxNamespace.limitRange.defaultCpu: "2"`
- **THEN** rendering fails with a message naming `sandbox.resources`

### Requirement: Secret store plugin values
For each `secretStore.plugins.<name>` with an image, the chart SHALL mount it read-only at `/secret-stores/<name>` and render the entry with path `/secret-stores/<name>/plugin.wasm`, `scheme`, `settings`, `extraHosts`, limits and `settingsDir: /etc/dark-factory/secret-stores/<name>`. An entry without an image SHALL require `path`. `secretStore.cacheTtlSeconds` and a set `secretStore.generatedPrefix` SHALL be rendered.

#### Scenario: Default values
- **WHEN** the chart is rendered with default values
- **THEN** the instance config has `secretStore.cacheTtlSeconds: 30`, no `generatedPrefix`, no `secretStore.plugins` entry, and no secret store volume

#### Scenario: OpenBao plugin
- **WHEN** `secretStore.plugins.openbao` sets the OpenBao plugin image, `scheme: bao` and `settings: {base-url: https://bao.example.org, auth-method: kubernetes, role: dark-factory}`
- **THEN** the control plane mounts the image at `/secret-stores/openbao` and the instance config has these values with path `/secret-stores/openbao/plugin.wasm`

#### Scenario: Plugin baked into a custom image
- **WHEN** `secretStore.plugins.openbao` has no image and `path: /custom/openbao.wasm`
- **THEN** no secret store image volume is rendered and the instance config sets `secretStore.plugins.openbao.path` to `/custom/openbao.wasm`

#### Scenario: Entry without image, path or scheme
- **WHEN** `secretStore.plugins.openbao` has neither image nor path, or no `scheme`
- **THEN** rendering fails with a message naming `secretStore.plugins.openbao` and the missing key

### Requirement: Secret store values are consistent
The chart SHALL fail rendering when two `secretStore.plugins` entries share a scheme, when an entry uses scheme `k8s`, or when `secretStore.generatedPrefix` has a scheme no entry serves. Plugin names SHALL be lowercase DNS labels of at most 40 characters.

#### Scenario: Prefix without its plugin
- **WHEN** `secretStore.generatedPrefix` is `bao://secret/dark-factory` and no entry has scheme `bao`
- **THEN** rendering fails with a message naming `secretStore.generatedPrefix`

#### Scenario: Kubernetes scheme for a plugin
- **WHEN** `secretStore.plugins.openbao.scheme` is `k8s`
- **THEN** rendering fails with a message naming `secretStore.plugins.openbao` and `k8s`

#### Scenario: Scheme used twice
- **WHEN** entries `a` and `b` both have `scheme: bao`
- **THEN** rendering fails with a message naming `a`, `b` and `bao`

### Requirement: Secret store plugin login volume
For each `secretStore.plugins.<name>`, the chart SHALL mount read-only the keys of its `existingSecret`, when set, at `/etc/dark-factory/secret-stores/<name>` as `settingsDir`. With `serviceAccountToken.audience` set, it SHALL mount a token for that audience in a separate volume and render it as `settingFiles.jwt`, so a Secret key `jwt` cannot collide with it.

#### Scenario: Login Secret
- **WHEN** `secretStore.plugins.openbao.existingSecret` is `bao-login`
- **THEN** the control plane mounts the keys of Secret `bao-login` into `/etc/dark-factory/secret-stores/openbao`

#### Scenario: Kubernetes login
- **WHEN** `secretStore.plugins.openbao.serviceAccountToken.audience` is `openbao`
- **THEN** a projected service account token with audience `openbao` is mounted at `/var/run/secrets/dark-factory/secret-stores/openbao/jwt` and the instance config has `settingFiles: {jwt: /var/run/secrets/dark-factory/secret-stores/openbao/jwt}`

#### Scenario: Secret key and token with the same name
- **WHEN** `existingSecret` holds a key `jwt` and `serviceAccountToken.audience` is set
- **THEN** the two are mounted at different paths, and the rendered pod passes `kubeconform` validation

### Requirement: Data key values
The chart SHALL expose `dataKey.id` (integer at least 1, default 1), `dataKey.algorithm` (`xchacha20poly1305` or `aes-256-gcm`, default `xchacha20poly1305`) and `dataKey.discardUnreadable` (list of key IDs, default empty) and render them into the instance configuration section `dataKey`. The values schema SHALL reject other algorithms and key IDs below 1. The chart SHALL NOT create the data key Secret.

#### Scenario: Default values
- **WHEN** the chart is rendered with default values
- **THEN** the instance configuration has `dataKey: {id: 1, algorithm: xchacha20poly1305, discardUnreadable: []}` and no Secret `df-db-key-1` is rendered

#### Scenario: Rotation
- **WHEN** the chart is rendered with `dataKey.id: 2` and `dataKey.algorithm: aes-256-gcm`
- **THEN** the instance configuration has `dataKey.id: 2` and `dataKey.algorithm: aes-256-gcm`

#### Scenario: Unknown algorithm
- **WHEN** `dataKey.algorithm` is `aes-128-cbc`
- **THEN** rendering fails schema validation

### Requirement: Build namespace
With `buildNamespace.create: true` the chart SHALL create the build namespace `buildNamespace.name` with Pod Security Admission `baseline`; otherwise it SHALL reference an existing namespace. The chart SHALL NOT create Secrets in it; the operator creates the push Secret there.

#### Scenario: Created namespace
- **WHEN** the chart is rendered with `buildNamespace.create: true` and `name: df-builds`
- **THEN** namespace `df-builds` has the label `pod-security.kubernetes.io/enforce: baseline`

### Requirement: Build network policy
In the build namespace the chart SHALL render a NetworkPolicy for build pods that denies all ingress and allows egress to DNS, to every address outside `buildNamespace.excludedCidrs` (the cluster's pod and service ranges) and outside the link-local ranges `169.254.0.0/16` and `fe80::/10`, and to each entry of `buildNamespace.clusterTargets` (namespace and pod selector with ports, or a CIDR with ports).

#### Scenario: In-cluster registry
- **WHEN** `clusterTargets` lists namespace `registry`, pod label `app=registry`, port 5000
- **THEN** build pods may connect to those pods on port 5000 and to no other in-cluster pod

#### Scenario: Internet egress
- **WHEN** a build pod connects to a public package mirror on port 443
- **THEN** the policy allows it

#### Scenario: Cloud metadata endpoint
- **WHEN** a build step connects to `169.254.169.254`
- **THEN** the policy denies it, also when `excludedCidrs` is empty

### Requirement: Build RBAC
When `imageBuild.enabled` is true the chart SHALL grant the control plane in the build namespace: pods create, get, list, watch and delete; `pods/log` get; configmaps create, get and delete; events get, list and watch; secrets get, limited by `resourceNames` to `imageBuild.pushSecret`. It SHALL NOT grant access to other Secrets, `pods/exec` or `pods/attach` there.

#### Scenario: No Secret access
- **WHEN** `kubectl auth can-i get secrets --as=<control plane SA> -n <build ns>` is evaluated
- **THEN** the answer is `no`

#### Scenario: Push Secret readable
- **WHEN** `imageBuild.pushSecret` is `df-push` and `kubectl auth can-i get secrets/df-push --as=<control plane SA> -n <build ns>` is evaluated
- **THEN** the answer is `yes`, and `list secrets` and `get secrets/other` are `no`

### Requirement: Image build values
The chart SHALL expose `imageBuild.enabled` (default `false`), `registryPrefix`, `pushSecret`, `builder.{image,args}`, `pusher.{image,args}`, `deadlineSeconds` (default 1800), `maxConcurrent` (optional), `resources`, and `sandbox.defaultImage` (optional), and render them into the instance configuration, with `imageBuild.namespace` taken from `buildNamespace.name`. With `imageBuild.enabled: true`, the values schema SHALL require `buildNamespace.name`, `registryPrefix` and `pushSecret`.

#### Scenario: Missing registry prefix
- **WHEN** the chart is rendered with `imageBuild.enabled: true` and no `registryPrefix`
- **THEN** rendering fails naming `imageBuild.registryPrefix`

#### Scenario: Namespace in the rendered configuration
- **WHEN** the chart is rendered with `imageBuild.enabled: true` and `buildNamespace.name: df-builds`
- **THEN** the instance configuration has `imageBuild.namespace: df-builds`

### Requirement: Build retention value
The chart SHALL expose `imageBuild.retentionSeconds` (default 604800) and render it into the instance configuration. The values schema SHALL require an integer of at least 3600.

#### Scenario: Default retention
- **WHEN** the chart is rendered with `imageBuild.enabled: true` and no `retentionSeconds`
- **THEN** the instance configuration has `imageBuild.retentionSeconds: 604800`

#### Scenario: Too short retention
- **WHEN** the chart is rendered with `imageBuild.retentionSeconds: 60`
- **THEN** rendering fails naming `imageBuild.retentionSeconds`

### Requirement: Receiver settings of the control plane chart
The Dark Factory chart SHALL render `webhookReceiver` (`address`, `id`, `publicUrl`, `retention`, `tls.ca`, and `signingKey.ref` only when set) and `plugins.<name>.webhookReceiver` into the instance config. Without `webhookReceiver.address` it SHALL render no `webhookReceiver` section and create nothing for the receiver, and the render SHALL fail naming `plugins.<name>.webhookReceiver` when a plugin opts in. The chart SHALL NOT deploy the receiver: that is the separate chart `webhook-receiver`.

#### Scenario: Default values
- **WHEN** the chart renders with default values
- **THEN** the instance config has no `webhookReceiver` section and no receiver object exists

#### Scenario: Opt-in without an address
- **WHEN** `plugins.github.webhookReceiver` is true and `webhookReceiver.address` is unset
- **THEN** the render fails naming `plugins.github.webhookReceiver`

#### Scenario: Receiver enabled
- **WHEN** `webhookReceiver.address` is `https://receiver.example.org:9443` and no signing key is set
- **THEN** the instance config carries the address and the receiver ID and no `signingKey`, and the control plane may create the key's Secret (`df-webhook-receiver-key`)

### Requirement: Receiver chart
The chart `webhook-receiver` SHALL deploy one receiver replica (strategy `Recreate`) with a PersistentVolumeClaim for the spool, a Service for the webhook port and one for the gRPC port, and an optional `HTTPRoute` (`httpRoute.enabled`, default false) for the webhook port only. With `grpc.tls.certManager.issuerRef` set, it SHALL create a cert-manager `Certificate` for the gRPC port. The configured public keys, the receiver ID and the retention SHALL come from values.

#### Scenario: Defaults
- **WHEN** the chart renders with the required values
- **THEN** it renders a Deployment with one replica, a PVC, two Services and no `HTTPRoute`

#### Scenario: HTTPRoute
- **WHEN** `httpRoute.enabled` is true
- **THEN** the route targets the webhook Service port and never the gRPC port

#### Scenario: cert-manager
- **WHEN** `grpc.tls.certManager.issuerRef.name` is `dark-factory-ca`
- **THEN** a `Certificate` referencing that issuer exists and the gRPC port serves its Secret

#### Scenario: gRPC without certificate
- **WHEN** no gRPC certificate source is set
- **THEN** the render fails naming `grpc.tls`
