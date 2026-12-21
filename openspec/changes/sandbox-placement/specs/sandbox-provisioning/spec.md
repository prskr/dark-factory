## ADDED Requirements

### Requirement: Sandbox profile label
A sandbox pod SHALL carry the label `dark-factory.io/sandbox-profile` with the name of the run's sandbox profile when the run has one, and SHALL NOT carry that label otherwise. Only the control plane SHALL set it: a label of that name among the run's other labels SHALL be dropped.

#### Scenario: Profile label
- **WHEN** run 1 of `DF-1` is provisioned with sandbox profile `light`
- **THEN** pod `run-df-1-1` has label `dark-factory.io/sandbox-profile: light`

#### Scenario: No profile, no label
- **WHEN** run 1 of `DF-1` is provisioned without a sandbox profile and its other labels contain `dark-factory.io/sandbox-profile: large`
- **THEN** pod `run-df-1-1` has no label `dark-factory.io/sandbox-profile`

#### Scenario: Profile label wins
- **WHEN** run 1 of `DF-1` is provisioned with sandbox profile `light` and its other labels contain `dark-factory.io/sandbox-profile: large`
- **THEN** pod `run-df-1-1` has label `dark-factory.io/sandbox-profile: light`

## MODIFIED Requirements

### Requirement: Sandbox runtime class
Sandbox pods SHALL use the runtime class of the run's sandbox profile when it sets one, otherwise the configured `sandbox.runtimeClassName`. When neither is configured (unset or empty), they SHALL have no `runtimeClassName` and run with the cluster's default runtime.

#### Scenario: Runtime class configured
- **WHEN** run 1 of `DF-1` is provisioned with runtime class `kata` configured
- **THEN** its pod has runtime class `kata`

#### Scenario: No runtime class configured
- **WHEN** run 1 of `DF-1` is provisioned and no runtime class is configured (unset or empty)
- **THEN** its pod has no `runtimeClassName` and runs with the cluster's default runtime

#### Scenario: Runtime class of a profile
- **WHEN** `sandbox.runtimeClassName` is `kata` and run 1 of `DF-1` is provisioned with profile `light`, which sets `runtimeClassName: gvisor`
- **THEN** its pod has runtime class `gvisor`

### Requirement: Sandbox node selector
Sandbox pods SHALL be submitted with, as their `nodeSelector`, the node selector of the run's sandbox profile when it sets one, otherwise the configured `sandbox.nodeSelector` labels. When the result is empty, sandbox pods SHALL be submitted without a `nodeSelector`; admission (for example a RuntimeClass's `scheduling`) may add one.

#### Scenario: Node selector configured
- **WHEN** run 1 of `DF-1` is provisioned with `sandbox.nodeSelector` `{dark-factory.io/pool: sandbox}`
- **THEN** pod `run-df-1-1` has `nodeSelector` `{dark-factory.io/pool: sandbox}`

#### Scenario: No node selector configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.nodeSelector` is unset or empty
- **THEN** pod `run-df-1-1` has no `nodeSelector`

#### Scenario: No matching node
- **WHEN** no node carries the configured labels
- **THEN** the pod stays `Pending` and the run ends `connect_timeout` after `runs.connectTimeoutSeconds`

#### Scenario: Node selector of a profile
- **WHEN** `sandbox.nodeSelector` is `{dark-factory.io/pool: sandbox}` and run 1 of `DF-1` is provisioned with profile `light`, which sets `nodeSelector: {kubernetes.io/arch: arm64}`
- **THEN** pod `run-df-1-1` has `nodeSelector` `{kubernetes.io/arch: arm64}`

### Requirement: Sandbox tolerations
Sandbox pods SHALL carry the tolerations (key, operator, value, effect, toleration seconds) of the run's sandbox profile when it sets them, otherwise the configured `sandbox.tolerations`, in the configured order. When the result is empty, sandbox pods SHALL have no `tolerations` beyond those Kubernetes adds itself.

#### Scenario: Toleration configured
- **WHEN** run 1 of `DF-1` is provisioned with `sandbox.tolerations` `[{key: dark-factory.io/sandbox, operator: Exists, effect: NoSchedule}]`
- **THEN** pod `run-df-1-1` tolerates the taint `dark-factory.io/sandbox:NoSchedule`

#### Scenario: No tolerations configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.tolerations` is unset or empty
- **THEN** pod `run-df-1-1` has no `tolerations` from Dark Factory

#### Scenario: Tolerations of a profile
- **WHEN** `sandbox.tolerations` tolerates `dark-factory.io/sandbox:NoSchedule` and run 1 of `DF-1` is provisioned with profile `light`, which sets `tolerations: [{key: example.org/small, operator: Exists, effect: NoSchedule}]`
- **THEN** pod `run-df-1-1` tolerates `example.org/small:NoSchedule` and has no toleration for `dark-factory.io/sandbox` from Dark Factory

### Requirement: Sandbox affinity
Sandbox pods SHALL carry as their `affinity`, unchanged, the affinity of the run's sandbox profile when it sets one, otherwise the configured `sandbox.affinity` (node affinity, pod affinity, pod anti-affinity). When the result is empty, sandbox pods SHALL have no `affinity`. Affinity applies in addition to the node selector and the tolerations.

#### Scenario: Soft spread over nodes
- **WHEN** run 1 of `DF-1` is provisioned with a `sandbox.affinity` that has a preferred pod anti-affinity with weight 100, topology key `kubernetes.io/hostname` and label selector `dark-factory.io/instance: homelab`
- **THEN** pod `run-df-1-1` has exactly that `affinity`

#### Scenario: Spread falls back on a single node
- **WHEN** that soft spread is configured, the cluster has one node and two runs are active
- **THEN** both sandbox pods run on that node

#### Scenario: No affinity configured
- **WHEN** run 1 of `DF-1` is provisioned and `sandbox.affinity` is unset or empty
- **THEN** pod `run-df-1-1` has no `affinity`

#### Scenario: Affinity of a profile
- **WHEN** `sandbox.affinity` is the soft spread above and run 1 of `DF-1` is provisioned with profile `light`, which sets a required node affinity on `kubernetes.io/arch In [arm64]`
- **THEN** pod `run-df-1-1` has exactly the profile's `affinity` and no pod anti-affinity

### Requirement: Sandbox resources
The agent container SHALL have exactly the `requests` and `limits` of the run's sandbox profile when it sets `resources`, otherwise those of `sandbox.resources`. The control plane SHALL add no defaults of its own: a missing or empty map gives the container no entries of that kind, so a LimitRange of the namespace applies.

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

#### Scenario: Resources of a profile
- **WHEN** `sandbox.resources` limits memory to `4Gi` and run 1 of `DF-1` is provisioned with profile `large`, which sets `resources: {requests: {cpu: "2", memory: 8Gi}, limits: {cpu: "8", memory: 16Gi}}`
- **THEN** the agent container requests `cpu: 2` and `memory: 8Gi` and is limited to `cpu: 8` and `memory: 16Gi`
