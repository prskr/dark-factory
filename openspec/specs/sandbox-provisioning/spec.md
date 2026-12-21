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
