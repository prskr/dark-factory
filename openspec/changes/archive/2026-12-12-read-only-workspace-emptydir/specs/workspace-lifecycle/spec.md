# Spec Delta

## MODIFIED Requirements

### Requirement: Read-only workspace
For a read-only workspace the runtime SHALL clone if needed, fetch the base branch, check out `origin/<base>` detached and reset the working tree to it, removing untracked files. It SHALL NOT restore or push WIP snapshots and SHALL NOT push any branch, during or after the run. The data volume of a read-only workspace is empty at the start of every run in a new pod, so such a run always clones.

#### Scenario: Prepare a chat workspace
- **WHEN** a run of `DF-12-CHAT` prepares an empty data volume
- **THEN** `/data/repo` is a blobless clone with `origin/main` checked out detached

#### Scenario: Commit in a chat
- **WHEN** the agent of `DF-12-CHAT` commits and the turn ends
- **THEN** the runtime pushes nothing

### Requirement: Finalize
At the end of every run, including cancelled and failed ones where possible, the runtime SHALL stop the harness (graceful, then kill after a timeout), rewrite `.git/config`, re-apply the hidden paths as sparse patterns, push the task branch unless the workspace was found diverged when the run prepared it, write a WIP snapshot without touching the agent's index, HEAD or branches, and send `RunReport` with outcome, branch SHAs, push state, divergence, workspace size and harness session id.

#### Scenario: Uncommitted work
- **WHEN** the run ends with modified, uncommitted files
- **THEN** a commit containing them is force-pushed to `factory/wip/DF-1`, and `git status` in the workspace is unchanged

#### Scenario: Clean worktree
- **WHEN** the run ends with no uncommitted changes
- **THEN** the remote WIP branch is deleted if it exists and a `PushReport` with `DELETED` is sent

#### Scenario: Diverged workspace at finalize
- **WHEN** the workspace was found diverged when the run prepared it and the run ends with uncommitted files
- **THEN** the task branch is not pushed and the WIP snapshot is force-pushed to `factory/wip/DF-1`

## ADDED Requirements

### Requirement: No task-branch push for a diverged workspace
A workspace found diverged when the run prepared it SHALL NOT be pushed to the task branch during the run, neither after a turn nor at finalize. The divergence is reported once at prepare.

#### Scenario: Diverged workspace
- **WHEN** the workspace was found diverged when the run prepared it, and a turn ends with a new commit
- **THEN** nothing is pushed and no `PushReport` for the task branch is sent
