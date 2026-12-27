# sandbox-provisioning Specification

## Purpose

Defines the Kubernetes resources that host a run — one cold-started Pod per run and one persistent volume per task — and their lifecycle (`design/agent-run.md` §5, ADR-0022, ADR-0030).

## Requirements

### Requirement: Task volume
The control plane SHALL create one ReadWriteOnce PVC per task with a writable workspace named `task-<key lower case>` in the sandbox namespace, using the configured StorageClass (the cluster's default StorageClass when none is configured) and size, before the task's first run and before any run that follows a volume deletion, and SHALL keep it after runs end. It SHALL NOT create a PVC for a task with a read-only workspace.

#### Scenario: First run of DF-1
- **WHEN** run 1 of `DF-1` is provisioned
- **THEN** PVC `task-df-1` exists and is mounted at `/data`

#### Scenario: Second run reuses the volume
- **WHEN** run 2 of `DF-1` is provisioned
- **THEN** no new PVC is created and the same PVC is mounted

#### Scenario: Recreated on the next run
- **WHEN** the volume of `DF-1` was deleted and a message is queued on `DF-1`
- **THEN** a new PVC `task-df-1` is created before the run and the runtime clones afresh

#### Scenario: No PVC for a read-only workspace
- **WHEN** a run of `DF-12-CHAT` is provisioned
- **THEN** no PVC `task-df-12-chat` is created

### Requirement: Sandbox per run
The control plane SHALL create one bare Pod per run (`restartPolicy: Never`) in the sandbox namespace with: the project image; entrypoint `/opt/factory/factory-agent run`; the runtime image read-only at `/opt/factory`, the run's harness image at `/opt/harness/<harness>` unless the project sets an adapter command; the data volume at `/data`; a memory volume at `/run/factory`; a cert-manager csi volume with the per-pod URI SAN; labels for instance, run, task, project and persona.

#### Scenario: Sandbox spec
- **WHEN** run 1 of `DF-1` is provisioned and project `DF` has no adapter command
- **THEN** pod `run-df-1-1` has volumes `/opt/factory` (image, read-only), `/opt/harness/claude-code` (image, read-only), `/data` (PVC `task-df-1`), `/run/factory` (memory) and the csi certificate, and label `dark-factory.io/run-id` with the run id

#### Scenario: Project with its own adapter
- **WHEN** a run of a project that sets an adapter command is provisioned
- **THEN** its pod has no `/opt/harness/claude-code` volume

#### Scenario: Plain pod without restarts
- **WHEN** run 1 of `DF-1` is provisioned
- **THEN** pod `run-df-1-1` has `restartPolicy: Never` and no owner reference

#### Scenario: Provisioning again is idempotent
- **WHEN** run 1 of `DF-1` is provisioned while pod `run-df-1-1` already exists
- **THEN** the call succeeds and the existing pod is kept

#### Scenario: No agent-sandbox needed
- **WHEN** the cluster has no `agents.x-k8s.io` resources installed
- **THEN** runs are provisioned and torn down normally

### Requirement: Sandbox runtime class
Sandbox pods SHALL use the configured runtime class. When none is configured (unset or empty), they SHALL have no `runtimeClassName` and run with the cluster's default runtime.

#### Scenario: Runtime class configured
- **WHEN** run 1 of `DF-1` is provisioned with runtime class `kata` configured
- **THEN** its pod has runtime class `kata`

#### Scenario: No runtime class configured
- **WHEN** run 1 of `DF-1` is provisioned and no runtime class is configured (unset or empty)
- **THEN** its pod has no `runtimeClassName` and runs with the cluster's default runtime

### Requirement: Restricted pod security
Sandbox pods SHALL run non-root with no privilege escalation, all capabilities dropped, the RuntimeDefault seccomp profile and `automountServiceAccountToken: false`, using a ServiceAccount without permissions.

#### Scenario: No Kubernetes API token
- **WHEN** the agent lists `/var/run/secrets/kubernetes.io/serviceaccount` in the sandbox
- **THEN** the directory doesn't exist

### Requirement: Teardown keeps the volume
Tearing down a run SHALL delete its Pod (and with it the network policy) and SHALL keep the task PVC. Teardown of an already deleted Pod SHALL succeed.

#### Scenario: Run ended
- **WHEN** the run of `DF-1` is torn down
- **THEN** its pod and network policy are gone and PVC `task-df-1` still exists

#### Scenario: Already deleted
- **WHEN** a run whose pod no longer exists is torn down
- **THEN** the call succeeds

### Requirement: Sandbox events
The provider SHALL report when a run's pod is running with its pod IP, and when a run's pod is deleted, failed or completed, or cannot start its container, including the reason. A pod that cannot start because its runtime or harness image volume cannot be pulled counts as unable to start. For a failed pod without a pod-level reason, the reason SHALL name the agent container's termination reason and exit code.

#### Scenario: Pod started
- **WHEN** the run's pod becomes Running with IP 10.0.3.7
- **THEN** a `Started` event with the run id and 10.0.3.7 is emitted

#### Scenario: Image pull fails
- **WHEN** the project image can't be pulled
- **THEN** a `Gone` event with a reason naming the image pull failure is emitted

#### Scenario: Harness image cannot be pulled
- **WHEN** the harness image `registry.example.org/claude-harness:missing` of a run's pod can't be pulled
- **THEN** a `Gone` event with a reason naming the image pull failure and the image is emitted within 30 seconds of the kubelet reporting the failure, and the run doesn't wait for the connect timeout

#### Scenario: Runtime image cannot be pulled
- **WHEN** the runtime image of a run's pod can't be pulled
- **THEN** a `Gone` event with a reason naming the image pull failure is emitted

#### Scenario: Container exits without a report
- **WHEN** the agent container of a run exits with code 0 and the pod reaches phase `Succeeded`
- **THEN** a `Gone` event with a reason naming the completed pod is emitted

#### Scenario: Container killed for memory
- **WHEN** the agent container of a run reaches its memory limit, is terminated with reason `OOMKilled` and exit code 137, and the pod reaches phase `Failed`
- **THEN** a `Gone` event with the reason `OOMKilled (exit code 137)` is emitted and the run ends `sandbox_lost`

#### Scenario: Pod evicted
- **WHEN** the kubelet evicts a run's pod under node memory pressure and the pod has reason `Evicted`
- **THEN** a `Gone` event with a reason naming `Evicted` is emitted

### Requirement: Startup verification
At startup the control plane SHALL verify that the configured sandbox namespace exists and that it holds the permissions it needs there, and SHALL refuse to start with a message naming each missing item. It SHALL never create the namespace.

#### Scenario: Missing permission
- **WHEN** the control plane may not create `persistentvolumeclaims` in the sandbox namespace
- **THEN** it exits non-zero with a message naming that permission

#### Scenario: Missing pod permission
- **WHEN** the control plane may not create `pods` in the sandbox namespace
- **THEN** it exits non-zero with a message naming that permission

#### Scenario: Missing event permission
- **WHEN** the control plane may not `watch` `events` in the sandbox namespace
- **THEN** it exits non-zero with a message naming that permission

#### Scenario: Missing pod log permission
- **WHEN** the control plane may not `get` the `pods/log` subresource in the sandbox namespace
- **THEN** it exits non-zero with a message naming that permission

#### Scenario: Missing quota permission
- **WHEN** the control plane may not `list` `resourcequotas` in the sandbox namespace
- **THEN** it exits non-zero with a message naming that permission

#### Scenario: Missing LimitRange permission
- **WHEN** the control plane may not `list` `limitranges` in the sandbox namespace
- **THEN** it exits non-zero with a message naming that permission

#### Scenario: Missing ConfigMap permission
- **WHEN** the control plane may not `create` `configmaps` in the sandbox namespace
- **THEN** it exits non-zero with a message naming that permission

#### Scenario: No agent-sandbox permissions required
- **WHEN** the control plane has no permissions on `agents.x-k8s.io` resources
- **THEN** startup verification passes

### Requirement: Harness image from the instance configuration
The harness image mounted for a run SHALL be the image configured for the run's harness (`harness.claudeCode.image` for `claude-code`, `harness.opencode.image` for `opencode`, `harness.mistralVibe.image` for `mistral-vibe`). A run whose harness has no configured image and whose project sets no adapter command SHALL fail provisioning with a message naming the harness.

#### Scenario: Configured image
- **WHEN** `harness.claudeCode.image` is `registry.example.org/claude-harness:0.95.0`
- **THEN** the pod's `/opt/harness/claude-code` volume references that image

#### Scenario: OpenCode image
- **WHEN** a run of an `opencode` persona starts and `harness.opencode.image` is `registry.example.org/opencode-harness:2.2.5`
- **THEN** the pod's `/opt/harness/opencode` volume references that image and the pod has no `/opt/harness/claude-code` volume

#### Scenario: Mistral Vibe image
- **WHEN** a run of a `mistral-vibe` persona starts and `harness.mistralVibe.image` is `registry.example.org/mistral-vibe-harness:3.2.4`
- **THEN** the pod's `/opt/harness/mistral-vibe` volume references that image and the pod has no `/opt/harness/claude-code` and no `/opt/harness/opencode` volume

#### Scenario: No image configured
- **WHEN** the harness of a run has no configured image and the project sets no adapter command
- **THEN** provisioning fails and the run ends `provisioning_failed` with a message naming the harness

### Requirement: Image volumes only
The runtime and the harness SHALL be delivered only as Kubernetes image volumes; no init-container delivery SHALL exist. The control plane's Kubernetes version SHALL be at least 1.36.

#### Scenario: Pod without init containers
- **WHEN** a sandbox pod is rendered
- **THEN** it has no init container for delivering the runtime or the harness

### Requirement: Deleting a task volume
The provider SHALL delete a task's PVC on request. Deleting a volume that doesn't exist SHALL succeed. A volume SHALL only be deleted for tasks without a non-terminal run.

#### Scenario: Volume deleted
- **WHEN** the volume of `DF-1`, which has no active run, is deleted
- **THEN** PVC `task-df-1` no longer exists

#### Scenario: Already gone
- **WHEN** the volume of a task whose PVC was removed by hand is deleted
- **THEN** the call succeeds

### Requirement: Sandbox image pull secrets
Sandbox pods SHALL list the instance's configured image pull secrets (`sandbox.imagePullSecrets`) as pod-level `imagePullSecrets`, in the configured order. They apply to the project image, the runtime image volume and the harness image volume. When none are configured, sandbox pods SHALL have no `imagePullSecrets`.

#### Scenario: Pull secrets configured
- **WHEN** run 1 of `DF-1` is provisioned with `sandbox.imagePullSecrets` set to `corp-mirror` and `ghcr-team`
- **THEN** pod `run-df-1-1` has `imagePullSecrets` `corp-mirror`, `ghcr-team` in that order

#### Scenario: No pull secrets configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.imagePullSecrets` is unset or empty
- **THEN** pod `run-df-1-1` has no `imagePullSecrets`

#### Scenario: Missing Secret
- **WHEN** a configured pull secret does not exist in the sandbox namespace and the project image needs credentials
- **THEN** the pod fails to pull its image and the run ends like any other failed sandbox start; the control plane does not check the Secret beforehand

### Requirement: Valid image pull secret names
The control plane SHALL refuse to start when an entry of `sandbox.imagePullSecrets` is not a valid Kubernetes Secret name (DNS-1123 subdomain: at most 253 characters, lowercase alphanumerics, `-` and `.`, starting and ending with an alphanumeric). The error SHALL name the option and the invalid entry.

#### Scenario: Invalid name
- **WHEN** the instance configuration sets `sandbox.imagePullSecrets` to `Corp_Mirror`
- **THEN** the control plane exits at startup with an error naming `sandbox.imagePullSecrets` and `Corp_Mirror`

#### Scenario: Empty name
- **WHEN** the instance configuration sets `sandbox.imagePullSecrets` to an empty string entry
- **THEN** the control plane exits at startup with an error naming `sandbox.imagePullSecrets`

### Requirement: Sandbox node selector
Sandbox pods SHALL carry the configured `sandbox.nodeSelector` labels as their `nodeSelector`. When none are configured (unset or empty), sandbox pods SHALL have no `nodeSelector`.

#### Scenario: Node selector configured
- **WHEN** run 1 of `DF-1` is provisioned with `sandbox.nodeSelector` `{dark-factory.io/pool: sandbox}`
- **THEN** pod `run-df-1-1` has `nodeSelector` `{dark-factory.io/pool: sandbox}`

#### Scenario: No node selector configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.nodeSelector` is unset or empty
- **THEN** pod `run-df-1-1` has no `nodeSelector`

#### Scenario: No matching node
- **WHEN** no node carries the configured labels
- **THEN** the pod stays `Pending` and the run ends `connect_timeout` after `runs.connectTimeoutSeconds`

### Requirement: Sandbox tolerations
Sandbox pods SHALL carry the configured `sandbox.tolerations` (key, operator, value, effect, toleration seconds) in the configured order. When none are configured, sandbox pods SHALL have no `tolerations` beyond those Kubernetes adds itself.

#### Scenario: Toleration configured
- **WHEN** run 1 of `DF-1` is provisioned with `sandbox.tolerations` `[{key: dark-factory.io/sandbox, operator: Exists, effect: NoSchedule}]`
- **THEN** pod `run-df-1-1` tolerates the taint `dark-factory.io/sandbox:NoSchedule`

#### Scenario: No tolerations configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.tolerations` is unset or empty
- **THEN** pod `run-df-1-1` has no `tolerations` from Dark Factory

### Requirement: Sandbox affinity
Sandbox pods SHALL carry the configured `sandbox.affinity` (Kubernetes node affinity, pod affinity and pod anti-affinity) as their `affinity`, unchanged. When none is configured (unset or empty), sandbox pods SHALL have no `affinity`. Affinity applies in addition to the node selector and the tolerations.

#### Scenario: Soft spread over nodes
- **WHEN** run 1 of `DF-1` is provisioned with a `sandbox.affinity` that has a preferred pod anti-affinity with weight 100, topology key `kubernetes.io/hostname` and label selector `dark-factory.io/instance: homelab`
- **THEN** pod `run-df-1-1` has exactly that `affinity`

#### Scenario: Spread falls back on a single node
- **WHEN** that soft spread is configured, the cluster has one node and two runs are active
- **THEN** both sandbox pods run on that node

#### Scenario: No affinity configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.affinity` is unset or empty
- **THEN** pod `run-df-1-1` has no `affinity`

### Requirement: Sandbox resources
The agent container of every sandbox pod SHALL have exactly the `requests` and `limits` of `sandbox.resources`. The control plane SHALL add no defaults of its own: a missing or empty map gives the container no entries of that kind, so a LimitRange of the namespace applies.

#### Scenario: Configured resources
- **WHEN** run 1 of `DF-1` is provisioned with `sandbox.resources` `{requests: {cpu: "1", memory: 2Gi}, limits: {memory: 8Gi}}`
- **THEN** the agent container requests `cpu: 1` and `memory: 2Gi`, is limited to `memory: 8Gi` and has no CPU limit

#### Scenario: No resources configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.resources` is not configured, or has empty `requests` and `limits`
- **THEN** the agent container of pod `run-df-1-1` has no resource requests and no limits

#### Scenario: Room for a namespace LimitRange
- **WHEN** run 1 of `DF-1` is provisioned without `sandbox.resources` in a sandbox namespace with an operator-managed LimitRange
- **THEN** the pod the control plane submits has no `resources` on the agent container, so the LimitRange's defaults apply at admission

#### Scenario: Running sandboxes keep their size
- **WHEN** `sandbox.resources` changes while run 1 of `DF-1` is active
- **THEN** pod `run-df-1-1` keeps the resources it was created with, and the next run of `DF-1` gets the new ones

### Requirement: Valid sandbox scheduling and resource settings
The control plane SHALL refuse to start when `sandbox.nodeSelector` has a key that is not a valid Kubernetes label key or a value that is not a valid label value, when a `sandbox.tolerations` entry is invalid, or when a `sandbox.resources` entry has an invalid resource name or quantity. The error SHALL name the option and the invalid entry.

#### Scenario: Invalid label value
- **WHEN** the instance configuration sets `sandbox.nodeSelector` to `{pool: "sandbox nodes"}`
- **THEN** the control plane exits at startup with an error naming `sandbox.nodeSelector` and `pool`

#### Scenario: Exists with a value
- **WHEN** a `sandbox.tolerations` entry has operator `Exists` and value `true`
- **THEN** the control plane exits at startup with an error naming `sandbox.tolerations`

#### Scenario: Toleration seconds without NoExecute
- **WHEN** a `sandbox.tolerations` entry has `tolerationSeconds: 60` and effect `NoSchedule`
- **THEN** the control plane exits at startup with an error naming `sandbox.tolerations`

#### Scenario: Invalid quantity
- **WHEN** the instance configuration sets `sandbox.resources.limits.memory` to `4 GB`
- **THEN** the control plane exits at startup with an error naming `sandbox.resources.limits` and `memory`

### Requirement: Valid sandbox affinity
The control plane SHALL refuse to start when `sandbox.affinity` does not parse as a Kubernetes affinity, has a field name Kubernetes does not know (also with an empty value), has a preferred term weight outside 1–100, a pod affinity term without a topology key, or a selector operator Kubernetes does not know. The error SHALL name `sandbox.affinity` and the path of the invalid entry. Other affinity errors SHALL surface as `provisioning_failed` with the API server's message.

#### Scenario: Misspelled affinity field
- **WHEN** the instance configuration sets `sandbox.affinity.podAntiAffinity.preferredDuringScheduling` (without `IgnoredDuringExecution`)
- **THEN** the control plane exits at startup with an error naming `sandbox.affinity`

#### Scenario: Misspelled field with an empty value
- **WHEN** the instance configuration sets `sandbox.affinity.podAntiAffinity.preferredDuringScheduling` to `[]` or to `null`
- **THEN** the control plane exits at startup with an error naming `sandbox.affinity`

#### Scenario: Known field set to null
- **WHEN** the instance configuration sets `sandbox.affinity.podAntiAffinity.requiredDuringSchedulingIgnoredDuringExecution: null`
- **THEN** the control plane starts and the field counts as unset

#### Scenario: Weight out of range
- **WHEN** a preferred pod anti-affinity term of `sandbox.affinity` has `weight: 101`
- **THEN** the control plane exits at startup with an error naming `sandbox.affinity` and the weight

#### Scenario: Missing topology key
- **WHEN** a pod anti-affinity term of `sandbox.affinity` has no `topologyKey`
- **THEN** the control plane exits at startup with an error naming `sandbox.affinity` and `topologyKey`

### Requirement: Data volume by workspace mode
The data volume at `/data` SHALL be the task PVC for a task with a writable workspace and the read-only data volume for a task with a read-only workspace. The choice SHALL follow the task's read-only workspace property, not its key or kind.

#### Scenario: Writable workspace
- **WHEN** run 1 of `DF-1` is provisioned
- **THEN** its pod mounts PVC `task-df-1` at `/data`

#### Scenario: Read-only workspace
- **WHEN** a run of `DF-12-CHAT` is provisioned
- **THEN** its pod mounts an `emptyDir` at `/data` and references no PVC

### Requirement: Read-only data volume
The pod of a run whose task has a read-only workspace SHALL mount at `/data` an `emptyDir` on node storage whose `sizeLimit` is `sandbox.readOnlyDataSizeLimit` (optional, a Kubernetes quantity, default `10Gi`). The control plane SHALL refuse to start when the value is not a valid quantity, with an error naming the option. The volume SHALL end with the pod.

#### Scenario: Default size limit
- **WHEN** a run of `DF-12-CHAT` is provisioned and `sandbox.readOnlyDataSizeLimit` is unset
- **THEN** the pod's `/data` volume is an `emptyDir` with `sizeLimit: 10Gi` and no `medium`

#### Scenario: Configured size limit
- **WHEN** `sandbox.readOnlyDataSizeLimit` is `4Gi`
- **THEN** pods of read-only workspaces get an `emptyDir` with `sizeLimit: 4Gi` and pods of writable workspaces are unchanged

#### Scenario: Volume follows the property, not the key
- **WHEN** a run of a task whose read-only workspace property is true is provisioned, whatever its key
- **THEN** its pod mounts an `emptyDir` at `/data` and no PVC is created

#### Scenario: Invalid size limit
- **WHEN** `sandbox.readOnlyDataSizeLimit` is `lots`
- **THEN** the control plane exits at startup with an error naming `sandbox.readOnlyDataSizeLimit`

#### Scenario: Next run starts empty
- **WHEN** a run of `DF-12-CHAT` ended and its pod was deleted, and the next run starts
- **THEN** `/data` of the new pod is empty before the runtime prepares it

### Requirement: Sidecar containers in the pod
The pod of a run with sidecars SHALL carry each sidecar of the run's snapshot as an init container with `restartPolicy: Always`, in the snapshot's order, with its image, command, args, env, TCP ports, resources, a startup probe from its start probe (period 2 s, failure threshold from the start timeout) and no readiness or liveness probe. The pod's `restartPolicy` SHALL stay `Never` and it SHALL NOT share the process namespace. A run without sidecars SHALL get a pod without init containers.

#### Scenario: Pod with a Playwright sidecar
- **WHEN** run 1 of `DF-7` is provisioned with sidecar `playwright` (port 8931, start timeout 60 s)
- **THEN** pod `run-df-7-1` has init container `playwright` with `restartPolicy: Always` and a TCP startup probe on 8931 with period 2 s and failure threshold 30, no `shareProcessNamespace`, and `restartPolicy: Never` on the pod

#### Scenario: Pod without sidecars
- **WHEN** run 1 of `DF-1` is provisioned and project `DF` has no sidecars
- **THEN** pod `run-df-1-1` has no init containers

#### Scenario: Sidecar resources reach the pod
- **WHEN** sidecar `playwright` has requests `500m`/`1Gi` and limits `2`/`2Gi`
- **THEN** init container `playwright` carries exactly these requests and limits, and the agent container keeps `sandbox.resources`

### Requirement: Sidecar default resources
A resource value a sidecar doesn't set SHALL come from `sandbox.sidecarDefaultResources`, per resource and separately for requests and limits. A default SHALL NOT contradict a value the sidecar sets: a default request above the sidecar's own limit of that resource SHALL be lowered to that limit, and a default limit below the sidecar's own request SHALL be raised to that request.

#### Scenario: Default resources fill the gaps
- **WHEN** `sandbox.sidecarDefaultResources` has requests `100m`/`128Mi` and limits `1`/`1Gi`, and sidecar `postgres` sets only `requests.memory: 512Mi`
- **THEN** init container `postgres` gets requests `100m`/`512Mi` and limits `1`/`1Gi`

#### Scenario: Own limit below the default request
- **WHEN** `sandbox.sidecarDefaultResources` has requests `100m`/`128Mi` and limits `1`/`1Gi`, and sidecar `redis` sets only `limits.memory: 64Mi`
- **THEN** init container `redis` gets requests `100m`/`64Mi` and limits `1`/`64Mi`

#### Scenario: Own request above the default limit
- **WHEN** `sandbox.sidecarDefaultResources` has requests `100m`/`128Mi` and limits `1`/`1Gi`, and sidecar `postgres` sets only `requests.memory: 4Gi`
- **THEN** init container `postgres` gets requests `100m`/`4Gi` and limits `1`/`4Gi`

### Requirement: Proxy variables and loopback
Every sidecar SHALL get the agent container's proxy variables. The `NO_PROXY` and `no_proxy` values of the agent container SHALL contain `localhost`, `127.0.0.1` and `::1`, in addition to the entries of `run-network-policy` ("Proxy and control plane wiring").

#### Scenario: Proxy variables in every sidecar
- **WHEN** the run has sidecars `playwright` and `postgres`
- **THEN** both have the agent container's `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` values and their lower-case forms

#### Scenario: Loopback in NO_PROXY
- **WHEN** any run is provisioned
- **THEN** the agent container's `NO_PROXY` contains `localhost`, `127.0.0.1` and `::1`

### Requirement: No ephemeral storage limit on sidecars
The provider SHALL set no ephemeral storage limit on a sidecar container, because Kubernetes applies the sum of these limits to the whole pod. The control plane SHALL refuse to start when `sandbox.sidecarDefaultResources.limits` has an `ephemeral-storage` entry, with an error naming the option. An ephemeral storage request, the sidecar's own or the default, SHALL be set on the container.

#### Scenario: Scratch size limit stays off the container
- **WHEN** a run is provisioned with sidecar `postgres`, which has a scratch path and scratch size limit `2Gi`, and `sandbox.resources` has no ephemeral storage limit
- **THEN** no container of the pod has an ephemeral storage limit

#### Scenario: Limit in the instance defaults
- **WHEN** the control plane starts with `sandbox.sidecarDefaultResources.limits.ephemeral-storage: 1Gi`
- **THEN** it exits with an error naming `sandbox.sidecarDefaultResources.limits` and `ephemeral-storage`

#### Scenario: Request without a limit
- **WHEN** `sandbox.sidecarDefaultResources.requests.ephemeral-storage` is `256Mi`, sidecar `postgres` sets the request `1Gi` and sidecar `redis` sets none
- **THEN** init container `postgres` has the ephemeral storage request `1Gi`, `redis` has `256Mi`, and neither has an ephemeral storage limit

#### Scenario: Limit of the operator on the agent container
- **WHEN** `sandbox.resources.limits.ephemeral-storage` is `20Gi` and a run is provisioned with sidecar `postgres`
- **THEN** the agent container has the limit `20Gi` and init container `postgres` has no ephemeral storage limit

### Requirement: Sidecar volumes
A sidecar with a scratch path SHALL mount an `emptyDir` there, with its scratch size limit as size limit when set. When a sidecar has the shared directory on, the pod SHALL have one `emptyDir` with size limit `sandbox.sharedDirSizeLimit` (default `1Gi`), mounted at `/var/factory/shared` in the agent container and in every such sidecar. Without such a sidecar no container SHALL mount the shared directory.

#### Scenario: Data directory with a size limit
- **WHEN** sidecar `postgres` has scratch path `/var/lib/postgresql/data` and scratch size limit `2Gi`
- **THEN** init container `postgres` mounts an `emptyDir` with size limit `2Gi` at that path

#### Scenario: Data directory without a size limit
- **WHEN** sidecar `postgres` has scratch path `/var/lib/postgresql/data` and no scratch size limit
- **THEN** init container `postgres` mounts an `emptyDir` without a size limit at that path

#### Scenario: Shared directory mounted
- **WHEN** the run has sidecar `playwright` with the shared directory on
- **THEN** the pod has one `emptyDir` with size limit `1Gi`, mounted at `/var/factory/shared` in `agent` and in `playwright`

#### Scenario: Shared directory not mounted
- **WHEN** the run's only sidecar `postgres` has the shared directory off
- **THEN** neither `agent` nor `postgres` mounts `/var/factory/shared`

### Requirement: Sidecar files ConfigMap
For a run with sidecar file entries, the provider SHALL create one `ConfigMap` (`run-<key>-<number>-files`) after the pod, owned by the pod, with one binary entry per file. Each file entry SHALL be a read-only `configMap` volume in its sidecar that maps the entry's keys to their paths below the mount path (a single file at the mount path itself), with mode `0555` for an executable entry, else `0444`. Provisioning again SHALL create a missing `ConfigMap`.

#### Scenario: Files ConfigMap of a run
- **WHEN** run 1 of `DF-7` is provisioned with sidecar `dex` and the file entry `dev/dex.yaml` at `/etc/dex/config.yaml`
- **THEN** `ConfigMap` `run-df-7-1-files` holds the file's bytes, is owned by pod `run-df-7-1`, and init container `dex` mounts it read-only at `/etc/dex/config.yaml`

#### Scenario: ConfigMap gone with the pod
- **WHEN** pod `run-df-7-1` is deleted
- **THEN** `ConfigMap` `run-df-7-1-files` is garbage-collected

#### Scenario: Interrupted between pod and ConfigMap
- **WHEN** a replica stops after creating pod `run-df-7-1` and before creating its `ConfigMap`
- **THEN** the next provisioning attempt creates the `ConfigMap` and the sidecar starts

### Requirement: Restricted sidecar containers
Every sidecar container SHALL have `allowPrivilegeEscalation: false` and all capabilities dropped, and SHALL inherit the pod's non-root user and group 1000, `fsGroup` 1000 and the `RuntimeDefault` seccomp profile, so the pod passes the `restricted` Pod Security Standard. Sidecars SHALL NOT mount the runtime image, a harness image, the certificate volume, the `/run/factory` memory volume or the task volume.

#### Scenario: Sidecar security context
- **WHEN** run 1 of `DF-7` is provisioned with sidecar `postgres`
- **THEN** init container `postgres` has `allowPrivilegeEscalation: false`, capabilities `drop: [ALL]` and none of the volumes `factory-runtime`, `tls`, `tmpfs` or `task-data`

### Requirement: Sidecar start events
While the agent container of a run has not started, the provider SHALL report a `Gone` event with a reason starting `sidecar <name> failed to start:` when a sidecar's container can't be created (`CreateContainerConfigError`, `CreateContainerError`) or when it terminated once (restart count 1 or more, reason and exit code of the termination). Later restarts SHALL NOT produce a `Gone` event.

#### Scenario: Missing config
- **WHEN** init container `postgres` waits with reason `CreateContainerConfigError`
- **THEN** a `Gone` event with a reason starting `sidecar postgres failed to start: CreateContainerConfigError` is emitted

#### Scenario: Restart after the start
- **WHEN** sidecar `playwright` is restarted while the agent container is running
- **THEN** no `Gone` event is emitted

### Requirement: Startup probe failures
While the agent container has not started, the kubelet's `Killing` event for a failed startup probe of a sidecar (`involvedObject.fieldPath` naming its init container) SHALL produce a `Gone` event at once, with reason `sidecar <name> failed to start: start probe failed`, without waiting for the termination. A termination with exit code 137 or 143 that arrives first SHALL wait up to 5 s for that event and SHALL then be reported with its exit code.

#### Scenario: Probe event first
- **WHEN** the kubelet event `Killing` "failed startup probe" for `spec.initContainers{playwright}` arrives, and `playwright` ignores `SIGTERM` for 30 s
- **THEN** one `Gone` event with reason `sidecar playwright failed to start: start probe failed` is emitted when the event arrives

#### Scenario: Termination first
- **WHEN** the termination of `playwright` with exit code 137 arrives, and 2 s later its `Killing` "failed startup probe" event
- **THEN** one `Gone` event with reason `sidecar playwright failed to start: start probe failed` is emitted

#### Scenario: No probe event
- **WHEN** `playwright` terminates with exit code 137 and no probe event of that container arrives within 5 s
- **THEN** one `Gone` event with reason `sidecar playwright failed to start: Error (exit code 137)` is emitted

### Requirement: Sidecar image pull events
While the agent container of a run has not started, a sidecar image that can't be pulled (waiting `ErrImagePull`, `ImagePullBackOff` or `InvalidImageName`, or a kubelet pull failure event whose `involvedObject.fieldPath` names the sidecar's init container) SHALL produce a `Gone` event with reason `sidecar <name>: image pull failed: <image>`, also when the kubelet event arrives before the pod status.

