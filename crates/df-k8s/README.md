# df-k8s

Kubernetes integration crate for Dark Factory: `SandboxProvider` implementation (managing one plain `Pod` per run and persistent task volumes), identity resolution from pod informers, per-run `NetworkPolicy` rendering and reconciliation, and `SecretStore` implementation reading Kubernetes Secrets (`K8sSecretStore`). It serves the secret reference scheme `k8s`: `k8s://<secret>/<key>` addresses key `<key>` of Secret `<secret>` in the instance namespace (a Secret name that is no DNS-1123 subdomain, other schemes, a third segment or a field are `InvalidReference` before any API call). The four operations: `get`; `create_if_absent` (the caller's value, the control plane generates it; a lost create race reads the stored value; an existing Secret without the key is `NotFound` and never changed; created Secrets carry the labels `app.kubernetes.io/name`, `app.kubernetes.io/managed-by` and `app.kubernetes.io/instance`); `replace` (the value of one key of an existing Secret, other keys kept; a Secret without the key is `NotFound`; the fetched `resourceVersion` makes a concurrent change a `Backend` error instead of a lost update); `delete` (removes the key, deletes the Secret with the last key, missing Secret or key succeed). Deleting a whole Secret needs the RBAC verb `delete`, which the chart does not grant yet.

## Spike Results (Iteration 1 §7)

Spikes 1.1-1.4 were run on the development cluster (Kata, cert-manager CSI driver, agent-sandbox at the time, Cilium) and verified by the project owner (statement of 2026-10-21; the commands were not run or recorded by the implementing agent).

| Spike | Result |
|---|---|
| 1.1 Image volumes | An `image` volume mounted read-only at `/opt/factory` works with containerd and Kata. Image volumes are the only delivery of the runtime and the harness; the cluster must run Kubernetes 1.36 or newer (image volumes GA). |
| 1.2 cert-manager CSI driver | `csi.cert-manager.io` volumes mount at `/run/factory/tls` (`tls.crt`, `tls.key`, `ca.crt`) and substitute `${POD_NAMESPACE}`, `${POD_NAME}`, `${POD_UID}` into the URI SAN. |
| 1.3 Pod template | The pod (formerly through the agent-sandbox controller, since removed) carries `runtimeClassName`, `automountServiceAccountToken: false`, `hostAliases`, the restricted `securityContext`, `image`/`csi`/PVC/`emptyDir` volumes to the pod. |
| 1.4 NetworkPolicy | Policies are enforced and pod source IPs are preserved. |

## Provisioning Configuration Keys

All defaults live in one place: `impl Default for df_core::config::SandboxSectionConfig`. A key missing from the `sandbox` table takes its value from there; `ProvisioningConfig` is built from that section in code and has no defaults of its own. The Helm chart renders every key below, so its `values.yaml` is what applies in a chart install.

An empty string for `storageClass` or `runtimeClassName` counts as unset.

| Key | Required | Default | Effect |
|-----|----------|---------|--------|
| `sandbox.namespace` | no | `dark-factory-sandboxes` | Namespace where sandboxes and task PVCs are provisioned. |
| `sandbox.instanceNamespace` | no | `dark-factory` | Namespace of the control plane release (Lease, Service lookups, Secrets). |
| `sandbox.serviceAccountName` | no | `dark-factory-sandbox` | ServiceAccount of sandbox pods (`automountServiceAccountToken: false`). |
| `sandbox.storageClass` | no | unset | StorageClass of task PVCs. Unset: no `storageClassName` is rendered and the cluster's default StorageClass applies. |
| `sandbox.pvcSize` | no | `20Gi` | Storage request of task PVCs. A Kubernetes quantity above zero; anything else is rejected at startup. |
| `sandbox.readOnlyDataSizeLimit` | no | `10Gi` | Size limit of the `emptyDir` that serves as `/data` of a run with a read-only workspace (a chat): the pod has no PVC, and `RunSandboxSpec.data_volume` is `EmptyDir { size_limit }` instead of `Pvc { claim_name }`. Same value rules as `pvcSize`. |
| `sandbox.sharedDirSizeLimit` | yes | none (the chart renders `1Gi`) | Size limit of the shared directory (`/var/factory/shared`) of a run with sidecars. Same value rules as `pvcSize`. |
| `sandbox.sidecarDefaultResources` | yes | none (the chart renders requests `100m`/`128Mi`, limits `1`/`1Gi`) | `requests` and `limits` (the shape of `sandbox.resources`) a sidecar gets for what its definition doesn't set. `{}` sets nothing. Invalid resource names or quantities fail startup. `limits` must not hold `ephemeral-storage`: a limit on a sidecar limits the whole pod, so the control plane refuses to start with it and names the key; use a sidecar's scratch size limit instead. A default ephemeral storage request stays allowed. |
| `sandbox.runtimeClassName` | no | unset | Runtime class of sandbox pods. Unset: no `runtimeClassName` is rendered and the cluster's default runtime applies. Set `kata` for microVM isolation. |
| `sandbox.nodeSelector` | no | `{}` | Labels (key to value) a node must carry to run a sandbox pod; set as the pod's `nodeSelector`. Empty: no `nodeSelector`. Keys and values are validated at startup. |
| `sandbox.tolerations` | no | `[]` | Taints sandbox pods tolerate, as Kubernetes tolerations (`key`, `operator` `Equal` or `Exists`, `value`, `effect`, `tolerationSeconds`), in order. Empty: no tolerations. Unknown fields and invalid combinations fail startup. |
| `sandbox.affinity` | no | unset | Kubernetes `affinity` (`nodeAffinity`, `podAffinity`, `podAntiAffinity`) set on every sandbox pod unchanged, next to the node selector and tolerations. `{}` counts as unset. Startup fails on an unknown field, a weight outside 1-100, a missing `topologyKey`, an unknown selector operator or `values` that do not fit the operator; the API server checks the rest. |
| `sandbox.resources` | no | empty `requests` and `limits` | Requests and limits (resource name to quantity) of the agent container. The control plane has no defaults: it sets exactly these entries, and an empty map sets none, so a LimitRange of the namespace applies. The Helm chart sets the defaults (`250m`/`512Mi` requests, `2`/`4Gi` limits). Names and quantities are validated at startup. |
| `sandbox.issuerName` | yes | none | cert-manager issuer for sandbox client certificates. The chart renders it (`dark-factory-ca-issuer`); an empty value fails startup naming the key. |
| `sandbox.issuerKind` | no | `ClusterIssuer` | Kind of that issuer. Sandbox certificates are requested from the sandbox namespace, so this must be a `ClusterIssuer`. |
| `sandbox.issuerGroup` | no | `cert-manager.io` | API group of that issuer. |
| `sandbox.certificateDuration` | no | `6h` | Lifetime of sandbox client certificates. |
| `sandbox.certificateRenewBefore` | no | `2h` | Renewal window of sandbox client certificates. |
| `sandbox.runtimeImage` | yes | none | Runtime image delivered to `/opt/factory`. It follows the release, so the chart renders it; an empty value fails startup naming the key. |
| `sandbox.clusterDomain` | no | `cluster.local` | Cluster DNS domain for Service FQDN host aliases. |
| `sandbox.logLevel` | no | `info` | `RUST_LOG` directive set in the sandbox runtime's environment. Passed on as is; the runtime falls back to `info` (with a warning) for an invalid value. |
| `sandbox.controlPlaneIp` | no | resolved | ClusterIP sandboxes use to reach the agent port. Unset: resolved from the control plane Service at startup. |
| `sandbox.gatewayIp` | no | resolved | ClusterIP of the egress gateway proxy. Unset: resolved from the gateway Service at startup. |
| `sandbox.controlPlaneServiceName` | no (the chart sets it) | fallback list | Service to resolve the control plane IP from. **Fallback when unset:** tries `<instanceName>-control-plane`, then `dark-factory-control-plane`, in `sandbox.instanceNamespace`. |
| `sandbox.gatewayServiceName` | no (the chart sets it) | fallback list | Service to resolve the gateway IP from. **Fallback when unset:** tries `<instanceName>-gateway`, `<instanceName>-egress-gateway`, then `dark-factory-gateway`. |
| `sandbox.controlPlaneTlsServerName` | no (the chart sets it) | `<instanceName>-control-plane` | Server name sandboxes verify on the agent endpoint. It must be a DNS name of the control plane certificate. |
| `clusterTargets.anyNamespace` | no | `false` | The control plane may read Services and EndpointSlices in every namespace. |
| `clusterTargets.namespaces` | no | `[]` | Namespaces it may read when `anyNamespace` is `false`. |

Harness image (not part of the `sandbox` table; `dark-factory` passes it on as `ProvisioningConfig.harness_images`):

| Key | Required | Default | Effect |
|-----|----------|---------|--------|
| `harness.claudeCode.image` | no | `ghcr.io/prskr/dark-factory/claude-harness:0.118.1` | Image of the `claude-code` harness (adapter, Node.js, Claude Code CLI), mounted read-only at `/opt/harness/claude-code` (volume `harness-claude-code`) unless the run's project sets an adapter command. A blank value counts as not configured: a run that needs the image then fails provisioning with a message naming the harness. |
| `harness.opencode.image` | no | `ghcr.io/prskr/dark-factory/opencode-harness:2.5.1` | Image of the `opencode` harness (patched OpenCode release binary and the musl runtime it needs), mounted read-only at `/opt/harness/opencode` (volume `harness-opencode`) in `opencode` runs unless the run's project sets an adapter command. The pod of an `opencode` run has no `claude-code` volume. Blank counts as not configured, as above. |
| `harness.mistralVibe.image` | no | `ghcr.io/prskr/dark-factory/mistral-vibe-harness:3.2.10` | Image of the `mistral-vibe` harness (the Vibe prefix with its own Python and C runtime), mounted read-only at `/opt/harness/mistral-vibe` (volume `harness-mistral-vibe`) in `mistral-vibe` runs unless the run's project sets an adapter command. The pod of a `mistral-vibe` run has no `claude-code` and no `opencode` volume. The tag is the Vibe version. Blank counts as not configured, as above. |

The sandbox also gets `DF_LOG_FORMAT`, set to the control plane's own log format (`text` or `json`), next to `RUST_LOG` from `sandbox.logLevel`. See `docs/content/observability/logging.md`.

The chart always sets the three name keys from the release's `fullname`; the fallbacks only matter for hand-written configs.

## Behavior Reference

- **Cluster targets.** The egress allowlist (`cluster-service` rows that apply to the run: instance-scoped plus the run's project) is resolved against the cluster for every provision and reconcile, rule by rule. A rule that cannot be resolved never blocks the others:
  - **Transient errors** (timeout, `5xx`, `408`, `429`, connection errors, a named `targetPort` that no selected pod exposes, so no EndpointSlice port is named after the Service port): the rule's last good resolution is used, with a warning naming the rule, so a hiccup does not revoke access of a live run.
  - **Permanent errors** (`404`, `403` and other `4xx`; a headless Service without `allowDns`; configured ports that match no Service port; no ports at all): the cached resolution is evicted and the rule is skipped with a warning naming it, so stale access (old selectors, `/32` blocks) is not kept.
  - A transient error without a cached resolution reports the rule as unavailable: provisioning creates no pod and the run stays `provisioning` until a later attempt resolves the rule or the connect timeout ends the run; reconcile keeps the run's current NetworkPolicy meanwhile. A permanent error without a cached resolution skips the rule (fail closed).
  - A rule that is no longer in the allowlist is dropped from every policy. The cache is kept per project key and pruned to the rules of the latest call of that project, so a removed and re-added rule starts without history.
  - Rules resolve one after another (worst case two API calls of `K8S_API_TIMEOUT` per rule).
  - If the allowlist itself cannot be read (database error), provisioning fails and the run ends `provisioning_failed`; reconcile keeps the run's current NetworkPolicy.
- **Named `targetPort`.** Resolved through the EndpointSlices of the Service. EndpointSlice ports are named after the Service port's `name`, so that name is matched; ports of all matching slices are allowed (pods may use different numbers for the same name).
- **Sandbox events.** `Started` once a pod runs with an IP. `Gone` once per run for a deleted or failed pod, an image-pull / config error in a container (even if the pod never ran), a pod that completed without a run report (phase `Succeeded`), or a pod that is missing after a watch relist (a relist never sends deletes). Only objects this process has seen are compared; after a control plane restart nothing is known. To cover that gap, the scheduler sweeps once when it starts: every non-terminal run in `connecting` or later whose sandbox no longer exists ends as `sandbox_lost` ("sandbox pod no longer present after a control plane restart"). `pending` and `provisioning` runs are skipped (the tick provisions them again). A failed existence check is logged and retried one tick later, 3 passes in all; a run still unchecked then ends through the connect timeout or wall-clock hard stop if its pod is really gone.
  - **Image volume pull failures.** A failed pull of an image of the sandbox pod (the harness image volume or the project image) ends the run `Gone` with `image pull failed: <image>: <message>` instead of waiting for the connect timeout. On containerd the container status reports `ErrImagePull` for it, which the pod watcher already maps. A second watcher on the core v1 `Events` of pods in the sandbox namespace (`involvedObject.kind=Pod`) is defense in depth for runtimes that only report the failure as an Event (reason `Failed`, message `Failed to pull image "<image>": …`). Such an Event is ignored when its pod is not in the pod watcher's store, is no longer `Pending`, or has a different UID (an earlier pod with the same name). Both sources share one tracker, so a run is reported `Gone` once.
- **Timeouts.** Every Kubernetes API call made by this crate is bounded by `K8S_API_TIMEOUT` (5 s).
- **Loops.** The reconcile loop ends when shutdown is requested, or when the shutdown or leader channel sender is gone. A closed notification channel only disables that trigger; the 30 s resync continues.

## Leadership & NetworkPolicy Reconciliation

Reconciliation of sandbox `NetworkPolicy` objects is managed by the leader instance:
- **Leader Election Lease**: Stored as a `coordination.k8s.io/v1` `Lease` named `<instanceName>-leader` in the instance namespace.
  - Duration: 15 seconds (`DEFAULT_LEASE_DURATION_SECONDS`, must be positive), renewed every 5 seconds.
  - Shutdown: The lease holder identity and renew timestamp are cleared upon graceful shutdown so standby instances can acquire leadership immediately without waiting for lease expiration.
- **Reconciliation Triggers**:
  1. *Database Notifications*: Listens on the PostgreSQL notification channel for `egress_policy` and `reconnected` events, triggering immediate policy re-rendering.
  2. *Kubernetes Watches*: Watches `Service` and `EndpointSlice` objects in the cluster-target namespaces (`clusterTargets.namespaces`, all namespaces with `anyNamespace`), with backoff; watch errors are logged. With no target namespace nothing is watched.
  3. *Debounce*: notifications arriving within 1 s of the first one are served by one reconcile pass.
  4. *Periodic Resync*: Re-syncs every 30 seconds to reconcile drift or out-of-band policy edits.
- **TLS Name Derivation**: See `sandbox.controlPlaneTlsServerName`.

## Required RBAC Permissions

The control plane verifies the following with `SelfSubjectAccessReview` at startup and refuses to start if one is missing; the error lists every missing permission of every checked namespace. The chart grants them (`templates/rbac.yaml`).
- **Sandbox Namespace**:
  - `core` `persistentvolumeclaims`: `create`, `get`, `list`, `watch`, `patch`, `delete`
  - `networking.k8s.io` `networkpolicies`: `create`, `get`, `delete`, `list`, `watch`, `patch`
  - `core` `pods`: `create`, `get`, `list`, `watch`, `delete`
  - `core` `events`: `get`, `list`, `watch`
  - `core` `pods/log`: `get` (the logs of sidecars)
  - `core` `resourcequotas`, `limitranges`: `list` (the quota check before a pod is created)
  - `core` `configmaps`: `create`, `get`, `delete` (the files of sidecars)
- **Instance Namespace**:
  - `coordination.k8s.io` `leases`: `create`, `get`, `update`
  - `core` `services`: `get`
  - `core` `secrets`: `get`. The chart also grants `create` and `update` (not checked at startup): the control plane creates the generated webhook Secrets and the persona signing keys (`df-persona-key-<id>`), and replaces a persona's key on a rotation. Neither verb can be limited by name, because the persona ids are not known in advance.
- **Each cluster-target namespace** (cluster-wide with `anyNamespace`):
  - `core` `services`: `get`, `list`, `watch`
  - `discovery.k8s.io` `endpointslices`: `list`, `watch` (the chart grants `get` as well)
- **Cluster Scope**:
  - `core` `namespaces`: `get` (scoped to the sandbox namespace via `resourceNames`). A `403` on this lookup is reported as a missing permission.

## Test Coverage

Line coverage from `cargo llvm-cov -p df-k8s`: **86.88 %** (3,141 lines, 412 missed; the figure includes the inline test code of each file). Region coverage 85.81 %. The target is 70 %.

Not covered by automated runs (`#[ignore]`, need a cluster): the live cluster tests below, and in `dark-factory` `serve_startup_check_refuses_to_start_with_missing_role` and `serve_starts_with_the_charts_rbac`.

### Live cluster tests

The `#[ignore]` tests of this crate run against any cluster with a Dark Factory release whose Helm release name is `dark-factory` (the tests look up the `dark-factory-control-plane` and `dark-factory-gateway` Services and derive the sandbox namespace `<namespace>-sandboxes` and the issuer `<namespace>-dark-factory-ca-issuer`). `KUBECONFIG` selects the cluster.

| Test | Checks |
| --- | --- |
| `test_provider_live_cluster_integration` | Provisions a sandbox, waits for a `Started` event with a pod IP, tears it down. |
| `test_reconciliation_live_cluster` | `reconcile_active_runs` against the cluster; does not exercise the loop or the 30 s window. |
| `policy_loop_live_reverts_manual_edit_and_adds_new_target` | The policy loop reverts a manual NetworkPolicy edit and adds a new target. |
| `sandbox_reaches_the_target_cluster_ip_and_not_another_service` | A run-labelled pod reaches the ClusterIP of the Service in its NetworkPolicy and not a second Service (`nc -z`, exit code read from the pod status); a control pod outside the sandbox namespace reaches both. |

| Variable | Required | Default | Effect |
| --- | --- | --- | --- |
| `DF_LIVE_RUNTIME_IMAGE` | yes | – | Runtime image of the sandbox pods. The tests fail with a message naming the variable when it is unset. |
| `DF_LIVE_INSTANCE_NAMESPACE` | no | `dark-factory-dev` | Namespace of the release. |
| `DF_LIVE_STORAGE_CLASS` | no | `longhorn` | Storage class of the task volumes; empty uses the cluster default. |
| `DF_LIVE_RUNTIME_CLASS` | no | `kata` | Runtime class of the sandbox pods; empty sets none. |

The tests share the sandbox namespace and interfere when run in parallel; run them with one thread. Against the kind cluster of `E2E_KEEP=1 just e2e-local`:

```bash
kind get kubeconfig --name df-e2e > target/tmp/kind-df-e2e.kubeconfig
KUBECONFIG=target/tmp/kind-df-e2e.kubeconfig \
DF_LIVE_RUNTIME_IMAGE=ghcr.io/prskr/dark-factory/runtime:e2e \
DF_LIVE_INSTANCE_NAMESPACE=dark-factory DF_LIVE_STORAGE_CLASS= DF_LIVE_RUNTIME_CLASS= \
cargo test -p df-k8s --lib -- --ignored --test-threads=1
```
