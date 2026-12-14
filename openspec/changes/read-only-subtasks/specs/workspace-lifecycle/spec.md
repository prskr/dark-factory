# Spec Delta

## ADDED Requirements

### Requirement: Read-only subtask checkout
A run of a task of kind `task` with a read-only workspace SHALL check out, detached and fetched at the start of the run, the current head of its base task's branch, unless the base task is Done through a merged pull request; then the base task's effective base branch. The clone SHALL NOT be shallow: the commit history of both branches SHALL be local, and missing file contents SHALL be fetched on demand, so `git diff <base>...HEAD`, `git merge-base`, `git log` and `git blame` work.

#### Scenario: First run
- **WHEN** the first run of read-only subtask `DF-21` (base task `DF-20`, project base `main`) prepares its workspace
- **THEN** `HEAD` is the head of `origin/factory/task/DF-20`, detached, and `git merge-base HEAD origin/main` succeeds

#### Scenario: New run after new commits
- **WHEN** `DF-20` pushed two commits after `DF-21`'s previous run, and a message starts a new run of `DF-21`
- **THEN** the new run's `HEAD` is the new head of `factory/task/DF-20`

#### Scenario: Base task marked Done without a merge
- **WHEN** a board member marked `DF-20` Done while its PR is still open, and a message starts a new run of `DF-21`
- **THEN** the run checks out the head of `origin/factory/task/DF-20`, not `main`

#### Scenario: Base task merged
- **WHEN** the PR of `DF-20` was merged into `main`, and a message starts a new run of `DF-21`
- **THEN** the run checks out the head of `origin/main`

#### Scenario: Base task on an existing branch
- **WHEN** a read-only subtask's base task holds `renovate/serde-1.x` with PR #40 into `main`
- **THEN** the run checks out `origin/renovate/serde-1.x` and compares against `main`

### Requirement: Checked-out commit recorded
After preparing the checkout of a read-only subtask, the runtime SHALL write one info notice with code `workspace.read_only_checkout` to the transcript, naming the checked-out branch, the full SHA of the checked-out commit, the branch it is compared against, their merge base when one exists and the number of commits ahead. Chat runs SHALL NOT write it.

#### Scenario: Notice per run
- **WHEN** a run of `DF-21` checks out `factory/task/DF-20` at `3f2a9c1e…`, 3 commits ahead of `main`
- **THEN** the transcript of that run has one `workspace.read_only_checkout` notice naming `factory/task/DF-20`, `3f2a9c1e…`, `main`, the merge-base SHA and 3 commits ahead

#### Scenario: Empty checkout
- **WHEN** the branch of `DF-20` was re-created from `main` before a run of `DF-21`
- **THEN** the notice says 0 commits ahead

#### Scenario: Chat
- **WHEN** a run of `DF-12-CHAT` prepares its workspace
- **THEN** no `workspace.read_only_checkout` notice is written
