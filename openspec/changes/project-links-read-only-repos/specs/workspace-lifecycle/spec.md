# Spec Delta

## ADDED Requirements

### Requirement: Read-only repositories prepared at every run start
After the workspace is prepared and before the harness starts, the runtime SHALL prepare each read-only repository of the assignment at `/data/repos/<PROJECT-KEY>` as a read-only workspace: clone blobless if needed, fetch, check out `origin/<base>` detached, reset the work tree to it and remove untracked and ignored files. Pushes from these clones are rejected by the Git proxy (`git-proxy`, "Linked repositories can't be pushed").

#### Scenario: First run
- **WHEN** run 1 of `DF-7` starts with a read-only repository `WEB` (base branch `main`)
- **THEN** `/data/repos/WEB` is a blobless clone with `origin/main` checked out detached before the harness starts

#### Scenario: Local changes are discarded
- **WHEN** the agent of `DF-7` checked out `release-1` and changed files in `/data/repos/WEB`, and run 2 starts on the same volume
- **THEN** `/data/repos/WEB` is at `origin/main` detached with no local changes and no untracked files

#### Scenario: No read-only repositories
- **WHEN** run 1 of a task of a project without links starts
- **THEN** `/data/repos` exists and is empty

### Requirement: A failed read-only repository is skipped
A read-only repository whose clone, fetch, checkout, reset, clean, Git configuration rewrite or hidden-path enforcement fails SHALL NOT fail the run. The runtime SHALL remove its directory, emit the warning notice `workspace.read_only_repo_skipped` naming the project key and the error, and continue with the next repository and the run.

#### Scenario: Unreachable linked repository
- **WHEN** run R of `DF-7` starts and the upstream of the linked `WEB` answers 404
- **THEN** the harness starts, `/data/repos/WEB` does not exist, and the transcript shows a `workspace.read_only_repo_skipped` notice naming `WEB`

#### Scenario: Fetch fails for an existing clone
- **WHEN** `/data/repos/WEB` exists from run 1 and the fetch in run 2 fails
- **THEN** `/data/repos/WEB` does not exist in run 2 and run 2 continues

#### Scenario: Hidden-path enforcement fails
- **WHEN** the clone of `WEB` succeeds and removing its hidden paths fails
- **THEN** `/data/repos/WEB` does not exist, the `workspace.read_only_repo_skipped` notice names `WEB`, and the run continues

### Requirement: Stale read-only repositories are removed
At every run start the runtime SHALL remove each entry below `/data/repos` that is not a read-only repository of the assignment. A symlink SHALL be removed as a link; its target SHALL stay unchanged.

#### Scenario: Link removed between runs
- **WHEN** run 1 of `DF-7` had `/data/repos/WEB`, the link to `WEB` is removed, and run 2 starts on the same volume
- **THEN** `/data/repos/WEB` does not exist in run 2

### Requirement: Runtime follows no symlink below the read-only repositories
Before it touches `/data/repos`, the runtime SHALL check that `/data/repos` is a real directory with no symlink in its path; otherwise the run SHALL fail, as for the other writable roots, without any change to the symlink's target. An entry `/data/repos/<KEY>` that is not a real directory SHALL be removed as a link, and the repository SHALL be cloned fresh.

#### Scenario: Symlinked clone directory
- **WHEN** the agent of `DF-7` replaced `/data/repos/WEB` with a symlink to `/data/repo`, and run 2 starts
- **THEN** `/data/repo` keeps its branch, commits and uncommitted files, its `origin` is unchanged, and `/data/repos/WEB` is a fresh clone of `WEB`

#### Scenario: Symlinked repos directory
- **WHEN** `/data/repos` is a symlink to `/data/runtime` when a run starts
- **THEN** the run fails with an error naming `/data/repos`, and the entries of `/data/runtime` are unchanged

### Requirement: Invalid read-only repository key
The runtime SHALL skip, with the notice `workspace.read_only_repo_skipped`, a read-only repository whose key is not a valid project key (`^[A-Z][A-Z0-9]{1,9}$`), and SHALL NOT create any path from it.

#### Scenario: Key with a path separator
- **WHEN** an assignment lists a read-only repository with key `../home`
- **THEN** the runtime creates nothing outside `/data/repos`, emits the notice and continues the run