#### Scenario: Sidecar image pull failure
- **WHEN** init container `postgres` waits with reason `ImagePullBackOff`
- **THEN** a `Gone` event with reason `sidecar postgres: image pull failed: <image>` is emitted

#### Scenario: Pull failure event arrives first
- **WHEN** the kubelet event `Failed to pull image "<postgres image>"` arrives before the pod status shows the waiting reason
- **THEN** the first `Gone` event of the run already has the reason `sidecar postgres: image pull failed: <image>`

#### Scenario: Two sidecars with the same image
- **WHEN** sidecars `pg-a` and `pg-b` use the same image and the kubelet's pull failure event names `spec.initContainers{pg-b}`
- **THEN** the `Gone` reason names `pg-b`

### Requirement: Pod the quota can never admit
Before creating a run's pod, the provider SHALL check it against the CPU and memory `hard` values of every `ResourceQuota` of the namespace that applies to the pod (unscoped, or scoped by `Terminating`, `NotTerminating`, `BestEffort`, `NotBestEffort`, `PriorityClass`). After the defaults Kubernetes applies (design: "Quota pre-check") each container SHALL set every such resource and the total SHALL fit. Else no pod is created and provisioning fails, not as `capacity`.

#### Scenario: Missing value under a quota
- **WHEN** the namespace quota limits `limits.memory`, the operator removed the memory limit from `sandbox.sidecarDefaultResources`, and sidecar `postgres` has no memory limit
- **THEN** no pod is created and the run ends `provisioning_failed` with a reason naming `postgres`, `limits.memory` and the quota, not `capacity`

