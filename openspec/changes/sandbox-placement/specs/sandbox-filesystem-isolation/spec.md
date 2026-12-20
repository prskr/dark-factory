## MODIFIED Requirements

### Requirement: Instance-wide opt-out
The runtime SHALL read `DF_LANDLOCK` (`enforce` or `disabled`, default `enforce`); any other value SHALL make the runtime exit at startup with an error naming the variable. With `disabled`, the runtime SHALL start the harness without a Landlock domain and log a warning at every run start. The control plane SHALL set `DF_LANDLOCK` on every sandbox pod from the `landlock` of the run's sandbox profile when it sets one, otherwise from the instance config `sandbox.landlock`.

#### Scenario: Opt-out
- **WHEN** the instance config sets `sandbox.landlock: disabled` and the run's sandbox profile sets no `landlock`
- **THEN** sandbox pods get `DF_LANDLOCK=disabled`, the harness can read `tls.key`, and the runtime log has a warning for each run

#### Scenario: Invalid value
- **WHEN** the runtime starts with `DF_LANDLOCK=off`
- **THEN** it exits non-zero with an error naming `DF_LANDLOCK`

#### Scenario: Opt-out of one profile
- **WHEN** the instance config sets `sandbox.landlock: enforce` and run 1 of `DF-1` has sandbox profile `gvisor` with `landlock: disabled`
- **THEN** pod `run-df-1-1` gets `DF_LANDLOCK=disabled`, and pods of runs without a profile get `DF_LANDLOCK=enforce`

### Requirement: Agent is told about the sandbox
With Landlock enforced for the run (the mode its pod was created with: its sandbox profile's `landlock`, otherwise `sandbox.landlock`), the system prompt of the run SHALL contain the fixed "Sandbox" section naming the writable directories (`/data/repo`, `/data/home`, `/tmp`) and stating that other paths are read-only or inaccessible on purpose. With `disabled`, this part SHALL be absent.

#### Scenario: Enforced
- **WHEN** a run without a sandbox profile that sets `landlock` starts on an instance with `sandbox.landlock: enforce`
- **THEN** the system prompt names `/data/repo`, `/data/home` and `/tmp` as writable

#### Scenario: Assign on a replica with another configuration
- **WHEN** the pod of a run was created with `DF_LANDLOCK=disabled` from profile `gvisor`, and the run's Assign is built by a replica whose configuration has no profile `gvisor` and `sandbox.landlock: enforce`
- **THEN** the system prompt does not name the writable directories

#### Scenario: Pod already created by another replica
- **WHEN** a replica provisions a run whose pod another replica already created with `DF_LANDLOCK=disabled`, and its own configuration gives `enforce`
- **THEN** the existing pod is kept, the run's stored mode stays `disabled`, and the system prompt does not name the writable directories

#### Scenario: Disabled by the run's profile
- **WHEN** a run with sandbox profile `gvisor` (`landlock: disabled`) starts on an instance with `sandbox.landlock: enforce`
- **THEN** the system prompt does not name the writable directories

#### Scenario: Enforced by the run's profile
- **WHEN** a run with sandbox profile `strict` (`landlock: enforce`) starts on an instance with `sandbox.landlock: disabled`
- **THEN** the system prompt names `/data/repo`, `/data/home` and `/tmp` as writable
