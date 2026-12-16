# workspace-lifecycle Specification

## Purpose

Keeps a task's work durable in Git: preparing the workspace on the task volume, pushing the task branch whenever a turn produced commits, and snapshotting uncommitted work at the end of a run (`design/agent-run.md` §6.2, §6.5, ADR-0009).

## Requirements

### Requirement: Fresh workspace
If `/data/repo/.git` doesn't exist, the runtime SHALL make a blobless clone of `Assign.workspace.repo_url`, write its own `.git/config`, apply the hidden paths of `Assign.workspace` as sparse patterns, check out the task branch from `origin/<task branch>` if it exists or else from `origin/<base>`, and restore files from the WIP branch if it exists, except files under hidden paths.

#### Scenario: First run
- **WHEN** run 1 of `DF-1` prepares an empty volume
- **THEN** `/data/repo` is on branch `factory/task/DF-1` at `origin/main`, cloned with `--filter=blob:none`

#### Scenario: Volume lost after earlier runs
- **WHEN** the volume is empty but `factory/task/DF-1` and `factory/wip/DF-1` exist on the remote
- **THEN** the task branch is checked out and the WIP files are restored into the working tree

#### Scenario: Hidden path in a fresh workspace
- **WHEN** run 1 of `HL-1` prepares an empty volume and the project hides `talos/**`
- **THEN** no blob below `talos/` is fetched and `/data/repo/talos` doesn't exist

### Requirement: Fresh workspace on an existing branch
For a task on an existing branch, a fresh workspace SHALL check out `origin/<task branch>`. If it is missing, prepare SHALL fail with a reason naming the branch instead of creating it from the base.

#### Scenario: First run on an existing branch
- **WHEN** run 1 of `DF-13` on the existing branch `renovate/serde-1.x` prepares an empty volume
- **THEN** `/data/repo` is on branch `renovate/serde-1.x` at `origin/renovate/serde-1.x`

#### Scenario: Existing branch missing
- **WHEN** run 1 of `DF-14` on the existing branch `fix/login` prepares and `origin/fix/login` doesn't exist
- **THEN** prepare fails with a reason naming `fix/login` and no branch is pushed

### Requirement: Existing workspace
If the workspace exists, the runtime SHALL rewrite `.git/config`, re-apply the hidden paths of `Assign.workspace` as sparse patterns (removing files under newly hidden paths), fetch base and task branch, push local commits missing on the remote, fast-forward if the remote is ahead, and on divergence leave both untouched and emit a `workspace.diverged` notice. It SHALL NOT run `git clean`.

#### Scenario: Unpushed commits from a killed run
- **WHEN** the previous run was killed after committing but before pushing
- **THEN** prepare pushes those commits and reports the push

#### Scenario: Diverged
- **WHEN** local and remote task branches both have commits the other lacks, and the remote moved since the runtime last pushed or fetched it
- **THEN** nothing is reset, a `workspace.diverged` notice is emitted and the run report marks the workspace diverged

#### Scenario: Hidden path removed from the policy
- **WHEN** run 2 starts and `talos/**` is no longer hidden
- **THEN** `talos/` is checked out again

### Requirement: Rewrite from a killed run
Under the `with-lease` policy, a local branch whose history was rewritten while the remote still points to the commit the runtime last pushed or fetched SHALL be pushed with lease instead of counting as diverged.

#### Scenario: Unpushed rebase from a killed run
- **WHEN** the policy is `with-lease`, the previous run was killed after a rebase but before pushing, and the remote is still at the commit the runtime last pushed
- **THEN** prepare pushes the rebased branch with lease and reports the push

#### Scenario: Unpushed rebase under never
- **WHEN** the policy is `never` and the previous run was killed after a rebase but before pushing
- **THEN** nothing is pushed or reset, a `workspace.diverged` notice is emitted and the run report marks the workspace diverged

### Requirement: Push after every turn with new commits
After each turn whose HEAD differs from the last pushed commit, the runtime SHALL push the task branch with an explicit refspec and SHALL send a `PushReport` with status and commits ahead of base. A fast-forward SHALL be pushed without force. Under the `with-lease` policy, a non-fast-forward SHALL be pushed with `--force-with-lease`, expecting the remote commit the runtime itself last pushed or fetched. Under `never`, it SHALL NOT be forced.

#### Scenario: Turn with commits
- **WHEN** a turn ends with 2 new commits
- **THEN** the task branch is pushed and a `PushReport { target: TASK_BRANCH, status: OK, commits_ahead_of_base: 2 }` is sent

