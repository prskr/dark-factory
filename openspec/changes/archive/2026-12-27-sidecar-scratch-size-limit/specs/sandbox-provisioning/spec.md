# Spec Delta

## ADDED Requirements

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

## MODIFIED Requirements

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
