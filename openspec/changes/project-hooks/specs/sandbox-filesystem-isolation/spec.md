## MODIFIED Requirements

### Requirement: Harness filesystem access
The domain SHALL grant read and execute on every top-level directory that is not a symlink and that the runtime user can open, except those containing the data directory and the run directory; full access on the workspace and home directories of the layout (default `/data/repo`, `/data/home`), `/tmp`, `/dev` and, when mounted, `/var/factory/shared`; read on the runtime's copy of the CA certificate; read and execute on the run's `commit-hooks` directory; and no other filesystem access.

#### Scenario: Toolchain under a top-level directory
- **WHEN** the harness runs `/usr/bin/git --version`
- **THEN** the command succeeds

#### Scenario: Shared directory writable
- **WHEN** the run's pod mounts the shared directory at `/var/factory/shared` and the harness writes `/var/factory/shared/fixture.csv`
- **THEN** the write succeeds

#### Scenario: No shared directory
- **WHEN** the run has no sidecar with the shared directory on and the project image's `/var/factory/shared` is writable for user 1000
- **THEN** a write of the harness to `/var/factory/shared/x` fails

#### Scenario: Commit hook directory
- **WHEN** the run has commit hooks and the harness runs `git commit`
- **THEN** Git executes the generated hook, and writing into the hook directory fails with `Permission denied`