#### Scenario: Rebase under with-lease
- **WHEN** the policy is `with-lease`, the agent rebased the task branch onto a moved base, and the remote is still at the commit the runtime last pushed
- **THEN** the branch is pushed with lease and the report has status `OK`

#### Scenario: Remote moved
- **WHEN** the push is rejected as non-fast-forward or because the lease no longer matches
- **THEN** the report has `REJECTED_NON_FAST_FORWARD`, no further force push happens and the task branch is left as is

#### Scenario: Agent fetched on its own
- **WHEN** the policy is `with-lease`, a human pushed to the task branch, and the agent ran `git fetch` itself and then rewrote the branch without the human's commit
- **THEN** the lease expects the commit the runtime last pushed or fetched, so the push is rejected and the human's commit stays on the remote

#### Scenario: Rebase under never
- **WHEN** the policy is `never` and the agent rebased the task branch
- **THEN** the push is not forced and the report has `REJECTED_NON_FAST_FORWARD`

### Requirement: Rewrites pass the push checks
A rewrite SHALL pass the push checks like any other push: rewritten commits are new commits that keep their author, so rewriting commits whose author is not the run's persona identity is rejected with `df:identity`. This includes commits of other personas, for example from a base task.

#### Scenario: Rebase of third-party commits
- **WHEN** the policy is `with-lease` and the agent of `DF-13` rebases `renovate/serde-1.x` onto a moved `main`, rewriting a commit authored by Renovate
- **THEN** the push is rejected with `df:identity`, the report has `REJECTED_BY_CHECK`, and the remote branch is unchanged

#### Scenario: Rebase of another persona's commits
- **WHEN** the policy is `with-lease` and the agent of `DF-14` (persona `reviewer`) rewrites a commit authored by persona `linus`
- **THEN** the push is rejected with `df:identity` and the remote branch is unchanged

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

### Requirement: WIP snapshot excludes secrets
The WIP snapshot SHALL respect `.gitignore`, drop paths matching the secret-file denylist (`.env*`, `*.pem`, `*.key`, `id_*`, …) and skip the snapshot if it exceeds the size cap, emitting a notice.

#### Scenario: Untracked .env
- **WHEN** an untracked `.env` file exists at finalize
- **THEN** the WIP commit doesn't contain it

### Requirement: WIP snapshot leaves hidden paths alone
The WIP snapshot SHALL leave every path under a hidden glob as it is in HEAD, also when the agent cleared the skip-worktree bits in its index.

#### Scenario: Clean worktree with hidden paths
- **WHEN** the project hides `talos/**` and the run ends with no uncommitted changes
- **THEN** the WIP tree equals HEAD's tree and the remote WIP branch is deleted

### Requirement: Transient Git failures are retried
Clone, fetch and push through the Git proxy SHALL be retried up to 3 times with delays of 1 s, 5 s and 15 s when they fail with a connection error or HTTP 503 (gateway pod without a snapshot, forge unreachable). A 403 whose body is `df: unknown source` SHALL be retried the same way, because the gateway does not know a new pod's IP until the next snapshot reaches it.

#### Scenario: Gateway rollout during clone
- **WHEN** the first clone attempt gets a 503 from a gateway pod that has no snapshot yet
- **THEN** the runtime retries and the clone succeeds against a ready pod without the run failing

#### Scenario: Forge unavailable during push
- **WHEN** a push gets 503 because the forge is unreachable and the forge is back 5 seconds later
- **THEN** a later attempt (after the 5 s or 15 s delay) succeeds and one `PushReport` with status `OK` is sent

#### Scenario: Gateway does not know the pod yet
- **WHEN** the first clone attempt of a new pod gets 403 `df: unknown source`
- **THEN** the runtime retries and the clone succeeds once the snapshot with the pod's IP has reached the gateway