#### Scenario: Limit without request
- **WHEN** the namespace quota limits `requests.cpu` and sidecar `postgres` sets only a CPU limit of `1`
- **THEN** the check counts a CPU request of `1` for `postgres` and the pod is created if the totals fit

#### Scenario: Operator LimitRange with a quota
- **WHEN** the operator manages the namespace with a `LimitRange` whose container defaults set CPU and memory, a quota on `limits.memory`, and `sandbox.resources: {requests: null, limits: null}`
- **THEN** the check counts the `LimitRange` defaults for the agent container and the pod is created if the totals fit

#### Scenario: Scoped quota that doesn't apply
- **WHEN** the namespace has a quota with `scopeSelector` on a `PriorityClass` that the run pod doesn't use
- **THEN** the check ignores that quota

#### Scenario: Scoped quota that applies
- **WHEN** the namespace has a `NotTerminating` quota with `limits.memory` 4Gi and the agent (4Gi) plus a sidecar (2Gi) need 6Gi
- **THEN** no pod is created and the run ends `provisioning_failed` with a reason naming `limits.memory` and the quota, not `capacity`

#### Scenario: Best effort without defaults and quota
- **WHEN** the namespace has no `ResourceQuota`, `sandbox.sidecarDefaultResources` is empty and sidecar `postgres` has no resources
- **THEN** the pod is created with `postgres` without requests and limits

#### Scenario: Sidecars too large for the quota
- **WHEN** the quota allows `limits.memory` 64Gi and the agent (4Gi) plus sidecars (64Gi) need 68Gi
- **THEN** no pod is created and the run ends `provisioning_failed` with a reason naming `limits.memory`, 68Gi and 64Gi, and the task is resumed or failed per "Automatic resume after infrastructure failures"

#### Scenario: Quota used by other runs
- **WHEN** the pod fits the quota on its own but other runs use the rest
- **THEN** the pod is rejected by quota admission and the run ends `provisioning_failed` with detail `capacity`, as today
