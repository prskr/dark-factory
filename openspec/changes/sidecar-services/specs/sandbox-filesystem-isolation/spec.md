## MODIFIED Requirements

### Requirement: Harness filesystem access
The domain SHALL grant read and execute on every top-level directory that is not a symlink and that the runtime user can open, except those containing the data directory and the run directory; full access on the workspace and home directories of the layout (default `/data/repo`, `/data/home`), `/tmp`, `/dev` and, only when the pod mounts the sidecars' shared directory there, `/var/factory/shared`; read on the runtime-maintained copy of the CA certificate; and no other filesystem access.

#### Scenario: Toolchain under a top-level directory
- **WHEN** the harness runs `/usr/bin/git --version`
- **THEN** the command succeeds

#### Scenario: Shared directory writable
- **WHEN** the run's pod mounts the shared directory at `/var/factory/shared` and the harness writes `/var/factory/shared/fixture.csv`
- **THEN** the write succeeds

#### Scenario: No shared directory
- **WHEN** the run has no sidecar with the shared directory on and the project image's `/var/factory/shared` is writable for user 1000
- **THEN** a write of the harness to `/var/factory/shared/x` fails

### Requirement: Agent is told about the sandbox
With `sandbox.landlock: enforce`, the system prompt of every run SHALL contain the fixed "Sandbox" section naming the writable directories (`/data/repo`, `/data/home`, `/tmp`, and `/var/factory/shared` when the run has a sidecar with the shared directory on) and stating that other paths are read-only or inaccessible on purpose. With `disabled`, this part SHALL be absent.

#### Scenario: Enforced
- **WHEN** a run starts on an instance with `sandbox.landlock: enforce`
- **THEN** the system prompt names `/data/repo`, `/data/home` and `/tmp` as writable

#### Scenario: Enforced with a shared directory
- **WHEN** a run with sidecar `playwright` (shared directory on) starts on an instance with `sandbox.landlock: enforce`
- **THEN** the system prompt also names `/var/factory/shared` as writable
