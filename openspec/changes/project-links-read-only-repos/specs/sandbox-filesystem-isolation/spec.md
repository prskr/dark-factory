# Spec Delta

## MODIFIED Requirements

### Requirement: Harness filesystem access
The domain SHALL grant read and execute on every top-level directory that is not a symlink and that the runtime user can open, except those containing the data directory and the run directory; full access on the workspace, read-only repositories and home directories of the layout (default `/data/repo`, `/data/repos`, `/data/home`), `/tmp`, `/dev` and the shared directory when mounted (`/var/factory/shared`); read on the runtime's copy of the CA certificate; and no other filesystem access.

#### Scenario: Toolchain under a top-level directory
- **WHEN** the harness runs `/usr/bin/git --version`
- **THEN** the command succeeds

#### Scenario: Shared directory writable
- **WHEN** the run's pod mounts the shared directory at `/var/factory/shared` and the harness writes `/var/factory/shared/fixture.csv`
- **THEN** the write succeeds

#### Scenario: No shared directory
- **WHEN** the run has no sidecar with the shared directory on and the project image's `/var/factory/shared` is writable for user 1000
- **THEN** a write of the harness to `/var/factory/shared/x` fails

#### Scenario: Checkout in a read-only repository
- **WHEN** the harness runs `git checkout release-1` in `/data/repos/WEB` under an enforced domain
- **THEN** the command succeeds

## ADDED Requirements

### Requirement: Agent is told about read-only repositories
When a run has read-only repositories, the "Sandbox" section of its system prompt SHALL list each one with its path, the linked project's name and base branch, and state, whatever `sandbox.landlock` is: the clones are read-only (every push is rejected), they are reset to the base branch at every run start, fetching and checking out other branches is allowed, and a missing directory means its clone failed in this run. Without read-only repositories this part SHALL be absent.

#### Scenario: Prompt lists a linked repository
- **WHEN** a run of `DF-7` starts and `DF` links `WEB` ("Website", base branch `main`)
- **THEN** the system prompt names `/data/repos/WEB`, "Website" and `main`, says that pushes are rejected and that the clone is reset at the next run start

#### Scenario: Landlock disabled
- **WHEN** a run with a read-only repository starts on an instance with `sandbox.landlock: disabled`
- **THEN** the system prompt still lists the read-only repository

#### Scenario: No links
- **WHEN** a run of a project without links starts
- **THEN** the system prompt does not mention `/data/repos`
