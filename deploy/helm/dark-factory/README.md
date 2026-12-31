# Dark Factory Helm Chart (`deploy/helm/dark-factory`)

Deploys a single-tenant Dark Factory instance (`design/deployment.md`, ADR-0031), including:
- Control plane `Deployment` and `Service` (`8080` UI, `9443` agent mTLS gRPC, `9444` internal `PolicyWatch` mTLS gRPC)
- Egress gateway `Deployment` (`gateway.replicas`, default `1`), `PodDisruptionBudget` (only for more than one replica), `Service` (`3128` proxy, `8443` Git proxy), mirror `emptyDir`, and headless `Service` (`9444` internal `Tail` mTLS gRPC, discovered by the control plane for the live egress log)
- `migrate` pre-install/pre-upgrade hook `Job`
- Least-privilege Kubernetes RBAC (`design/deployment.md` §3)
- Dedicated sandbox namespace (`sandboxNamespace.create: true`) with PSA `restricted`, default-deny `NetworkPolicy`, `ResourceQuota` (no `LimitRange`: the sandbox size is `sandbox.resources`), and tokenless `ServiceAccount`
- Private CA behind a `ClusterIssuer` (or reference to an existing `ClusterIssuer`) and mTLS `Certificate`s for control plane and gateway; sandbox pods request their client certificates from the same issuer
- Instance namespace `NetworkPolicy` objects (`design/deployment.md` §5)

The chart requires Kubernetes 1.36 or newer (`kubeVersion`): the runtime and the harness are delivered as image volumes. Sandboxes are plain Pods created by the control plane; no agent-sandbox controller or CRDs are needed. Upgrading a cluster that still has `Sandbox` objects: `design/deployment.md`, section "Migration".

## Values Reference

Every key in `values.yaml` is documented below:

