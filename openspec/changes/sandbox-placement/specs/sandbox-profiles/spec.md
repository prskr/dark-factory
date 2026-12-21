## ADDED Requirements

### Requirement: Sandbox profiles in the instance configuration
The control plane SHALL read optional sandbox profiles from `sandbox.profiles`, a map from profile name to profile. A profile MAY set `nodeSelector`, `tolerations`, `affinity`, `runtimeClassName`, `resources` and `landlock`, with the same shape as the `sandbox.*` key of that name, and `description` and `tags` for display. Without `sandbox.profiles` every sandbox SHALL run as it does without this setting.

#### Scenario: Instance without profiles
- **WHEN** the instance configuration has no `sandbox.profiles` and run 1 of `DF-1` is provisioned
- **THEN** pod `run-df-1-1` has the node selector, tolerations, affinity, runtime class, resources and Landlock mode of `sandbox.*`, and no label `dark-factory.io/sandbox-profile`

#### Scenario: Freely chosen labels and runtime class
- **WHEN** `sandbox.profiles.light` sets `nodeSelector: {example.org/node-class: small, kubernetes.io/arch: arm64}` and `runtimeClassName: gvisor`
- **THEN** the control plane starts and offers `light` as a sandbox profile

### Requirement: Profiles only from the instance configuration
Sandbox profiles SHALL be created, changed and removed only through the instance configuration. No page, form endpoint, factory tool or MCP endpoint SHALL create, change or delete a profile. A profile name SHALL be stored on a project or persona only through the project and persona forms of the web UI.

#### Scenario: No profile editor
- **WHEN** a user with the `admin` role opens the settings area
- **THEN** no page or form offers to create, edit or delete a sandbox profile

#### Scenario: Profile fields in a form submission ignored
- **WHEN** the project form of `DF` is submitted with sandbox profile `light` and additional fields `nodeSelector` and `runtimeClassName`
- **THEN** only the profile name `light` is stored, and the configured profile `light` is unchanged

#### Scenario: No tool sets a profile
- **WHEN** an agent lists its factory tools and the tools of the factory MCP server
- **THEN** no tool takes a sandbox profile or changes the sandbox profile of a project or persona

### Requirement: Valid sandbox profiles
The control plane SHALL refuse to start when a profile name is not a DNS label (lowercase alphanumerics and `-`, 1 to 63 characters, alphanumeric at both ends), a profile has a field it does not know, a field fails the check of the `sandbox.*` key of that name, `runtimeClassName` is empty, `description` has more than 300 characters, or a tag is blank or longer than 63 characters. The error SHALL name `sandbox.profiles.<name>` and the field.

#### Scenario: Invalid profile name
- **WHEN** the instance configuration has a profile named `Large_Pool`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles` and `Large_Pool`

#### Scenario: Misspelled profile field
- **WHEN** profile `light` sets `nodeSelectors`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles.light` and `nodeSelectors`

#### Scenario: Invalid label in a profile
- **WHEN** profile `light` sets `nodeSelector: {pool: "small nodes"}`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles.light.nodeSelector` and `pool`

#### Scenario: Invalid toleration in a profile
- **WHEN** a toleration of profile `light` has operator `Exists` and value `true`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles.light.tolerations`

#### Scenario: Invalid affinity in a profile
- **WHEN** profile `light` sets `affinity.podAntiAffinity.preferredDuringScheduling`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles.light.affinity`

#### Scenario: Invalid quantity in a profile
- **WHEN** profile `large` sets `resources.limits.memory: 16 GB`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles.large.resources.limits` and `memory`