### Requirement: Other Git failures are not retried
Any Git failure other than a connection error, HTTP 503 or the 403 `df: unknown source` SHALL NOT be retried, in particular rejections reported by the proxy (`remote rejected`, other 403s) and 502 (the forge rejected the proxy's credential).

#### Scenario: Credential rejected upstream
- **WHEN** a push gets 502 because the forge rejected the proxy's credential
- **THEN** the runtime doesn't retry and sends one `PushReport` with status `FAILED`

#### Scenario: Rejected push is not retried
- **WHEN** a push is rejected with `df:ref-not-allowed`
- **THEN** the runtime reports it once and doesn't push again in that turn

### Requirement: Push retry checks the remote ref
Before retrying a push the runtime SHALL re-read the remote ref; if it already equals the pushed SHA (the previous attempt's response was lost after the ref update), the push SHALL count as successful and be reported as such.

#### Scenario: Response lost after the ref update
- **WHEN** the proxy applied a task-branch push upstream but the connection dropped before `report-status` reached the runtime
- **THEN** the retry finds the remote ref at the pushed SHA and the runtime sends one `PushReport` with status `OK`

### Requirement: Push rejected by a check
When the Git proxy rejects a push with a `df:` reason, the runtime SHALL send a `PushReport` with `REJECTED_SECRET_DETECTED` for `df:secret-scan`; `REJECTED_BY_CHECK` for `df:identity`, `df:protected-path`, `df:hidden-path`, `df:blob-too-large`, `df:merge-commit` and `df:push-too-large`; `REJECTED_NON_FAST_FORWARD` for `df:non-fast-forward`; and `FAILED` for `df:audit-unavailable` and any other reason. The detail SHALL be the reason text, and the rejected commits SHALL count as not pushed.

#### Scenario: Rejected after a turn
- **WHEN** the push after a turn is rejected with `df:protected-path`
- **THEN** the runtime sends `PushReport { status: REJECTED_BY_CHECK }` with the reason as detail

#### Scenario: Retry after the next turn
- **WHEN** a push was rejected and the next turn produces no new commits
- **THEN** the runtime pushes the task branch again after that turn

#### Scenario: Audit unavailable
- **WHEN** the push is rejected with `df:audit-unavailable`
- **THEN** the runtime sends `PushReport { status: FAILED }` with the reason as detail and pushes again after the next turn

#### Scenario: Ref rule rejection
- **WHEN** the push is rejected with `df:non-fast-forward`
- **THEN** the runtime sends `PushReport { status: REJECTED_NON_FAST_FORWARD }` and never force-pushes

#### Scenario: Hidden path rejection
- **WHEN** the push after a turn is rejected with `df:hidden-path`
- **THEN** the runtime sends `PushReport { status: REJECTED_BY_CHECK }` with the reason as detail

### Requirement: Following the base branch
During prepare, after fetching, the runtime SHALL fast-forward a task branch whose tip is an ancestor of `origin/<base>` (it has no commits of its own) to `origin/<base>`, on the local branch and on the remote, for fresh and existing workspaces. A task branch with commits of its own SHALL be left as before.

#### Scenario: Reviewer sees the new round
- **WHEN** run 2 of `DF-21` (base `factory/task/DF-20`) prepares and `DF-20` pushed 2 commits since run 1, while `DF-21` has no commits of its own
- **THEN** `factory/task/DF-21` points to the tip of `origin/factory/task/DF-20`

#### Scenario: Own commits
- **WHEN** `factory/task/DF-21` has a commit that `origin/factory/task/DF-20` doesn't contain
- **THEN** prepare leaves `factory/task/DF-21` unchanged

#### Scenario: Fresh volume of a task without own commits
- **WHEN** the volume of `DF-21` is empty, `origin/factory/task/DF-21` exists without own commits and the base moved on
- **THEN** the checked-out task branch points to the tip of `origin/factory/task/DF-20`

### Requirement: Read-only workspace
For a read-only workspace the runtime SHALL clone if needed, fetch the base branch, check out `origin/<base>` detached and reset the working tree to it, removing untracked files. It SHALL NOT restore or push WIP snapshots and SHALL NOT push any branch, during or after the run. The data volume of a read-only workspace is empty at the start of every run in a new pod, so such a run always clones.

#### Scenario: Prepare a chat workspace
- **WHEN** a run of `DF-12-CHAT` prepares an empty data volume
- **THEN** `/data/repo` is a blobless clone with `origin/main` checked out detached

#### Scenario: Commit in a chat
- **WHEN** the agent of `DF-12-CHAT` commits and the turn ends
- **THEN** the runtime pushes nothing

### Requirement: No task-branch push for a diverged workspace
A workspace found diverged when the run prepared it SHALL NOT be pushed to the task branch during the run, neither after a turn nor at finalize. The divergence is reported once at prepare.

#### Scenario: Diverged workspace
- **WHEN** the workspace was found diverged when the run prepared it, and a turn ends with a new commit
- **THEN** nothing is pushed and no `PushReport` for the task branch is sent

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