| Key | Type | Default | Description |
|---|---|---|---|
| `nameOverride` | `string` | `""` | Override the chart name used in resource labels and names. |
| `fullnameOverride` | `string` | `""` | Override the full resource name prefix (`<release>-dark-factory`). |
| `instanceName` | `string` | `"dark-factory"` | Logical Dark Factory instance identifier written to `/etc/dark-factory/config.yaml`. |
| `publicUrl` | `string` | `""` | Externally visible base URL of the control plane. Required for the web UI. The OIDC redirect URI is `<publicUrl>/auth/callback`, and the web UI builds the webhook URL from it. Empty renders no `auth` section: `dark-factory serve` then logs a warning and mounts only `/assets/*`, `/lifecycle-events/public-key` and the webhooks; the web UI is unavailable. Replaces `oidc.publicUrl`, which the values schema rejects. See `docs/content/authentication/_index.md`. |
| `image.pullPolicy` | `string` | `"IfNotPresent"` | Image pull policy (`Always`, `IfNotPresent`, `Never`) for control plane, gateway, and migrate pods. |
| `image.pullSecrets` | `list` | `[]` | List of image pull secret references (`[{ name: "..." }]`). |
| `image.controlPlane.repository` | `string` | `"ghcr.io/prskr/dark-factory/control-plane"` | OCI repository for the control plane (`dark-factory`) image. |
| `image.controlPlane.tag` | `string` | `""` | Tag used for the control plane image when `digest` is empty; empty falls back to the chart `appVersion`. |
| `image.controlPlane.digest` | `string` | `""` | Immutable SHA-256 digest (`sha256:...`) overriding `image.controlPlane.tag`. |
| `image.runtime.repository` | `string` | `"ghcr.io/prskr/dark-factory/runtime"` | OCI repository for the `factory-agent` scratch runtime image that sandboxes mount (control plane config `sandbox.runtimeImage`). |
| `image.runtime.tag` | `string` | `""` | Tag used for the runtime image when `digest` is empty; empty falls back to the chart `appVersion`. |
| `image.runtime.digest` | `string` | `""` | Immutable SHA-256 digest (`sha256:...`) overriding `image.runtime.tag`. |
| `image.harness.claudeCode.repository` | `string` | `"ghcr.io/prskr/dark-factory/claude-harness"` | OCI repository of the Claude Code harness image (adapter, Node.js, CLI) that sandboxes mount at `/opt/harness/claude-code`. Rendered as `harness.claudeCode.image`. |
| `image.harness.claudeCode.tag` | `string` | `"0.118.1"` | Tag of the harness image when `digest` is empty (the adapter version). Required when `digest` is empty; the render fails otherwise. |
| `image.harness.claudeCode.digest` | `string` | `""` | Immutable SHA-256 digest (`sha256:...`) overriding `image.harness.claudeCode.tag`. |
| `image.harness.opencode.repository` | `string` | `"ghcr.io/prskr/dark-factory/opencode-harness"` | OCI repository of the OpenCode harness image (release binary and the musl runtime it needs) that sandboxes mount at `/opt/harness/opencode`. Rendered as `harness.opencode.image`. |
| `image.harness.opencode.tag` | `string` | `"2.5.1"` | Tag of the OpenCode harness image when `digest` is empty (the OpenCode version). Required when `digest` is empty; the render fails otherwise. |
| `image.harness.opencode.digest` | `string` | `""` | Immutable SHA-256 digest (`sha256:...`) overriding `image.harness.opencode.tag`. |
| `image.harness.mistralVibe.repository` | `string` | `"ghcr.io/prskr/dark-factory/mistral-vibe-harness"` | OCI repository of the Mistral Vibe harness image (the Vibe prefix with its own Python and C runtime) that sandboxes mount at `/opt/harness/mistral-vibe`. Rendered as `harness.mistralVibe.image`. |
| `image.harness.mistralVibe.tag` | `string` | `"3.2.10"` | Tag of the Mistral Vibe harness image when `digest` is empty (the Vibe version). Required when `digest` is empty; the render fails otherwise. |
| `image.harness.mistralVibe.digest` | `string` | `""` | Immutable SHA-256 digest (`sha256:...`) overriding `image.harness.mistralVibe.tag`. |
| `database.host` | `string` | `"postgres.default.svc"` | PostgreSQL server hostname. |
| `database.port` | `int` | `5432` | PostgreSQL server TCP port. |
| `database.database` | `string` | `"dark_factory"` | PostgreSQL database name. |
| `database.schema` | `string` | `"dark_factory"` | PostgreSQL schema owned by `database.owner.user`. |
| `database.maxConnections` | `int` | `16` | Maximum connection pool size for the control plane `serve` process. |
| `database.app.user` | `string` | `"dark_factory_app"` | Least-privilege PostgreSQL role used by `dark-factory serve`. |
| `database.app.existingSecret` | `string` | `"dark-factory-db-app"` | Name of the existing Secret in the instance namespace containing the application role password. |
| `database.app.passwordKey` | `string` | `"password"` | Key within `database.app.existingSecret` holding the application role password. |
| `database.owner.user` | `string` | `"dark_factory_owner"` | PostgreSQL owner role used exclusively by the `dark-factory migrate` hook Job. |
| `database.owner.existingSecret` | `string` | `"dark-factory-db-owner"` | Name of the existing Secret in the instance namespace containing the owner role password. |
| `database.owner.passwordKey` | `string` | `"password"` | Key within `database.owner.existingSecret` holding the owner role password. |
| `database.migrate.resources.requests.cpu` | `string` | `"50m"` | Migrate Job CPU request. |
| `database.migrate.resources.requests.memory` | `string` | `"64Mi"` | Migrate Job memory request. |
| `database.migrate.resources.limits.cpu` | `string` | `"500m"` | Migrate Job CPU limit. |
| `database.migrate.resources.limits.memory` | `string` | `"256Mi"` | Migrate Job memory limit. |
| `database.migrate.manageAppRole` | `bool` | `true` | When `true`, `dark-factory migrate` mounts `database.app.existingSecret` and creates/rotates `database.app.user`. |
| `oidc.issuerUrl` | `string` | `"https://id.example.com/realms/dark-factory"` | OIDC provider issuer URL for web UI authentication. |
| `oidc.clientId` | `string` | `"dark-factory"` | OIDC relying-party client ID. |
| `oidc.existingSecret` | `string` | `"dark-factory-oidc"` | Name of the Secret in the instance namespace containing the OIDC client secret. |
| `oidc.clientSecretKey` | `string` | `"client-secret"` | Key within `oidc.existingSecret` holding the OIDC client secret. |
| `oidc.rolesClaim` | `string` | `"roles"` | Token claim with the flat role list; the UI requires the role `board-member`. |
| `oidc.extraScopes` | `list` | `[]` | Scopes requested besides `openid` and `profile`, e.g. `[groups, offline_access]` for Dex (`auth.extraScopes` of the instance config). |
| `logging.format` | `text`/`json` | `text` | `DF_LOG_FORMAT` of the control plane, gateway and migrate job (`json`: one JSON object per line). The control plane sets the same format in every sandbox. Other values fail schema validation. |
| `telemetry.metrics.exporters` | `list` | `[prometheus]` | `OTEL_METRICS_EXPORTER` of the control plane and gateway: `prometheus` (scrape endpoint on `telemetry.metrics.port`), `otlp` (push), both, or `[]` (no metrics). `otlp` needs `telemetry.otlp.endpoint`. |
| `telemetry.metrics.port` | `int` | `9464` | Port of `GET /metrics` (`OTEL_EXPORTER_PROMETHEUS_PORT`); exposed as container and Service port `metrics` when `prometheus` is an exporter. |
| `telemetry.metrics.serviceMonitor.enabled` | `bool` | `false` | Render one prometheus-operator `ServiceMonitor` for the control plane and one for the gateway. Needs the CRDs and `prometheus` in `telemetry.metrics.exporters`. Fails the render while `networkPolicy.metricsScraper.namespaceSelector` is empty and the NetworkPolicy is on. |
| `telemetry.metrics.serviceMonitor.labels` | `object` | `{}` | Extra labels of the `ServiceMonitor`s, e.g. `release: prometheus` for kube-prometheus-stack. |
| `telemetry.metrics.serviceMonitor.interval` | `string` | `''` | Scrape interval, e.g. `30s`. Empty: the Prometheus default. |
| `telemetry.traces.enabled` | `bool` | `false` | Export spans of the control plane and gateway over OTLP (`OTEL_TRACES_EXPORTER=otlp`); otherwise `none`. Needs `telemetry.otlp.endpoint`. |
| `telemetry.traces.sampler` | `string` | `parentbased_always_on` | `OTEL_TRACES_SAMPLER`, only rendered with enabled traces. |
| `telemetry.traces.samplerArg` | `string` | `''` | `OTEL_TRACES_SAMPLER_ARG`, e.g. `0.1` with `traceidratio`. Empty: not set. |
| `telemetry.logs.enabled` | `bool` | `false` | Also export the log events of the control plane and gateway over OTLP (`OTEL_LOGS_EXPORTER=otlp`), with the trace ID of the surrounding span; otherwise `none`. stdout does not change. Needs `telemetry.otlp.endpoint`. See [Send logs to the collector](../../../docs/content/observability/telemetry.md#send-logs-to-the-collector). |
| `telemetry.otlp.endpoint` | `string` | `''` | `OTEL_EXPORTER_OTLP_ENDPOINT`. Required with the `otlp` metrics exporter, enabled traces or enabled logs (schema validation fails otherwise). Over `grpc` a value without scheme uses `https`; over `http/protobuf` it must start with `http://` or `https://` (schema validation fails otherwise). |
| `telemetry.otlp.protocol` | `grpc`/`http/protobuf` | `grpc` | `OTEL_EXPORTER_OTLP_PROTOCOL`: gRPC (port 4317) or HTTP/protobuf (port 4318). Other values fail schema validation. |
| `telemetry.otlp.insecure` | `bool` | `false` | `OTEL_EXPORTER_OTLP_INSECURE`: connect without TLS, only over `grpc`; over `http/protobuf` the schema rejects it (the scheme of the endpoint decides). |
| `telemetry.otlp.headersSecret` | `string` | `''` | Name of an existing Secret in the release namespace whose key `headers` becomes `OTEL_EXPORTER_OTLP_HEADERS` (gRPC metadata or HTTP request headers, e.g. `authorization=Bearer ...`). |
| `sandbox.logLevel` | `string` | `info` | Rendered as `sandbox.logLevel` in the instance config; the control plane sets it as `RUST_LOG` of every sandbox. DEBUG adds agent message chunks. |
| `sandbox.gitNetworkTimeoutSeconds` | `int` | `1800` | Time limit of a Git command that talks to the remote in a sandbox (clone, fetch, push, the checkout of a blobless clone). Rendered as `sandbox.gitNetworkTimeoutSeconds` in the instance config; the control plane sets it as `DF_GIT_NETWORK_TIMEOUT_SECONDS` of every sandbox. Local Git commands keep a fixed limit of 5 minutes. Above zero. |
| `sandbox.sharedDirSizeLimit` | `string` | `"1Gi"` | Size limit of the shared directory (`/var/factory/shared`) of a run with sidecars. A Kubernetes quantity above zero; the control plane checks it at startup. Rendered as `sandbox.sharedDirSizeLimit` in the instance config. |
| `sandbox.sidecarDefaultResources` | `object` | requests `100m`/`128Mi`, limits `1`/`1Gi` | `requests` and `limits` a sidecar gets for what its definition doesn't set. The control plane checks the quantities at startup. Remove an entry with `null`. `limits` must not hold `ephemeral-storage`: a limit on a sidecar limits the whole pod, so the control plane refuses to start with it and names the key; use a sidecar's scratch size limit instead. Rendered as `sandbox.sidecarDefaultResources` in the instance config. |
| `sandbox.sidecarDefaultResources.requests.cpu` | `string` or `number` | `100m` | Default CPU request of a sidecar. |
| `sandbox.sidecarDefaultResources.requests.memory` | `string` or `number` | `128Mi` | Default memory request of a sidecar. |
| `sandbox.sidecarDefaultResources.limits.cpu` | `string` or `number` | `"1"` | Default CPU limit of a sidecar. |
| `sandbox.sidecarDefaultResources.limits.memory` | `string` or `number` | `1Gi` | Default memory limit of a sidecar. |
| `sandbox.landlock` | `enforce` or `disabled` | `enforce` | Rendered as `sandbox.landlock` in the instance config; the control plane sets it as `DF_LANDLOCK` of every sandbox. `enforce` confines the harness with Landlock and needs Linux 6.12+ with Landlock enabled (a run on an older kernel fails with `sandbox.landlock_unavailable`); `disabled` runs the harness unrestricted. See [Sandbox filesystem isolation](../../../docs/content/security/sandbox.md). |
| `sandbox.runtimeClassName` | `string` | `""` | Optional Kubernetes `RuntimeClass` for sandbox pods. Empty uses the cluster default runtime; set `"kata"` for microVM isolation. Moved from `sandboxNamespace.runtimeClassName`. |
| `sandbox.serviceAccountName` | `string` | `"dark-factory-sandbox"` | Name of the zero-privilege `ServiceAccount` (`automountServiceAccountToken: false`) of sandbox pods; the chart creates it in the sandbox namespace. Moved from `sandboxNamespace.serviceAccountName`. |
| `sandbox.imagePullSecrets` | `list` | `[]` | References (`[{ name: "..." }]`) to `kubernetes.io/dockerconfigjson` Secrets that you create in the sandbox namespace; every sandbox pod uses them for the project, runtime and harness images. The chart creates no Secret and does not fall back to `image.pullSecrets` (a different namespace). Moved from `sandboxNamespace.imagePullSecrets`. |
| `sandbox.nodeSelector` | `map` | `{}` | Node labels (key to string value) a node must carry to run a sandbox pod. Rendered as `sandbox.nodeSelector` in the instance config. |
| `sandbox.tolerations` | `list` | `[]` | Kubernetes tolerations of sandbox pods (`key`, `operator` `Equal` or `Exists`, `value`, `effect`, `tolerationSeconds`). With `sandbox.nodeSelector` this pins sandboxes to dedicated nodes. |
| `sandbox.affinity` | `map` | `{}` | A Kubernetes `affinity` (`nodeAffinity`, `podAffinity`, `podAntiAffinity`) set on every sandbox pod as is. Empty: none. The control plane checks it at startup. |
| `sandbox.resources.requests.cpu` | `string` or `number` | `250m` | CPU request of the sandbox agent container. |
| `sandbox.resources.requests.memory` | `string` or `number` | `512Mi` | Memory request of the sandbox agent container. |
| `sandbox.resources.limits.cpu` | `string` or `number` | `"2"` | CPU limit of the sandbox agent container (throttles, never kills). |
| `sandbox.resources.limits.memory` | `string` or `number` | `4Gi` | Memory limit of the sandbox agent container; a sandbox above it ends `OOMKilled`. Further entries (such as `ephemeral-storage`) are allowed. Helm merges overrides per key; `null` removes an entry or a whole map. With `sandboxNamespace.create: true` the render fails unless cpu and memory are set in requests and limits (the `ResourceQuota` needs them). The chart renders no `LimitRange`. |
| `sandboxNamespace.create` | `bool` | `true` | Create the sandbox namespace, PSA labels, default-deny NetworkPolicy, ResourceQuota, and sandbox ServiceAccount. |
| `sandboxNamespace.name` | `string` | `"dark-factory-sandboxes"` | Name of the Kubernetes namespace where sandboxes and task PVCs run. Must differ from the release namespace; the render fails otherwise. |
| `sandboxNamespace.storageClass` | `string` | `""` | StorageClass of task PVCs. Empty uses the cluster's default StorageClass. |
| `sandboxNamespace.pvcSize` | `string` | `"20Gi"` | Storage request of task PVCs. |
| `sandboxNamespace.readOnlyDataSizeLimit` | `string` | `"10Gi"` | Size limit of the `emptyDir` that serves as `/data` for a read-only workspace (chats have no PVC). A pod above it is evicted. A Kubernetes quantity above zero (`sandbox.readOnlyDataSizeLimit` of the instance config). |
| `sandboxNamespace.issuerName` | `string` | `""` | cert-manager issuer for sandbox client certificates. Empty uses the chart's issuer (see `tls.ca`). Must be a `ClusterIssuer`. |
| `sandboxNamespace.issuerKind` | `string` | `""` | Kind of that issuer. Empty uses the chart's issuer kind. |
| `sandboxNamespace.issuerGroup` | `string` | `"cert-manager.io"` | API group of that issuer. |
| `sandboxNamespace.certificateDuration` | `string` | `"6h"` | Lifetime of sandbox client certificates. |
| `sandboxNamespace.certificateRenewBefore` | `string` | `"2h"` | Renewal window of sandbox client certificates. |
| `sandboxNamespace.clusterDomain` | `string` | `"cluster.local"` | Cluster DNS domain used for Service FQDN host aliases. |
| `sandboxNamespace.controlPlaneIp` | `string` | `""` | Static control plane ClusterIP; empty resolves the Service at startup. |
| `sandboxNamespace.gatewayIp` | `string` | `""` | Static gateway ClusterIP; empty resolves the Service at startup. |
| `sandboxNamespace.resourceQuota.pods` | `string` | `"20"` | Hard pod count quota in the sandbox namespace. |
| `sandboxNamespace.resourceQuota.requestsCpu` | `string` | `"16"` | Hard total CPU requests quota in the sandbox namespace. |
| `sandboxNamespace.resourceQuota.requestsMemory` | `string` | `"32Gi"` | Hard total memory requests quota in the sandbox namespace. |
| `sandboxNamespace.resourceQuota.limitsCpu` | `string` | `"32"` | Hard total CPU limits quota in the sandbox namespace. |
| `sandboxNamespace.resourceQuota.limitsMemory` | `string` | `"64Gi"` | Hard total memory limits quota in the sandbox namespace. |
| `sandboxNamespace.resourceQuota.requestsStorage` | `string` | `"200Gi"` | Hard total PVC storage requests quota in the sandbox namespace. |
| `sandboxNamespace.resourceQuota.persistentVolumeClaims` | `string` | `"40"` | Hard PVC count quota in the sandbox namespace. |
| `enforcement.mode` | `string` | `"kubernetes"` | Network policy enforcement backend (`"kubernetes"` for `networking.k8s.io/v1` or `"cilium"` to also grant `ciliumnetworkpolicies`). |
| `clusterTargets.anyNamespace` | `bool` | `false` | When `true`, creates a read-only `ClusterRole`/`ClusterRoleBinding` `<base>-cluster-targets-reader` for `services` and `endpointslices` (names: [Several instances in one cluster](#several-instances-in-one-cluster)). |
| `clusterTargets.namespaces` | `list` | `[]` | List of cluster-target namespaces in which per-namespace read-only `Role`/`RoleBinding`s `<base>-cluster-target-reader` are created when `anyNamespace` is `false`. |
| `sandbox.defaultImage` | `string` | unset | Image of the projects that use "Instance default". Rendered as `sandbox.defaultImage`; unset, the project form does not offer the choice. |
| `imageBuild.enabled` | `bool` | `false` | Turns image builds on: renders the `imageBuild` section of the instance config, the NetworkPolicy and the RBAC of the build namespace. The values schema then requires `imageBuild.registryPrefix` and `imageBuild.pushSecret`. |
| `imageBuild.registryPrefix` | `string` | `""` | Registry path the images are pushed under: `<registryPrefix>/<project key in lower case>:<context hash>-<build number>`. |
| `imageBuild.pushSecret` | `string` | `""` | `kubernetes.io/dockerconfigjson` Secret in the build namespace that you create; the pusher mounts it and the control plane reads it to delete replaced images (build retention). The chart creates no Secret there. |
| `imageBuild.retentionSeconds` | `int` | `604800` | Seconds a finished build keeps its log and image before build retention deletes them; at least 3600 (one scan interval). |
| `imageBuild.builder.image` | `string` | Kaniko fork, pinned by digest | Image of the builder init container; it writes an image tarball in the format of `docker save` and gets no credentials. |
| `imageBuild.builder.args` | `list` | `[]` | Arguments of the builder; empty uses the control plane's Kaniko arguments. They may use `$(DF_CONTEXT_DIR)`, `$(DF_CONTAINERFILE)`, `$(DF_OUTPUT)` and `$(DF_IMAGE_REF)`. |
| `imageBuild.pusher.image` | `string` | `crane`, pinned by digest | Image of the pusher; it pushes the tarball and writes `<ref>@sha256:<hex>` to its termination message. |
| `imageBuild.pusher.args` | `list` | `[]` | Arguments of the pusher; empty uses `push $(DF_OUTPUT) $(DF_IMAGE_REF) --image-refs /dev/termination-log`. They may use `$(DF_OUTPUT)` and `$(DF_IMAGE_REF)`. |
| `imageBuild.deadlineSeconds` | `int` | `1800` | Longest run of a build pod (`activeDeadlineSeconds`); a build that exceeds it fails with "deadline exceeded". |
| `imageBuild.maxConcurrent` | `int` | unset | Builds that run at the same time across projects; further builds wait as `queued`. Unset: no limit. |
| `imageBuild.resources` | `object` | `{}` | `requests` and `limits` (resource name to quantity) of both containers of a build pod. |
| `imageBuild.nodeSelector` | `object` | `{}` | Node labels a build pod must match. The image gets the architecture of its node: in a mixed cluster pin `kubernetes.io/arch` to that of the sandbox nodes. |
| `imageBuild.tolerations` | `list` | `[]` | Kubernetes tolerations of the build pods, the format of `sandbox.tolerations`. |
| `buildNamespace.create` | `bool` | `false` | Creates the build namespace with Pod Security `baseline`. Without it the namespace must exist; the control plane never creates it. |
| `buildNamespace.name` | `string` | `"dark-factory-builds"` | Namespace of the build pods (`imageBuild.namespace` of the instance config). It must differ from the release namespace and from `sandboxNamespace.name`. |
| `buildNamespace.excludedCidrs` | `list` | `[]` | The cluster's pod and service ranges. The NetworkPolicy lets build pods reach every address except these and the link-local ranges `169.254.0.0/16` and `fe80::/10` (cloud metadata). |
| `buildNamespace.clusterTargets` | `list` | `[]` | In-cluster destinations build pods may reach, for example a registry: `{ namespace, podSelector, ports }` or `{ cidr, ports }`. Without `ports`, every port. |
| `plugins.forgejo.image.repository` | `string` | forgejo: `"ghcr.io/prskr/dark-factory/plugin-forgejo"` | Plugin image. With an image, the control plane pod mounts it read-only as an image volume at `/plugins/<name>` and the instance config sets `plugins.<name>.path` to `/plugins/<name>/plugin.wasm`. Set `plugins.<name>.image: null` for an entry without an image. |
| `plugins.forgejo.image.tag` | `string` | `""` | Tag when `digest` is empty; empty falls back to the chart `appVersion`. |
| `plugins.forgejo.image.digest` | `string` | `""` | Immutable SHA-256 digest (`sha256:...`) overriding the tag. |
| `plugins.forgejo.path` | `string` | `""` | Component file in the control plane image. Required without an image (the values schema rejects an entry naming neither), ignored with one. |
| `plugins.forgejo.callTimeoutSeconds` | `int` | `30` | Upper bound of one plugin call (`plugins.<name>.callTimeoutSeconds` of the instance config), at most `300`: the feedback tool's `next_since` overlap of 5 minutes assumes a shorter call. The values schema rejects a larger value. |
| `plugins.forgejo.memoryMib` | `int` | `64` | Linear memory limit of a plugin instance. |
| `plugins.forgejo.settings` | `map` | `{}` | String map handed to the plugin unchanged (Forgejo: `wip-prefixes`). |
| `plugins.forgejo.webhookSecret.existingSecret` | `string` | `""` | Name of a `Secret` (empty or a DNS-1123 subdomain, at most 253 characters) in the release namespace holding the shared secret the forge signs webhooks with. Empty: the control plane creates `<fullname>-webhook-forgejo` with a random value when it does not exist (`generate: true` in the instance config) and the instance Role gets `create` on `secrets`. See [Forge webhooks](#forge-webhooks). |
| `plugins.forgejo.webhookSecret.key` | `string` | `""` | Key within the Secret (`[-._a-zA-Z0-9]`, at most 253 characters); empty means `secret`. |
| `plugins.github.image.repository` | `string` | `"ghcr.io/prskr/dark-factory/plugin-github"` | GitHub plugin image, mounted at `/plugins/github`. Remove the whole entry with `plugins.github: null`, see [GitHub](#github). |
| `plugins.github.image.tag` | `string` | `""` | Tag when `digest` is empty; empty falls back to the chart `appVersion`. |
| `plugins.github.image.digest` | `string` | `""` | Immutable SHA-256 digest (`sha256:...`) overriding the tag. |
| `plugins.github.path` | `string` | `""` | Component file in the control plane image. Required without an image, ignored with one. |
| `plugins.github.callTimeoutSeconds` | `int` | `30` | Upper bound of one plugin call (`plugins.<name>.callTimeoutSeconds` of the instance config), at most `300`: the feedback tool's `next_since` overlap of 5 minutes assumes a shorter call. The values schema rejects a larger value. |
| `plugins.github.memoryMib` | `int` | `64` | Linear memory limit of a plugin instance. |
| `plugins.github.authScheme` | `string` | `"bearer"` | GitHub expects `Authorization: Bearer …`. |
| `plugins.github.hosts` | `list` | `[{host: github.com, apiUrl: https://api.github.com}]` | Routes of the GitHub plugin; add GitHub Enterprise Server hosts here. |
| `plugins.github.extraHosts` | `list` | `["*.actions.githubusercontent.com", "*.blob.core.windows.net"]` | Hosts the plugin may also reach, without the forge credential: the storage hosts GitHub redirects job log requests to (`read_ci_log`). A host name or `*.suffix`. A GitHub Enterprise Server instance needs its own storage host here. See [CI reads](https://github.com/prskr/dark-factory/blob/main/docs/content/integrations/forges/ci-reads.md). |
| `plugins.github.settings` | `map` | `{}` | String map handed to the plugin unchanged: `draft-mode` (`native` default, `title-prefix`, `auto`), `api-version`, `wip-prefixes` (see `plugins/github/README.md`). |
| `plugins.github.webhookSecret.existingSecret` | `string` | `""` | As `plugins.forgejo.webhookSecret.existingSecret`, for `POST /webhooks/github`. |
| `plugins.github.webhookSecret.key` | `string` | `""` | As `plugins.forgejo.webhookSecret.key`. |
| `plugins.forgejo.webhookSecret.ref` | `string` | `""` | A secret reference in any configured store, for example `bao://secret/forge/webhooks#forgejo`. Wins over `existingSecret`; rendered with `generate: false`. Without `ref` and `existingSecret`, the generated reference is `k8s://<fullname>-webhook-<name>/secret`, or `<secretStore.generatedPrefix>/<fullname>-webhook-<name>` with a prefix. |
| `plugins.github.webhookSecret.ref` | `string` | `""` | As `plugins.forgejo.webhookSecret.ref`. |
| `dataKey` | `map` | `{}` | Data key settings; every key below is optional and rendered only when set, so the control plane defaults apply to the rest. |
| `dataKey.id` | `int` | `1` (optional) | Key ID (1 to 999999999) that seals new OAuth grants and registered client secrets. The key is generated in the default secret store as `df-db-key-<id>`, not by the chart. Set a new ID to rotate. |
| `dataKey.algorithm` | `string` | unset (`xchacha20poly1305`) | `xchacha20poly1305` or `aes-256-gcm`. A new algorithm needs a new `dataKey.id`. Rendered only when set. |
| `dataKey.discardUnreadable` | `list` | unset (none) | Key IDs whose sealed values are discarded at start when their key is lost. Set it with a new `dataKey.id` and remove it right after. Rendered only when set. |
| `secretStore.cacheTtlSeconds` | `int` | `30` | Seconds a successful secret read stays cached per control plane replica (0 to 300; 0 turns the cache off). |
| `secretStore.generatedPrefix` | `string` | `""` | Reference prefix without a field, at most 512 bytes, for example `bao://secret/dark-factory`. Generated secrets (persona signing keys, generated webhook secrets) go there. Empty: the Kubernetes store. Its scheme must be served by a `secretStore.plugins` entry (the render fails otherwise). |
| `secretStore.plugins.<name>.scheme` | `string` | required | Scheme the plugin serves: 1 to 32 characters of `a-z`, `0-9` and `-`, starting with a letter. Not `k8s`; unique across entries (the render fails otherwise). |
| `secretStore.plugins.<name>.image` | `object` | unset | `{repository, tag, digest}` of the plugin image, mounted read-only at `/secret-stores/<name>` and loaded from `plugin.wasm` there (Kubernetes >= 1.36). |
| `secretStore.plugins.<name>.path` | `string` | unset | Component file in a custom control plane image. Required without an `image`. |
| `secretStore.plugins.<name>.settings` | `map` | `{}` | String map handed to the plugin as `wasi:config`; must contain `base-url`. |
| `secretStore.plugins.<name>.existingSecret` | `string` | `""` | Secret whose keys are mounted at `/etc/dark-factory/secret-stores/<name>` (`settingsDir`): login settings such as `token`, read on every call. |
| `secretStore.plugins.<name>.serviceAccountToken.audience` | `string` | `""` | Set: a projected service account token for this audience, mounted at `/var/run/secrets/dark-factory/secret-stores/<name>/jwt` and rendered as `settingFiles.jwt`. It has its own path, so a Secret key `jwt` does not collide; the token wins. |
| `secretStore.plugins.<name>.serviceAccountToken.expirationSeconds` | `int` | `3600` | Token lifetime (at least 600). |
| `secretStore.plugins.<name>.extraHosts` | `list` | unset | Hosts the plugin may also reach over HTTPS. |
| `secretStore.plugins.<name>.callTimeoutSeconds` | `int` | unset (`30`) | Upper bound of one plugin call (1 to 300). Rendered only when set. |
| `secretStore.plugins.<name>.memoryMib` | `int` | unset (`64`) | Linear memory limit of a plugin instance. Rendered only when set. |
| `plugins.<name>.hosts` | `list` | unset | Forge hosts the plugin serves: a host (`ghe.example.org`) or `{host, apiUrl}` with an API URL (`https://`; `http://` only with `network.allowPlainHttp`, else the control plane refuses to start). Written to the instance config only when set; an entry without `hosts` is the default plugin and serves every other project. See [Plugins](#plugins) for rollback. |
| `plugins.<name>.extraHosts` | `list` | unset | Hosts the plugin may reach over HTTPS besides its forge, without the credential: `host` or `*.suffix`. Written to the instance config only when set. |
| `plugins.<name>.authScheme` | `string` | unset (`token`) | `token` or `bearer`: how the control plane sends the forge credential (`Authorization: token …` / `Bearer …`). Written to the instance config only when set. |
| `runs.keepAliveSeconds` | `int` | `600` | Seconds a run stays up after a normal turn end before the control plane releases it (`runs.keepAliveSeconds` of the instance config). `0` releases right after the turn. |
| `runs.chatKeepAliveSeconds` | `int` | `1800` | The same for runs of chats, which wait for a human (`runs.chatKeepAliveSeconds` of the instance config). `runs.keepAliveSeconds` stays for every other task. `0` releases right after the turn. |
| `volumes.retainAfterCloseSeconds` | `int` | `604800` | Seconds after the last run of a `completed` or `cancelled` task until its volume is deleted (`volumes.retainAfterCloseSeconds` of the instance config); the volume of a task with a merged pull request is deleted at the next hourly check. At most `9007199254740991`, which means never. |
| `volumes.idleTtlSeconds` | `int` | `2592000` | Seconds after the last run of any task without an active run until its volume is deleted (`volumes.idleTtlSeconds` of the instance config). At most `9007199254740991`, which means never. |
| `runs.maxConcurrent` | `int` | `4` | Runs that may be active at the same time across all replicas (`runs.maxConcurrent` of the instance config). Further due tasks wait. |
| `runs.maxConcurrentChats` | `int` | `2` | Chat runs that may be active at the same time across all replicas (`runs.maxConcurrentChats` of the instance config), at least 1. They don't count against `runs.maxConcurrent`. |
| `runs.maxAutoResumes` | `int` | `3` | Consecutive automatic resumes after `sandbox_lost`, `connect_timeout` or `provisioning_failed` before the task fails (`runs.maxAutoResumes` of the instance config). |
| `scheduling.tickMillis` | `int` | `5000` | Milliseconds between the scheduler's checks for due tasks and timed-out runs, which also pace the check for lost sandboxes after a start and the outbox dispatcher's poll (`scheduling.tickMillis` of the instance config). 1 to `60000`. Lower it on test clusters to start tasks sooner, at the cost of CPU. |
| `scheduling.resumeBackoffSeconds` | `int` | `120` | Base of the automatic resume after `sandbox_lost`, `connect_timeout` or `provisioning_failed` (times the attempt number) and the wait after a quota rejection (`scheduling.resumeBackoffSeconds` of the instance config). 1 to `3600`. |
| `scheduling.forgeRetryBaseSeconds` | `int` | `30` | Seconds until the first retry of a failed pull request action; the delay doubles up to 10 minutes, and an action is given up after an hour (`scheduling.forgeRetryBaseSeconds` of the instance config). 1 to `600`. |
| `tasks.maxDepth` | `int` | `5` | Most ancestors a task created by an agent may have (`tasks.maxDepth` of the instance config): a task with this many ancestors cannot create subtasks. At least `1`. |
| `tasks.maxOpenSubtasks` | `int` | `10` | Open subtasks a task may have at once (`tasks.maxOpenSubtasks` of the instance config); subtasks that are finished do not count. At least `1`. |
| `taskRetention.deleteAfterDays` | `int` | `0` | The task retention period in days (`taskRetention.deleteAfterDays` of the instance config): a closed task or archived chat becomes due this many days after its closed time. `0` (the default) turns automatic deletion off. Turning retention on or shortening the period starts a 7-day grace: nothing is deleted earlier than 7 days after the change. |
| `artifacts.maxTextBytes` | `int` | `1048576` | Largest text artifact in bytes (`artifacts.maxTextBytes` of the instance config). At most `8388608`. |
| `artifacts.maxImageBytes` | `int` | `3932160` | Largest image artifact in bytes (`artifacts.maxImageBytes` of the instance config). At most `8388608`. |
| `artifacts.maxPerTask` | `int` | `50` | Artifacts per task (`artifacts.maxPerTask` of the instance config); replacing one does not count. |
| `network.allowPlainHttp` | `bool` | `false` | Accept `http://` upstream URLs: forge plugin calls, the gateway's Git proxy towards the forge (sandboxes always use HTTPS to the gateway) and the project form (`network.allowPlainHttp` of the instance config). This setting was `forge.allowPlainHttp` before. Off, only `https://` works; this includes the upstream URLs of model providers, which the gateway's inference endpoint forwards over plain `http://` only when this is on (the provider form requires `https://` either way). The forge token and provider credentials travel unencrypted, so use it for throwaway clusters only; the control plane and the gateway log a warning at startup. A change restarts both. |
| `web.showHiddenBlocks` | `bool` | `false` | Show transcript content blocks marked `hidden` (instructions for the agent, such as the title request) in the task UI, muted and labeled (`web.showHiddenBlocks` of the instance config). For debugging prompts. Read at startup: a change restarts the control plane. |
| `web.codeTheme.light` | `string` | `Dark Factory` | Theme of highlighted code blocks in the light UI theme (`web.codeTheme.light` of the instance config). `Dark Factory` or any bundled theme: both settings accept every valid name, and the lists below group the themes by color scheme for orientation only. Any other name — the old `syntect` names among them — fails the schema check (the enum of `values.schema.json` lists all valid names). Only the default `Dark Factory` is checked for the minimum contrast; another theme can miss it. Read at startup: a change restarts the control plane. |
| `web.codeTheme.dark` | `string` | `Dark Factory` | Theme of highlighted code blocks in the dark UI theme (`web.codeTheme.dark` of the instance config). Same rules as `web.codeTheme.light`: `Dark Factory` or any bundled theme, the lists below grouping them by color scheme for orientation only. Only the default `Dark Factory` is checked for the minimum contrast; another theme can miss it. |
| `web.preloadCodeLanguages` | `list` | `["bash", "python", "json", "yaml", "typescript", "markdown"]` | Languages whose highlighting is loaded at startup, before the control plane accepts requests (`web.preloadCodeLanguages` of the instance config). Every other supported language loads on first use, so the list does not change which languages are highlighted; an empty list preloads nothing. A name resolves like a fence tag: the canonical language names listed below, an alias or any case are valid. The enum of `values.schema.json` lists the canonical names and every alias, in lower case, and rejects any other name (a name in any other case passes the binary but not the schema). Read at startup: a change restarts the control plane. |
| `controlPlane.replicas` | `int` | `1` | Number of control plane pod replicas. |
| `controlPlane.logLevel` | `string` | `info` | `RUST_LOG` (`EnvFilter` syntax, e.g. `info,df_web=debug`) of the control plane and the migrate job. |
| `controlPlane.serviceAccountName` | `string` | `""` | Optional override for the control plane `ServiceAccount` name. |
| `controlPlane.podAntiAffinity` | `soft`, `hard` or `none` | `soft` | Spreads control plane replicas over nodes (`kubernetes.io/hostname`) against pods of the same component, release and revision. `soft` prefers it (a single-node cluster runs every replica), `hard` requires it (needs at least as many eligible nodes as replicas), `none` renders no anti-affinity. |
| `controlPlane.affinity` | `map` | `{}` | A Kubernetes `affinity` rendered as is. When not empty it replaces the `podAntiAffinity` preset. |
| `controlPlane.ports.http` | `int` | `8080` | Control plane UI HTTP port. Every route needs a login except `/assets/*`, `/lifecycle-events/public-key`, the login flow and the webhooks; no probes. |
| `controlPlane.ports.health` | `int` | `8081` | Control plane health HTTP port (`/healthz`, `/readyz`), for the kubelet only: in no Service, no NetworkPolicy rule (node traffic is always allowed). The render fails when it equals another port of the control plane or `telemetry.metrics.port`. With `networkPolicy.enabled: false` every pod can reach it. See `docs/content/security/_index.md`. |
| `controlPlane.ports.agent` | `int` | `9443` | Control plane agent mTLS gRPC port. |
| `controlPlane.ports.internalGrpc` | `int` | `9444` | Control plane internal gRPC port (`PolicyWatch`, mTLS). |
| `controlPlane.extraArgs` | `list` | `[]` | Optional. Extra arguments of `dark-factory serve`, e.g. `--unrestricted-project-subscriptions` with a `dev-tools` image in the e2e cluster. A release image refuses flags it does not know. |
| `controlPlane.resources.requests.cpu` | `string` | `"50m"` | Control plane CPU request. |
| `controlPlane.resources.requests.memory` | `string` | `"128Mi"` | Control plane memory request. |
| `controlPlane.resources.limits.memory` | `string` | `"512Mi"` | Control plane memory limit. No CPU limit is set by default. |
| `lifecycleEvents.signingKey.existingSecret` | `string` | `""` | Optional. `Secret` with the Ed25519 private key (PKCS#8 PEM) that signs lifecycle event deliveries. Empty: the chart creates the `Certificate` `<fullname>-lifecycle-events` (Secret `<fullname>-lifecycle-events-key`), see [Lifecycle event signing key](#lifecycle-event-signing-key). |
| `lifecycleEvents.signingKey.key` | `string` | `tls.key` | Key of the private key in the `Secret`. It is mounted read-only at `/run/secrets/lifecycle-events/tls.key`. |
| `lifecycleEvents.subscriptions` | `list` | `[]` | Optional. Instance subscriptions: receive the events of every project. Each entry has `url` (required, `http://` or `https://`, cluster-internal addresses allowed) and `events` (optional list of `volume.provisioned`, `volume.destroyed`, `sandbox.provisioning`, `sandbox.provisioned`, `sandbox.provisioning_failed`, `sandbox.destroyed`; empty or missing: all types, including later ones). The schema rejects unknown types and entries without `url`. Receiver guide: [`docs/content/integrations/lifecycle-events.md`](../../../docs/content/integrations/lifecycle-events.md). |
| `gateway.replicas` | `int` | `1` | Number of egress gateway pod replicas (minimum `1`). Set `2` or more for high availability; a restart of a single gateway briefly interrupts sandbox egress. |
| `gateway.serviceAccountName` | `string` | `""` | Optional override for the gateway `ServiceAccount` name (`automountServiceAccountToken: false`). |
| `gateway.podAntiAffinity` | `soft`, `hard` or `none` | `soft` | Spreads gateway replicas over nodes (`kubernetes.io/hostname`) against pods of the same component, release and revision. `soft` prefers it (a single-node cluster runs every replica), `hard` requires it (needs at least as many eligible nodes as replicas), `none` renders no anti-affinity. |
| `gateway.affinity` | `map` | `{}` | A Kubernetes `affinity` rendered as is. When not empty it replaces the `podAntiAffinity` preset. |
| `gateway.pdb.enabled` | `bool` | `true` | Render the gateway `PodDisruptionBudget`. It exists only with `gateway.replicas` greater than `1`. |
| `gateway.pdb.minAvailable` | `int` | `1` | Minimum available gateway pods in the `PodDisruptionBudget` (only applies when the budget is rendered). |
| `gateway.ports.proxy` | `int` | `3128` | Egress HTTP/CONNECT proxy port for sandboxes. |
| `gateway.ports.git` | `int` | `8443` | Git proxy (HTTPS) port for sandboxes, on the gateway container and `Service` (port name `git`). Sandboxes clone and push through `https://<fullname>-gateway.<namespace>.svc:<port>/git/<task>.git`; the gateway certificate carries that name. |
| `gateway.git.mirrorSizeLimit` | `string` | `"10Gi"` | `sizeLimit` of the gateway `emptyDir` mounted at `/var/lib/dark-factory/git-mirrors` (repository mirrors and push spools). The kubelet evicts a pod that exceeds it; mirrors are refetched after a restart. |
| `gateway.git.maxPushSizeBytes` | `int` | `268435456` | Maximum push request body in bytes (256 MiB); larger pushes are rejected with `df:push-too-large`. |
| `gateway.ports.internalGrpc` | `int` | `9444` | Gateway internal gRPC port (`Tail`, mTLS). |
| `gateway.ports.health` | `int` | `8081` | Gateway health HTTP port (`/healthz`, `/readyz`; ready after the first policy snapshot), for the kubelet only: in no Service, no NetworkPolicy rule. The render fails when it equals another port of the gateway or `telemetry.metrics.port`. |
| `gateway.bufferSize` | `int` | `10000` | Flow events of the live egress log kept in memory per gateway pod. |
| `gateway.bufferMaxAgeSeconds` | `int` | `3600` | Maximum age of the flow events in the gateway and control plane buffers. Minimum 1: the chart schema rejects 0 (outside the chart, the runtime raises 0 to 1 s). |
| `gateway.holdSeconds` | `int` | `60` | Seconds the gateway holds a `CONNECT` or port-80 HTTP request to a host that is not allowlisted while a board member can approve it, before it answers 403. `0` holds nothing (rollback); the chart schema rejects values above `300`. Rendered into the config of the gateway and the control plane. |
| `gateway.logLevel` | `string` | `info` | `RUST_LOG` of the gateway. |
| `gateway.blockedCidrs` | `list` | `[]` | Pod and Service CIDRs the proxy refuses as destinations, on top of the built-in private, loopback, link-local, CGNAT and unique-local ranges. |
| `gateway.resources.requests.cpu` | `string` | `"100m"` | Gateway CPU request. |
| `gateway.resources.requests.memory` | `string` | `"128Mi"` | Gateway memory request. |
| `gateway.resources.limits.memory` | `string` | `"512Mi"` | Gateway memory limit. No CPU limit is set by default. |
| `tls.ca.create` | `bool` | `true` | Create a private CA and a `ClusterIssuer` for it. Control plane, gateway and sandbox certificates are all issued by it, so they share one CA. See [TLS issuer](#tls-issuer). |
| `tls.ca.clusterResourceNamespace` | `string` | `"cert-manager"` | cert-manager's cluster resource namespace. The CA `Certificate` and its self-signed bootstrap `Issuer` are created here, because a CA `ClusterIssuer` reads its key pair from this namespace. |
| `tls.ca.existingIssuer.name` | `string` | `""` | Existing cert-manager issuer used when `tls.ca.create` is `false`. It must be a CA issuer that fills `ca.crt` into the Secrets of the certificates it issues: the control plane reads `ca.crt` as the client CA of `agent.tls` and does not start without it. |
| `tls.ca.existingIssuer.kind` | `string` | `"ClusterIssuer"` | Kind of the existing issuer. Sandboxes need a `ClusterIssuer`; with `"Issuer"` you must also set `sandboxNamespace.issuerName` and `sandboxNamespace.issuerKind: ClusterIssuer` to a `ClusterIssuer` that trusts the same CA, otherwise the chart refuses to render. |
| `tls.duration` | `string` | `"2160h"` | Certificate lifetime for control plane and gateway mTLS certificates. |
| `tls.renewBefore` | `string` | `"360h"` | Renewal window before expiry for control plane and gateway mTLS certificates. |
| `httpRoute.enabled` | `bool` | `false` | Render a Gateway API `HTTPRoute` (`gateway.networking.k8s.io/v1`) that sends all paths to the control plane UI port. Needs the Gateway API CRDs and an existing `Gateway`. Set `publicUrl` to the route's URL and allow the Gateway in `networkPolicy.ingressController` (with Cilium: `allowAll: true`). |
| `httpRoute.parentRefs` | `array` | `[]` | `parentRefs` of the route, e.g. `[{name: public, namespace: gateway-system}]`. At least one is required when `httpRoute.enabled` is `true`. |
| `httpRoute.hostnames` | `array` | `[]` | Hostnames the route matches. Empty: every hostname of the Gateway listener. |
| `httpRoute.minionTimeout` | `string` | `120s` | Request timeout of the route rule for paths under `/minion/`: the 🪄 buttons (task title, persona description) hold one request open while the factory minion's model answers, up to 90 s. A Gateway API duration (`120s`, `2m`). |
| `networkPolicy.enabled` | `bool` | `true` | Render instance namespace `NetworkPolicy` resources restricting control plane and gateway ingress. |
| `networkPolicy.ingressController.allowAll` | `bool` | `false` | Render the UI port rule without `from`, so every source can reach it; `namespaceSelector` and `podSelector` are then ignored. Needed when the ingress proxy's traffic carries no pod identity, e.g. Cilium Gateway API or Ingress, whose Envoy connects with the reserved identity `ingress`. The agent and internal gRPC ports stay restricted. The UI requires a login on every route except `/assets/*`, the public key of the lifecycle events and the webhooks. |
| `networkPolicy.ingressController.namespaceSelector` | `object` | `{"kubernetes.io/metadata.name": "ingress-nginx"}` | Namespace label selector allowed to reach the control plane UI port (`8080`). Point it at the Gateway's namespace when you use `httpRoute`. |
| `networkPolicy.ingressController.podSelector` | `object` | `{}` | Optional pod label selector within the ingress controller namespace allowed to reach the UI port. |
| `networkPolicy.metricsScraper.namespaceSelector` | `object` | `{}` | Namespace label selector allowed to reach the metrics port of the control plane and gateway. Empty: no rule, nobody can scrape. Selecting the sandbox namespace (`kubernetes.io/metadata.name: <sandboxNamespace.name>`) fails the render; only that label is checked, other labels the sandbox namespace shares with the selector are not (its default-deny egress still blocks sandboxes). |
| `networkPolicy.metricsScraper.podSelector` | `object` | `{}` | Optional pod label selector within that namespace. |

The valid names of `web.codeTheme.light` and `web.codeTheme.dark`, grouped by color scheme for
orientation: both settings accept every name. `Dark Factory` has colors for each scheme; the
others are the display names of the themes bundled with `arborium`:

- Light: `Dark Factory`, `Alabaster`, `Ayu Light`, `Catppuccin Latte`, `Dayfox`, `GitHub Light`, `Gruvbox Light`, `Light Owl`, `Lucius Light`, `Melange Light`, `Rustdoc Light`, `Solarized Light`
- Dark: `Dark Factory`, `Ayu Dark`, `Catppuccin Frappé`, `Catppuccin Macchiato`, `Catppuccin Mocha`, `Cobalt2`, `Desert256`, `Dracula`, `EF Melissa Dark`, `Evergarden Fall`, `GitHub Dark`, `Gruvbox Dark`, `Kanagawa Dragon`, `Melange Dark`, `Monokai`, `Nord`, `One Dark`, `Rosé Pine Moon`, `Rustdoc Ayu`, `Rustdoc Dark`, `Solarized Dark`, `Tokyo Night`, `Zenburn`

The valid names of `web.preloadCodeLanguages` are the canonical names of the supported languages
listed below; a name resolves like a fence tag, so an alias (for example `rs` or `yml`) and any
case name the same language. The enum of `values.schema.json` lists the canonical names and every
alias, in lower case:

- Languages: `bash`, `c`, `c-sharp`, `cpp`, `css`, `diff`, `dockerfile`, `go`, `hcl`, `html`, `ini`, `java`, `javascript`, `json`, `make`, `markdown`, `php`, `proto`, `python`, `ruby`, `rust`, `scala`, `sql`, `starlark`, `toml`, `tsx`, `typescript`, `wit`, `xml`, `yaml`

## Telemetry

The control plane and gateway export OpenTelemetry metrics (and optionally traces and logs); the sandbox runtime does not. Instruments and attributes are listed in [`docs/content/observability/telemetry.md`](../../../docs/content/observability/telemetry.md).

### Scrape with kube-prometheus-stack

Metrics are served on port `9464` by default. Select the chart's `ServiceMonitor`s with the label your Prometheus uses and allow its namespace through the NetworkPolicy:

```yaml
telemetry:
  metrics:
    serviceMonitor:
      enabled: true
      labels:
        release: kube-prometheus-stack
networkPolicy:
  metricsScraper:
    namespaceSelector:
      kubernetes.io/metadata.name: monitoring
```

### Push to an OTel Collector

Push metrics, spans and logs to an OTel Collector over gRPC (default, port 4317) or HTTP/protobuf
(port 4318); keep or drop the scrape endpoint with `exporters`:

```yaml
telemetry:
  metrics:
    exporters: [otlp]        # no metrics port is exposed
  traces:
    enabled: true
    sampler: parentbased_traceidratio
    samplerArg: '0.1'
  logs:
    enabled: true            # log events over OTLP too; stdout does not change
  otlp:
    endpoint: https://otel-collector.observability.svc:4317
    headersSecret: otel-auth # Secret with key `headers`
```

Over HTTP instead: `protocol: http/protobuf` with `endpoint: http://otel-collector.observability.svc:4318`.
The scheme is required over HTTP and `insecure` is rejected there (schema validation).
With `logs.enabled`, every log line arrives twice when the node's log agent also reads stdout — turn off
one of the two ways for these pods (see [Send logs to the collector](../../../docs/content/observability/telemetry.md#send-logs-to-the-collector)).

## Plugins

Each plugin ships as its own image (`FROM scratch`, one file `/plugin.wasm`). The kubelet pulls it and the control plane pod mounts it read-only as an image volume at `/plugins/<name>`; the control plane never fetches components and plugins need no PersistentVolume. The default release configures `forgejo` with `plugin-forgejo:<appVersion>` as the default plugin (no `hosts`) and `github` with `plugin-github:<appVersion>` for `github.com`. Config reference: `crates/df-plugins/docs/configuration.md`.

### Pin a plugin version

```yaml
plugins:
  forgejo:
    image:
      digest: sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
```

### Upgrade a plugin

Set the new `plugins.forgejo.image.tag` (or `digest`) and run `helm upgrade`. When a digest is set (the release pins one), it wins over the tag: to move to a different tag, also clear the digest (`digest: ''`) or set the new digest. The image reference is part of the pod template, so the control plane Deployment performs a rolling update; no checksum annotation and no storage are involved. A plugin that cannot be pulled keeps the new pod in `ContainerCreating` and the old pods keep serving.

### Cluster without image volumes

Clusters without image volume support cannot mount plugin images (no init-container fallback: a `scratch` image has no copy tool). Build a control plane image that contains the component and configure a path:

```dockerfile
FROM ghcr.io/prskr/dark-factory/control-plane:2026.11.0
COPY plugin.wasm /custom/forgejo.wasm
```

```yaml
image:
  controlPlane:
    repository: registry.example.org/control-plane-with-plugin
    # Clear the digest the release pinned: it refers to the upstream image, not this custom build.
    digest: ''
plugins:
  forgejo:
    image: null
    path: /custom/forgejo.wasm
```

### Route forges to plugins

A plugin with `hosts` serves projects on those hosts; the entry without `hosts` serves all others. Give every entry `hosts`, so a project on a forge nobody configured gets a clear `config` error instead of reaching the wrong plugin:

```yaml
plugins:
  forgejo:
    hosts:
      - git.example.org
```

The default `github` entry keeps its `github.com` route, see [GitHub](#github).

See [Add a second forge](../../../crates/df-plugins/docs/configuration.md#add-a-second-forge) for the routing rules and the checks after a restart.

Rollback: control planes before `hosts`/`authScheme` refuse to start with either key in the instance config (`deny_unknown_fields`). Remove both from every plugin entry, and the `github` entry (`plugins.github: null`), before rolling back to such a release.

### GitHub

The default `github` entry serves `github.com` with `authScheme: bearer`. Plugin reference (settings, token permissions, errors): `plugins/github/README.md`.

A GitHub Enterprise Server route in this entry must list `github.com` too, since `hosts` replaces the default list:

```yaml
plugins:
  github:
    hosts:
      - host: github.com
        apiUrl: https://api.github.com
      - host: ghe.example.org
        apiUrl: https://ghe.example.org/api/v3
```

Draft modes (`plugins.github.settings`) and when to use a separate entry for a server: [Use title-prefix drafts](../../../crates/df-plugins/docs/configuration.md#use-title-prefix-drafts), [Add GitHub Enterprise Server](../../../crates/df-plugins/docs/configuration.md#add-github-enterprise-server).

Remove the entry when the instance does not use GitHub; projects on `github.com` then go to the default plugin:

```yaml
plugins:
  github: null
```

### Forge webhooks

Forge webhooks wake waiting tasks on reviews, mentions, merged or closed pull requests and failed checks. By default the control plane generates one secret per plugin at startup: Secret `<fullname>-webhook-<plugin>`, key `secret`, 64 hex characters, labelled `app.kubernetes.io/name=dark-factory`, `app.kubernetes.io/managed-by=dark-factory` and `app.kubernetes.io/instance=<instanceName>`. The chart renders the instance setting `plugins.<name>.webhookSecret.ref` as `k8s://<secret>/<key>`. It never updates an existing Secret and the Secret is not removed by `helm uninstall`. Read it with:

```sh
kubectl -n <namespace> get secret <fullname>-webhook-forgejo -o jsonpath='{.data.secret}' | base64 -d
```

To manage the secret yourself, reference an existing one (the chart then renders `generate: false`):

```yaml
plugins:
  forgejo:
    webhookSecret:
      existingSecret: forge-webhooks
      key: forgejo   # default: secret
```

The control plane reads the secret once at startup; after rotating it, restart the control plane (`kubectl rollout restart`). Register the webhook on the forge with the payload URL `https://<host>/webhooks/<name>` and the same secret; events to select, rotation, upgrade from the former `{name, key}` value and troubleshooting: [Forge webhooks](../../../docs/content/integrations/forges/webhooks.md).

### Troubleshooting

The control plane pod does not start and `kubectl describe pod` shows a failed pull of the image volume `plugin-<name>` in the pod's reason, message and events (retried with volume backoff, not reported as a container `ErrImagePull`): the plugin image or tag does not exist, the registry needs credentials (`image.pullSecrets` apply to plugin images) or the cluster has no image volume support.

A plugin whose component is missing or invalid is logged at `error` ("forge plugin not loaded", fields `plugin`, `path`, `error`) and stays in the routing table as unavailable: its projects get a `config` error naming the plugin. `serve` exits only if no forge plugin loaded (`no forge plugin loaded: <every load error>`). Configuration errors (a host claimed by two plugins, two plugins without `hosts`, an `apiUrl` without `https://`) still stop startup. See [Startup](../../../crates/df-plugins/docs/configuration.md#startup).

## Upgrade to the Git proxy

From this chart version on, sandboxes clone and push only through the gateway's Git proxy (`gateway.ports.git`), which injects the forge credential; the egress proxy no longer carries Git traffic. After the upgrade, remove the forge host from the instance egress allowlist (UI, egress allowlist page). An entry left there lets an agent reach the forge's API and web UI directly, outside the proxy's ref rules and push records.

## Upgrade to the inference endpoint

From this chart version on, harnesses reach their model provider through the gateway's inference endpoint (`gateway.ports.git`, path `/inference`), which injects the provider credential and reports token usage; the egress proxy no longer carries model traffic. `api.anthropic.com` no longer needs to be on the instance egress allowlist (leaving it there is harmless). The `migrate` job turns the harness credential of every persona into a model provider "Claude subscription (<credential name>)"; a persona without a harness credential stops the migration with a message naming it. Run the gateway and the control plane from the same chart version.

## Cluster targets

`clusterTargets.anyNamespace` and `clusterTargets.namespaces` are also written to the control plane config (`clusterTargets.*`). The control plane watches `services` and `endpointslices` exactly in these namespaces (cluster-wide with `anyNamespace`) to keep run NetworkPolicies current, and verifies the matching permissions at startup. An egress allowlist rule that names a Service outside these namespaces cannot be resolved, which fails provisioning of the affected runs. The egress allowlist page applies the same restriction when a `cluster-service` entry is saved: Services outside these namespaces are rejected.

## Image builds

With `imageBuild.enabled: true` board members can let a project build its project image from `.dark-factory/` of its repository ([operator guide](../../../docs/content/operations/image-builds.md)). The chart renders, in the build namespace, a NetworkPolicy (no ingress; egress to DNS, to the internet except `buildNamespace.excludedCidrs` and the link-local ranges, and to `buildNamespace.clusterTargets`) and a Role for the control plane: `pods` create, get, list, watch, delete, `pods/log` get, `configmaps` create, get, delete, `events` get, list, watch and `secrets` get, limited by `resourceNames` to `imageBuild.pushSecret` (build retention reads the push credential to delete replaced images). A ClusterRole `<base>-build-ns-reader` lets it check at startup that the namespace exists. No access to other Secrets, `pods/exec` or `pods/attach`. You create the push Secret in the build namespace. Once per hour the leader deletes the log, and the image when the build recorded a digest, of finished builds older than `imageBuild.retentionSeconds` ([build retention](../../../docs/content/operations/image-builds.md#retention)); an image a run still pins or a kept build shares is not deleted.

## Several instances in one cluster

Releases may share a cluster, also under the same release name in different namespaces. Objects that are cluster-scoped, or that live in a namespace several releases can use, are named after a base `<release-namespace>-<fullname>`:

| Object | Namespace | Name |
|---|---|---|
| `ClusterRole`, `ClusterRoleBinding` (read the sandbox namespace) | cluster-scoped | `<base>-sandbox-ns-reader` |
| `ClusterRole`, `ClusterRoleBinding` (`clusterTargets.anyNamespace: true`) | cluster-scoped | `<base>-cluster-targets-reader` |
| `Role`, `RoleBinding` (`clusterTargets.namespaces`) | each target namespace | `<base>-cluster-target-reader` |
| CA objects ([TLS issuer](#tls-issuer)) | `tls.ca.clusterResourceNamespace`, cluster-scoped | `<base>-selfsigned-issuer`, `<base>-ca`, `<base>-ca-issuer` |

The base has at most 40 characters, so every name stays within 63. A longer base keeps its first 31 characters and gets the first 8 hex characters of its SHA-256, for example `team-platform-engineering-produ-38b26355` for `team-platform-engineering-production-dark-factory`.

Each release needs its own sandbox namespace (`sandboxNamespace.name`); the chart cannot detect a namespace another release uses. A shared sandbox namespace collides on the `Namespace` object and its policies (`sandboxNamespace.create: true`) and on the control plane `Role` in it, and each control plane would see the other's pods and volumes. With `sandboxNamespace.create: false`, create the namespace yourself with the labels, `NetworkPolicy`, `ResourceQuota` and `ServiceAccount` of `templates/sandbox-namespace.yaml`. The chart renders no `LimitRange`; to size sandboxes with your own, see [Your own LimitRange](../../../docs/content/operations/sandbox-nodes-and-resources.md#your-own-limitrange).

## TLS issuer

A CA `ClusterIssuer` reads its key pair `Secret` from cert-manager's cluster resource namespace (`tls.ca.clusterResourceNamespace`), not from the release namespace. With `tls.ca.create: true` the chart therefore creates:

| Object | Namespace | Name |
|---|---|---|
| `Issuer` (self-signed bootstrap) | `tls.ca.clusterResourceNamespace` | `<release-namespace>-<fullname>-selfsigned-issuer` |
| `Certificate` (CA, `isCA: true`) | `tls.ca.clusterResourceNamespace` | `<release-namespace>-<fullname>-ca` |
| `ClusterIssuer` | cluster-scoped | `<release-namespace>-<fullname>-ca-issuer` |

The release namespace is part of the names so that releases with the same name in different namespaces do not collide (base and length limit: [Several instances in one cluster](#several-instances-in-one-cluster)).

**Why the CA is not in the release namespace.** A CA `ClusterIssuer` can only read its `Secret` from cert-manager's cluster resource namespace (`--cluster-resource-namespace`, default `cert-manager`). Sandboxes need a `ClusterIssuer`: their CSI `CertificateRequest`s are created in the sandbox namespace, which must hold no `Secret`s, so a namespaced `Issuer` cannot serve them. Sandbox and control plane certificates must come from the same CA, so the CA lives in the cluster resource namespace. Setting `tls.ca.clusterResourceNamespace` to the release namespace only works if cert-manager runs with `--cluster-resource-namespace=<release namespace>`.

One CA signs everything. The control plane trusts sandbox client certificates through the `ca.crt` of its own certificate, so sandboxes must use the same CA. Sandbox certificates are requested by the cert-manager CSI driver from the sandbox namespace, where only a `ClusterIssuer` can be referenced; the sandbox namespace itself holds no `Secret`.

Installing the chart with `tls.ca.create: true` needs permission to create cert-manager `Issuer`s and `Certificate`s in `tls.ca.clusterResourceNamespace`. Without it, set `tls.ca.create: false` and point `tls.ca.existingIssuer` at a `ClusterIssuer` that already exists. That issuer must be a CA issuer that fills `ca.crt` into the Secrets of the certificates it issues: the control plane trusts sandbox client certificates through the `ca.crt` of its own certificate (`agent.tls.clientCaFile`), and `serve` refuses to start without a readable `ca.crt` — an issuer that is not a CA issuer leaves the control plane crash-looping.

## Lifecycle event signing key

The control plane signs every lifecycle event delivery with an Ed25519 key. Receivers pin its public key (`GET /lifecycle-events/public-key`, also shown on a project's settings page, tab "Integrations", group "Lifecycle events"), so the key must stay stable.

Without `lifecycleEvents.signingKey.existingSecret` the chart creates the `Certificate` `<fullname>-lifecycle-events` from the chart's issuer with `privateKey: {algorithm: Ed25519, encoding: PKCS8, rotationPolicy: Never}`. cert-manager renews the certificate after `tls.duration` but keeps the key. The chart sets `rotationPolicy` explicitly because cert-manager 1.18 and later default to `Always`. Only the private key is used; the certificate is required by the issuer.

Rotate the key manually:

1. Delete the Secret: `kubectl -n <namespace> delete secret <fullname>-lifecycle-events-key`. cert-manager issues a new key.
2. Restart the control plane: `kubectl -n <namespace> rollout restart deployment <fullname>-control-plane`. It reads the key only at startup.
3. Give receivers the new public key. Deliveries signed with the new key fail verification at a receiver that still pins the old one.

With `existingSecret`, replace the key in that Secret and restart the control plane.

## PostgreSQL Role Setup (`owner` & `app`)

Dark Factory separates database privileges between two PostgreSQL roles (`design/deployment.md` §4, ADR-0012):

1. **Owner role (`database.owner.user`, default `dark_factory_owner`)** — used **only** by the `dark-factory migrate` pre-install/pre-upgrade Helm hook `Job`. Owns the database and schema (`database.schema`), runs DDL migrations, and grants object-level permissions to the application role.
2. **Application role (`database.app.user`, default `dark_factory_app`)** — used at runtime by `dark-factory serve`. Has DML (`SELECT, INSERT, UPDATE, DELETE`) on application tables, `USAGE, SELECT` on sequences, and append-only (`SELECT, INSERT` — `UPDATE, DELETE, TRUNCATE` revoked) on `audit_log`. Holds no DDL rights.

The chart supports two provisioning modes controlled by `database.migrate.manageAppRole`:

### Option A: Declarative / Pre-Provisioned Roles without `CREATEROLE` (`database.migrate.manageAppRole: false`)

Recommended when managing PostgreSQL declaratively (e.g., **Crossplane** `postgresql.sql.m.crossplane.io/v1alpha1` `Role` + `Grant`, **CloudNativePG** managed roles, Terraform, or a DBA) where granting `CREATEROLE` to an application migration user is undesirable.

1. **Provision both roles externally (`LOGIN`, no `CREATEROLE` needed)**:
   - `dark_factory_owner`: owner of the target database (`database.database`) or granted `CREATE` + `CONNECT` (with `WITH GRANT OPTION` on `CONNECT`) on the database so it can run `CREATE SCHEMA IF NOT EXISTS "<schema>"` and grant `CONNECT` / schema / table privileges to `dark_factory_app`.
   - `dark_factory_app`: standard `LOGIN` role with no special role attributes.
   - Equivalent SQL when provisioning manually as a superuser:
     ```sql
     CREATE ROLE dark_factory_owner LOGIN PASSWORD '<owner-password>';
     CREATE ROLE dark_factory_app   LOGIN PASSWORD '<app-password>';
     CREATE DATABASE dark_factory OWNER dark_factory_owner;

     \connect dark_factory
     CREATE SCHEMA IF NOT EXISTS dark_factory AUTHORIZATION dark_factory_owner;
     ```
2. **Create the two Kubernetes `Secret`s in the instance namespace**:
   - `database.owner.existingSecret` (default `dark-factory-db-owner`, key `password`) — mounted **only** into the `migrate` hook `Job`.
   - `database.app.existingSecret` (default `dark-factory-db-app`, key `password`) — mounted **only** into the `control-plane` `Deployment` (not mounted into the `migrate` `Job` when `manageAppRole: false`).
3. **Disable role management in Helm values**:
   ```yaml
   database:
     migrate:
       manageAppRole: false
   ```
   On every install/upgrade, `dark-factory migrate` connects as `database.owner.user`, creates the schema if missing, runs embedded `sqlx` migrations, detects that `database.app.user` exists in `pg_roles`, and automatically re-applies all schema/table/sequence `GRANT`s and `audit_log` `REVOKE`s (`crates/df-db/src/migrate.rs`).

### Option B: `migrate`-Managed Application Role (`database.migrate.manageAppRole: true`, default)

When `database.migrate.manageAppRole: true`, only `dark_factory_owner` needs to be pre-provisioned, but it **must** hold the `CREATEROLE` attribute:

```sql
CREATE ROLE dark_factory_owner LOGIN PASSWORD '<owner-password>' CREATEROLE;
CREATE DATABASE dark_factory OWNER dark_factory_owner;
```

In this mode, the `migrate` hook `Job` mounts both `database.owner.existingSecret` and `database.app.existingSecret`, executes `CREATE ROLE "<app_role>" LOGIN PASSWORD ...` (or `ALTER ROLE ... PASSWORD ...` to rotate passwords), and then applies all schema/table grants.
