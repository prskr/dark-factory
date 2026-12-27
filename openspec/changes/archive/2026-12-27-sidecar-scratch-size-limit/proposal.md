# Proposal

## Why

An admin who sets an ephemeral storage limit on a sidecar also limits the agent. Kubernetes adds up the ephemeral storage limits of all containers in a pod and compares the sum with the disk use of the whole pod. The agent container has no such limit by default, so the sidecar's limit becomes the limit of the pod. In the dev instance, a limit of `512Mi` on the Playwright sidecar evicted implementation tasks several times.

The limit also never does what it says: Kubernetes does not check it for the sidecar alone.

## What Changes

- **BREAKING: a sidecar has no ephemeral storage limit any more.** The field is gone from the form, and no sidecar container gets such a limit.
- **New field "Scratch size limit"** next to the scratch path. It is the size limit of the scratch directory and of nothing else. It is optional, and it needs a scratch path.
- **The ephemeral storage request stays.** It helps the scheduler to find a node with enough disk and limits nothing.
- **BREAKING: `sandbox.sidecarDefaultResources.limits` must not hold `ephemeral-storage`.** The control plane refuses to start with it and names the key. The chart does not set it. A default request stays allowed.
- **Stored sidecars are migrated:** the old limit becomes the scratch size limit if the sidecar has a scratch path. Otherwise it is dropped.
- **Docs** say what limits the disk use of a pod, and what `sandbox.resources.limits.ephemeral-storage` means for a pod with sidecars.

What is lost: nothing limits the writable layer and the logs of a sidecar. The old limit did not limit them alone either.

## Out of Scope

- **A limit on the writable layer of one sidecar:** rejected. Kubernetes has no such check for sidecars.
- **An instance default for the scratch size limit:** rejected. The admin who sets the scratch path knows the size.
- **Changes to `sandbox.resources`:** rejected. An operator can still set an ephemeral storage limit on the agent container.
- **The full Kubernetes message in the run detail:** a separate task, already started.
- **TD-20, TD-127** (`deploy/helm/dark-factory/values.yaml`): this change only edits a comment there, not the values those entries are about.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sidecar-services`: "Sidecar definition" and "Sidecar resources" change; new requirement "Sidecar scratch size limit".
- `sandbox-provisioning`: "Sidecar volumes" changes; new requirement "No ephemeral storage limit on sidecars".

## Impact

- **Code:** `crates/df-core/src/sidecar.rs`, `crates/df-core/src/config.rs`, `crates/df-k8s/src/render/sidecars.rs`, `crates/df-web/src/config_pages/sidecars/form.rs`.
- **Database:** one migration that rewrites `project_sidecars.definition`. No new column.
- **Configuration:** one new startup check. No new key, no change to the default values of the chart.
- **Docs:** `docs/content/using/sidecars.md`, `docs/content/operations/sandbox-nodes-and-resources.md`, `docs/content/operations/troubleshooting.md`, `docs/content/operations/upgrades.md`, `crates/df-agent-channel/docs/configuration.md`, `crates/df-k8s/README.md`, `deploy/helm/dark-factory/README.md`.
- **Domain model:** unchanged; no new glossary term, no ADR.
