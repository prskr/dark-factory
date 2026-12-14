# Spec Delta

## ADDED Requirements

### Requirement: Read-only repositories are hardened like the workspace
Before every Git command in a read-only repository of the run, the runtime SHALL apply the runtime-owned `.git/config`, signing keys and sparse checkout of the workspace to it, with the repository's own proxy URL and hidden paths from `Assign.workspace.read_only_repos`, and SHALL run its Git commands there as hardened Git invocations.

#### Scenario: Planted configuration in a linked clone
- **WHEN** the agent added `core.fsmonitor`, an `include.path`, `url.*.insteadOf` and a `filter.x.smudge` program to `/data/repos/WEB/.git/config`, and the next run starts
- **THEN** none of them exist after prepare, the remote URL equals the read-only repository's URL from `Assign`, and none of the planted programs ran

#### Scenario: Planted hook in a linked clone
- **WHEN** `/data/repos/WEB/.git/hooks/post-checkout` is an executable that writes a marker file, and the next run starts
- **THEN** the checkout of the runtime does not run it and no marker file exists
