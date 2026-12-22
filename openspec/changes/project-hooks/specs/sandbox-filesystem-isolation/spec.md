## MODIFIED Requirements

### Requirement: Harness filesystem access
The domain SHALL grant read and execute on every top-level directory that is not a symlink and that the runtime user can open, except those containing the data directory and the run directory; full access on the workspace and home directories of the layout (default `/data/repo`, `/data/home`), `/tmp` and `/dev`; read on the runtime-maintained copy of the CA certificate; read and execute on the run's commit hook directory (`commit-hooks`); and no other filesystem access.

#### Scenario: Toolchain under a top-level directory
- **WHEN** the harness runs `/usr/bin/git --version`
- **THEN** the command succeeds

#### Scenario: Commit hook directory
- **WHEN** the run has commit hooks and the harness runs `git commit`
- **THEN** Git executes the generated hook, and writing into the hook directory fails with `Permission denied`
