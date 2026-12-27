# Design

## Context

`sidecar_container` in `crates/df-k8s/src/render/sidecars.rs` merges a sidecar's resources with `sandbox.sidecarDefaultResources` (`effective_resources` in `crates/df-core/src/sidecar.rs`). It sets the result on the init container and also uses the ephemeral storage limit as `sizeLimit` of the scratch `emptyDir`.

The kubelet runs three checks for local storage (`localStorageEviction` in `pkg/kubelet/eviction/eviction_manager.go`, read at Kubernetes v1.34.0). Each one evicts the **whole pod**:

| Check | Compares | With |
|---|---|---|
| `emptyDirLimitEviction` | the use of one `emptyDir` | its `sizeLimit` |
| `podEphemeralStorageLimitEviction` | the use of the pod: writable layers, logs and every disk `emptyDir` | the sum of the container limits that are set, sidecars included (`AggregateContainerLimits` in `component-helpers/resource/helpers.go`); no check if no container has one |
| `containerEphemeralStorageLimitEviction` | the writable layer and logs of one container | its limit; only `spec.containers`, so never a sidecar |

So a limit on a sidecar works only through the second check, where it limits the agent too. The first check is the one that fits a sidecar: it measures only the scratch directory, and its message names the volume (`Usage of EmptyDir volume "scratch-postgres" exceeds the limit "2Gi".`).

## Goals / Non-Goals

**Goals:**
- No setting of a sidecar limits the disk use of the agent.
- The form says what the value limits.

**Non-Goals:**
- Keeping a run alive when a scratch directory gets too large: rejected. Kubernetes evicts the pod, today and after this change.
- Correcting a limit that a `LimitRange` of the operator adds: rejected. The namespace belongs to the operator; the docs name the effect (D3).

## Decisions

### D1: A field "Scratch size limit" replaces the ephemeral storage limit

`SidecarSpec` gets `scratch_size_limit: Option<String>`. `resources.limits` of a sidecar accepts only `cpu` and `memory`. In the form, "Scratch size limit" stands next to "Scratch path" in the group "Start", with the hint "Optional. A run ends when the scratch directory grows above it." The ephemeral storage row of the group "Resources" keeps only the request.

The renderer uses `scratch_size_limit` as `sizeLimit`. `effective_resources` does not change: after D2 neither of its inputs holds an ephemeral storage limit.

Alternative rejected: keep the field "Ephemeral storage limit" and use it only for the scratch directory. No stored value would change, but the name promises a limit for the whole container, which is the misunderstanding that caused this problem.

**A limit without a scratch path is refused** ("Set a scratch path, or leave this empty."). It would limit nothing, and an admin would believe that it does. Alternative rejected: ignore it silently.

### D2: A default limit stops the control plane at startup

`SandboxProvisioningConfig::validate` in `crates/df-core/src/config.rs` refuses `ephemeral-storage` in `sandbox.sidecarDefaultResources.limits`. The error names the key and says what to use instead: the scratch size limit of a sidecar. The chart never set this entry, so only an operator who added it is affected.

Alternatives rejected:
- Ignore the entry: the operator believes that a limit applies.
- Use it as the default scratch size limit: a second meaning for a resource name, for a value nobody asked for.

A default **request** stays allowed.

### D3: The operator's own limit is a limit for the whole pod

`sandbox.resources.limits.ephemeral-storage` stays allowed and does not change. As sidecars have no limit, the sum in the second check is exactly this value. So it has two effects:

- The agent's writable layer and logs must stay below it (third check).
- The whole pod must stay below it: the agent, the writable layers and logs of all sidecars, their scratch directories, the shared directory and, for a read-only workspace, `/data`.

This is the right place for a pod limit: one value, set by the operator, who knows the nodes. An operator who sets it must size it for the sum. The docs give this rule and keep the present advice: without a strong reason, set no limit.

A `LimitRange` of the operator with a default ephemeral storage limit adds it to every container at admission, sidecars included. The sum of these limits then applies to the pod. The docs name this next to "Your own LimitRange".

### D4: The request stays, and has no upper bound

A request without a limit is valid: Kubernetes compares the two only if both are set, and requires a limit only for resources that cannot be overcommitted (`validateResourceRequirements` in `pkg/apis/core/validation/validation.go`; ephemeral storage can be). The request has two uses:

- The scheduler adds it to the pod's requests and picks a node with enough free disk.
- Under disk pressure, the kubelet first evicts pods that use more than they request (`rankDiskPressureFunc` in `pkg/kubelet/eviction/helpers.go`).

The rule "request at most its limit" stays for CPU and memory. For ephemeral storage there is no limit left to compare with. The request is not compared with the scratch size limit: it also covers the writable layer and the logs, so a higher request is correct.

### D5: One migration for stored sidecars, none for runs

A migration rewrites `project_sidecars.definition` where `resources.limits` has `ephemeral-storage`:

| Stored | After the migration |
|---|---|
| Limit and scratch path | `scratch_size_limit` has the value; the limit is removed |
| Limit, no scratch path | The limit is removed |
| No limit | Unchanged |

Dropping the limit without a scratch path loses nothing useful: it only limited the pod by accident.

`runs.sidecars` is not migrated. It records what a run was created with. A run that was created before the upgrade and gets its pod after it still has the old limit; its next run does not. Alternative rejected: also rewrite the array in `runs`, or filter in the renderer: more code for a case that ends by itself.

## Risks / Trade-offs

- [Nothing limits the writable layer and the logs of a sidecar] → Accepted. Kubernetes never limited them alone. An operator who needs a hard limit sets it for the pod (D3). Without one, a sidecar that fills the disk leads to disk pressure on the node, and the kubelet evicts pods that use more than they request first.
- [A scratch directory above its limit still ends the run, not only the sidecar] → The hint in the form and the docs say so. The message names the scratch volume, so the cause is clear.
- [An instance with a default limit does not start after the upgrade] → The error names the key and the fix; the upgrade notes list it as breaking.
- [An old control plane that saves a sidecar during the rollout drops the new field] → Accepted before the MVP.

## Migration Plan

1. An operator who set `sandbox.sidecarDefaultResources.limits.ephemeral-storage` removes it from the values.
2. The upgrade runs the migration in the `migrate` job before the control plane rolls.
3. There is no way back except the database backup, as for every migration (`docs/content/operations/upgrades.md`, "Rolling back").
