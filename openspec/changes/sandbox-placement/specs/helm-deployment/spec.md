## ADDED Requirements

### Requirement: Sandbox profile values
The chart SHALL offer `sandbox.profiles` (map of profile name to profile, default `{}`) and render every profile under `sandbox.profiles` of the instance configuration, with only the fields the profile sets and every quantity as a string. The values schema SHALL reject a name that is not a DNS label, an unknown profile field, an empty `runtimeClassName`, a `landlock` other than `enforce` or `disabled`, and any field value the schema of the `sandbox.*` key of that name rejects.

#### Scenario: Default
- **WHEN** the chart is rendered with default values
- **THEN** the instance configuration has no sandbox profile

#### Scenario: Profile rendered
- **WHEN** the chart is rendered with `sandbox.profiles.light` setting `description: "Small arm64 nodes"`, `tags: [arm64]`, `nodeSelector: {kubernetes.io/arch: arm64}`, `runtimeClassName: gvisor`, `landlock: disabled` and `resources` with requests `{cpu: 100m, memory: 256Mi}` and limits `{cpu: 1, memory: 1Gi}` (`cpu: 1` a number)
- **THEN** the instance configuration has `sandbox.profiles.light` with exactly these fields and `resources.limits.cpu: "1"` (a string), and no `tolerations` or `affinity` in it

#### Scenario: Empty map kept
- **WHEN** the chart is rendered with `sandbox.profiles.light.nodeSelector: {}`
- **THEN** the instance configuration has `sandbox.profiles.light.nodeSelector: {}`, so the profile clears the base node selector

#### Scenario: Invalid profile name rejected
- **WHEN** the chart is rendered with a profile named `Large_Pool`
- **THEN** rendering fails schema validation

#### Scenario: Unknown profile field rejected
- **WHEN** the chart is rendered with `sandbox.profiles.light.nodeSelectors`
- **THEN** rendering fails schema validation

#### Scenario: Empty runtime class rejected
- **WHEN** the chart is rendered with `sandbox.profiles.light.runtimeClassName: ""`
- **THEN** rendering fails schema validation

#### Scenario: Invalid Landlock mode rejected
- **WHEN** the chart is rendered with `sandbox.profiles.light.landlock: best-effort`
- **THEN** rendering fails schema validation

## MODIFIED Requirements

### Requirement: Sandbox resources fit the quota
When the chart renders the sandbox namespace (`sandboxNamespace.create: true`) the render SHALL fail unless `sandbox.resources`, and the `resources` of every sandbox profile that sets them, set requests and limits for both `cpu` and `memory`, with a message naming the missing keys and the `ResourceQuota`.

#### Scenario: Memory limit removed
- **WHEN** the chart is rendered with `sandboxNamespace.create: true` and `sandbox.resources.limits.memory: null`
- **THEN** rendering fails with a message naming `sandbox.resources.limits.memory`

#### Scenario: Defaults pass
- **WHEN** the chart is rendered with `sandboxNamespace.create: true` and default values
- **THEN** rendering succeeds

#### Scenario: Existing namespace
- **WHEN** the chart is rendered with `sandboxNamespace.create: false` and `sandbox.resources: {requests: null, limits: null}`
- **THEN** rendering succeeds

#### Scenario: Profile without a CPU limit
- **WHEN** the chart is rendered with `sandboxNamespace.create: true` and `sandbox.profiles.light.resources` with requests `{cpu: 100m, memory: 256Mi}` and limits `{memory: 1Gi}`
- **THEN** rendering fails with a message naming `sandbox.profiles.light.resources.limits.cpu`

#### Scenario: Profile without resources
- **WHEN** the chart is rendered with `sandboxNamespace.create: true`, default `sandbox.resources` and `sandbox.profiles.light` setting only `nodeSelector`
- **THEN** rendering succeeds, because `light` inherits `sandbox.resources`
