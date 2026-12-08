## ADDED Requirements

### Requirement: Policy before the pod
The control plane SHALL create a run's per-run policy (the `NetworkPolicy`, or the Cilium policy in `cilium` enforcement mode) before it creates the run's pod, and SHALL set the pod as the policy's owner once the pod exists. A policy without owner SHALL be deleted when the run is torn down. The guarantee is the order of the objects: when the network plugin enforces the policy is up to the plugin, and the sandbox security documentation SHALL state that assumption.

#### Scenario: Policy exists before the pod
- **WHEN** run 1 of `DF-7` with sidecar `playwright` is provisioned in a namespace without a default-deny policy
- **THEN** the run's policy is created before the pod

#### Scenario: Order seen on a cluster
- **WHEN** a watch on network policies and pods with the run's `dark-factory.io/run-id` label runs while run 1 of `DF-7` starts on the e2e cluster
- **THEN** the watch sees the policy added before the pod

#### Scenario: Owner set after the pod
- **WHEN** the pod of run 1 of `DF-7` has been created
- **THEN** its policy has the pod as owner and is garbage-collected with the pod

#### Scenario: Interrupted between policy and pod
- **WHEN** a replica stops after creating the policy of run 1 of `DF-7` and before creating its pod
- **THEN** the next provisioning attempt reuses the policy, creates the pod and sets the owner; a teardown before that deletes the ownerless policy
