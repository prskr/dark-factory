## ADDED Requirements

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

### Requirement: Sidecar volumes
A sidecar with a scratch path SHALL mount an `emptyDir` there, with its ephemeral storage limit as size limit when set. When a sidecar has the shared directory on, the pod SHALL have one `emptyDir` with size limit `sandbox.sharedDirSizeLimit` (default `1Gi`), mounted at `/var/factory/shared` in the agent container and in every such sidecar. Without such a sidecar no container SHALL mount the shared directory.

#### Scenario: Data directory with a size limit
- **WHEN** sidecar `postgres` has scratch path `/var/lib/postgresql/data` and ephemeral storage limit `2Gi`
- **THEN** init container `postgres` mounts an `emptyDir` with size limit `2Gi` at that path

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

## MODIFIED Requirements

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