#### Scenario: Invalid Landlock mode in a profile
- **WHEN** profile `light` sets `landlock: best-effort`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles.light.landlock`

#### Scenario: Empty runtime class in a profile
- **WHEN** profile `light` sets `runtimeClassName: ""`
- **THEN** the control plane exits at startup with an error naming `sandbox.profiles.light.runtimeClassName` that says a profile inherits the runtime class by leaving the field out and cannot clear it

### Requirement: Profile fields replace base fields
For a run with a sandbox profile, each of `nodeSelector`, `tolerations`, `affinity`, `runtimeClassName`, `resources` and `landlock` that the profile sets SHALL replace the `sandbox.*` key of that name as a whole; a field the profile leaves out SHALL come from `sandbox.*`. An empty map or list set in a profile SHALL clear the base value. These rules describe the pod the control plane submits; admission (for example the `scheduling` of a RuntimeClass) may add to it.

#### Scenario: Unset fields inherited
- **WHEN** `sandbox.runtimeClassName` is `gvisor`, `sandbox.tolerations` tolerates `example.org/sandbox:NoSchedule`, and profile `light` sets only `nodeSelector: {kubernetes.io/arch: arm64}`
- **THEN** a pod with profile `light` has runtime class `gvisor`, tolerates `example.org/sandbox:NoSchedule` and has `nodeSelector` `{kubernetes.io/arch: arm64}`

#### Scenario: Node selector replaced, not merged
- **WHEN** `sandbox.nodeSelector` is `{example.org/pool: large, example.org/zone: a}` and profile `light` sets `nodeSelector: {example.org/pool: small, kubernetes.io/arch: arm64}`
- **THEN** a pod with profile `light` has exactly `nodeSelector` `{example.org/pool: small, kubernetes.io/arch: arm64}`, without `example.org/zone`

#### Scenario: Resources replaced as a whole
- **WHEN** `sandbox.resources` has requests `{cpu: 250m, memory: 512Mi}` and limits `{cpu: "2", memory: 4Gi}`, and profile `light` sets `resources: {requests: {cpu: 100m, memory: 256Mi}, limits: {memory: 1Gi}}`
- **THEN** the agent container of a pod with profile `light` requests `cpu: 100m` and `memory: 256Mi`, is limited to `memory: 1Gi` and has no CPU limit

#### Scenario: Base values cleared
- **WHEN** `sandbox.affinity` is a soft pod anti-affinity, `sandbox.tolerations` tolerates `example.org/sandbox:NoSchedule`, `sandbox.resources` sets requests and limits, and profile `open` sets `affinity: {}`, `tolerations: []` and `resources: {}`
- **THEN** a pod with profile `open` has no `affinity`, no toleration from Dark Factory and no resources on the agent container

#### Scenario: Landlock disabled for one profile
- **WHEN** `sandbox.landlock` is `enforce` and profile `gvisor` sets `landlock: disabled`
- **THEN** a pod with profile `gvisor` gets `DF_LANDLOCK=disabled` and its system prompt has no list of writable directories, and a pod without a profile gets `DF_LANDLOCK=enforce` and the list

#### Scenario: Landlock enforced for one profile
- **WHEN** `sandbox.landlock` is `disabled` and profile `strict` sets `landlock: enforce`
- **THEN** a pod with profile `strict` gets `DF_LANDLOCK=enforce` and its system prompt names the writable directories

### Requirement: Sandbox profile of a run
A run's sandbox profile SHALL be its task persona's sandbox profile, otherwise its project's, otherwise none, for every run kind (task, read-only subtask, chat). It SHALL be resolved when the run is created and kept for the whole run. A changed selection SHALL NOT change a created run; a sandbox provisioned again for the run SHALL use the current definition of the run's profile.

#### Scenario: Persona wins over project
- **WHEN** project `DF` selects `large`, persona `reviewer` selects `light`, and a run of task `DF-7` of persona `reviewer` is provisioned
- **THEN** pod `run-df-7-1` is placed and sized by profile `light` and has label `dark-factory.io/sandbox-profile: light`

#### Scenario: Project profile when the persona has none
- **WHEN** project `DF` selects `large`, persona `linus` selects none, and a run of task `DF-8` of persona `linus` is provisioned
- **THEN** the pod is placed and sized by profile `large`

#### Scenario: Instance default
- **WHEN** neither project `DF` nor persona `linus` selects a profile
- **THEN** the pod is placed and sized by `sandbox.*` and has no label `dark-factory.io/sandbox-profile`

#### Scenario: Chat run with a persona profile
- **WHEN** persona `researcher` selects `light` and a run of chat `DF-12-CHAT` of `researcher` is provisioned
- **THEN** the pod is placed and sized by profile `light`

#### Scenario: Read-only subtask with a persona profile
- **WHEN** persona `reviewer` selects `light` and a run of read-only subtask `DF-21` of `reviewer` in project `DF`, which selects `large`, is provisioned
- **THEN** the pod is placed and sized by profile `light`

#### Scenario: Agent-created task uses its persona's profile
- **WHEN** an agent of a run of `DF-7` (project `DF` selects `large`) creates a task for persona `researcher`, which selects `light`, and that task starts
- **THEN** its pod is placed and sized by profile `light`, not by the profile of the creating run

#### Scenario: Selection changed during a run
- **WHEN** run 2 of `DF-8` is running with profile `large` and a board member sets project `DF` to `light`
- **THEN** pod `run-df-8-2` keeps its placement and size, and the next run of `DF-8` uses `light`

#### Scenario: Selection changed before provisioning
- **WHEN** run 3 of `DF-8` was created with profile `large` and a board member sets project `DF` to `light` before the run's sandbox is provisioned
- **THEN** the pod of run 3 is placed and sized by `large`

### Requirement: Sandbox profile not configured
A stored profile name that `sandbox.profiles` does not define SHALL count as not configured. At startup the control plane SHALL log one warning listing the projects and personas that store such a name; it SHALL still start. A task whose run would get such a profile SHALL NOT fall back to another profile or to `sandbox.*`.

#### Scenario: Profile removed from the configuration
- **WHEN** the operator removes profile `large` while project `DF` selects it, and the control plane restarts
- **THEN** the startup log warns naming project `DF` and profile `large`, and no run of a `DF` task whose persona selects no profile starts

#### Scenario: Renamed profile
- **WHEN** the operator renames profile `large` to `big` while persona `linus` selects `large`
- **THEN** `linus` counts as selecting a profile that is not configured, the same as a removed one

#### Scenario: Persona profile still configured
- **WHEN** project `DF` selects the removed profile `large` and persona `reviewer` selects the configured profile `light`
- **THEN** runs of `DF` tasks of `reviewer` start with profile `light`
