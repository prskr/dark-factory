# push-checks Specification

## Purpose
Checks every pushed commit at the Git proxy before it reaches the forge: no secrets, no foreign identities, no edits to protected paths and no oversized blobs unless a human approved the exception (`design/agent-run.md` §11).

## Requirements

### Requirement: Checked commits
Checks SHALL run before forwarding, on the commits a push adds: reachable from a pushed new SHA, not reachable from an upstream ref. WIP branches and other tasks' task branches, except the run's base branch, SHALL NOT count as upstream, so their commits are checked again for this task, including the identity of human commits on them. A merge commit SHALL count as changing only the paths that differ from every parent. Other commits already on the forge SHALL NOT be checked again.

#### Scenario: Rebased onto a new base
- **WHEN** the task branch is rebased onto a `main` that contains human commits and pushed
- **THEN** only the agent's rebased commits are checked

#### Scenario: WIP commit pushed to the task branch
- **WHEN** a commit that changes `.dark-factory/config.toml` was pushed to the WIP branch and is then pushed to the task branch
- **THEN** the task-branch push is rejected with `df:protected-path`

#### Scenario: Merging the base branch
- **WHEN** a human changed `.forgejo/workflows/ci.yml` on `main` and the agent merges `main` into its task branch with linear history off
- **THEN** the push produces no `df:protected-path` finding for that path

#### Scenario: Task based on another task pushes
- **WHEN** a task based on another task pushes, and its branch contains the forge's merge commit (forge identity) from the base task's branch
- **THEN** the push produces no `df:identity` finding for that commit

### Requirement: Secret scan
The proxy SHALL scan the full content of every blob added by checked commits, binary blobs included, with the secret rule set, without contacting any service to validate findings. A finding SHALL record rule, path, line and a masked preview, and SHALL NOT store or log the matched value.

#### Scenario: API key committed
- **WHEN** a pushed commit adds `config.py` containing a GitHub token
- **THEN** the push is rejected with reason `df:secret-scan` naming the rule, path and line, and the record contains only the masked preview

#### Scenario: Key in a binary file
- **WHEN** a pushed blob starts with NUL bytes and contains a private key after them
- **THEN** the push is rejected with `df:secret-scan`

### Requirement: Commit identity
Each checked commit's author and committer email SHALL equal the commit email of the pushing run's persona identity as carried in the run's Git route; otherwise the push SHALL be rejected with `df:identity`. This check SHALL NOT be configurable.

#### Scenario: Commit as a human
- **WHEN** a pushed commit has author `peter@example.org`
- **THEN** the push is rejected with `df:identity`

#### Scenario: Commit as another persona
- **WHEN** a run of persona `linus` (`linus@example.org`) pushes a commit authored and committed by `ada@example.org`
- **THEN** the push is rejected with `df:identity`

#### Scenario: Commit as the run's persona
- **WHEN** a run of persona `linus` pushes a commit with author and committer `linus@example.org`
- **THEN** the commit passes the identity check

### Requirement: Protected paths
A checked commit that adds, modifies, deletes or renames a path matching one of the project's protected globs SHALL be a `df:protected-path` finding with the project's protected path mode. No path SHALL be protected outside the project's globs: `.dark-factory/**` SHALL be protected only while the project lists it.

#### Scenario: Workflow edited
- **WHEN** a commit changes `.forgejo/workflows/ci.yml` and the project protects `.forgejo/workflows/**` with mode `approval`
- **THEN** the push is rejected with `df:protected-path` and a `push-check-exception` request is raised

#### Scenario: Repository configuration edited
- **WHEN** a commit changes `.dark-factory/Containerfile` and the project protects `.dark-factory/**` with mode `approval`
- **THEN** the push is rejected with `df:protected-path` and a `push-check-exception` request is raised

#### Scenario: Repository configuration unprotected
- **WHEN** a board member removed `.dark-factory/**` from the protected globs of `DF` and a commit of a `DF` task changes `.dark-factory/Containerfile`
- **THEN** the push produces no `df:protected-path` finding

### Requirement: Blob size limit
A blob added by a checked commit that is larger than the project's limit (default 5 MiB) SHALL be a `df:blob-too-large` finding.

#### Scenario: Large binary
- **WHEN** a commit adds an 8 MiB `data.bin` with the default limit
- **THEN** the push is rejected with `df:blob-too-large` naming the path and size

### Requirement: Linear history
When the project enables linear history, a checked commit with more than one parent SHALL cause a `df:merge-commit` rejection.

#### Scenario: Merge commit
- **WHEN** linear history is enabled and the agent pushes a merge of `main` into the task branch
- **THEN** the push is rejected with `df:merge-commit`

### Requirement: Commit limit
A push that adds more than 10,000 commits to a ref SHALL have that ref rejected with `df:push-too-large`; its commits SHALL NOT be checked further and no request SHALL be raised.

#### Scenario: Imported history
- **WHEN** the agent pushes a task branch that adds 12,000 commits
- **THEN** the ref is rejected with `df:push-too-large` and no request exists

### Requirement: WIP snapshots
Pushes to the WIP branch SHALL get only the secret scan, the size limit and the hidden path check, all with mode `reject`, and SHALL never raise requests.

#### Scenario: Secret in uncommitted work
- **WHEN** the WIP snapshot contains a private key in an untracked, non-ignored file
- **THEN** the WIP push is rejected with `df:secret-scan` and no request exists

### Requirement: Per-project push policy
Board members SHALL configure per project: protected path globs (default `.dark-factory/**`, `.forgejo/workflows/**`, `.github/workflows/**`, `.gitea/workflows/**`, `CODEOWNERS`), protected path mode (default `approval`), hidden path globs (default none), secret scan mode (default `approval`), blob size limit (default 5 MiB), blob size mode (default `approval`) and linear history (default off). Changes SHALL be audited and reach gateways within a second.

#### Scenario: Policy change applies to the next push
- **WHEN** a board member adds `deploy/**` as protected path to project `DF`
- **THEN** the next push of a `DF` task that changes `deploy/values.yaml` produces a `df:protected-path` finding

#### Scenario: Hidden path applies to the next push
- **WHEN** a board member adds `talos/**` as hidden path to project `HL`
- **THEN** the next push of an `HL` task that changes `talos/cp.yaml` is rejected with `df:hidden-path`

#### Scenario: New project
- **WHEN** a board member creates project `NP`
- **THEN** its push policy page lists `.dark-factory/**` as the first protected glob with mode `approval`

### Requirement: Exception requests
A task-branch push rejected only by approval-mode findings without a matching exception SHALL raise one `push-check-exception` request on the task listing the findings (check, path, line, masked preview). The merge fingerprint SHALL be the set of finding fingerprints.

#### Scenario: Mixed findings
- **WHEN** a push has an identity violation and a protected-path finding in approval mode
- **THEN** the push is rejected and no request is raised

### Requirement: Approved exceptions
Approving a `push-check-exception` request SHALL create task-scoped exceptions for exactly its findings (secret: rule + blob + line; protected path: path; size: path + blob). A later push of the task SHALL pass approval-mode findings with a matching exception; a finding whose check mode is `reject` SHALL stay rejected.

#### Scenario: Exception approved
- **WHEN** the request for `.forgejo/workflows/ci.yml` is approved and the runtime pushes the same commits again
- **THEN** the push is forwarded

#### Scenario: Exception doesn't cover new changes
- **WHEN** an exception exists for a secret finding and the agent commits a different secret
- **THEN** the push is rejected again

### Requirement: Obsolete exception requests
When a task-branch push of a task is accepted, pending `push-check-exception` requests of that task SHALL be closed with reason `push-accepted`.

#### Scenario: Agent fixed the commit
- **WHEN** the agent removes the secret, rewrites its unpushed commits and the push is accepted
- **THEN** the pending exception request is `closed` with reason `push-accepted`

### Requirement: Rejection feedback to the agent
A task-branch push rejected by checks SHALL queue a system message (reason `push.rejected`) on the task with the masked findings and whether an approval was requested, unless such a message is still undelivered or 3 such messages were queued since the last accepted push.

#### Scenario: Agent learns about the rejection
- **WHEN** the runtime's push after a turn is rejected with `df:secret-scan`
- **THEN** a `push.rejected` message listing the rule, path, line and masked preview is queued on the task

#### Scenario: Rejection loop
- **WHEN** a task's pushes were rejected 3 times in a row with feedback each time
- **THEN** a fourth rejection queues no message

### Requirement: Hidden paths
A checked commit that adds, modifies, deletes or renames a path matching one of the project's hidden globs SHALL be a `df:hidden-path` finding with mode `reject`, regardless of the protected path mode. It SHALL never raise a request. The check SHALL run for task-branch and WIP-branch pushes.

#### Scenario: Hidden file deleted
- **WHEN** the project hides `talos/**` and a commit on the task branch runs `git rm --cached --sparse talos/cp.yaml`
- **THEN** the push is rejected with `df:hidden-path` naming `talos/cp.yaml` and no request exists

#### Scenario: Hidden file in a WIP snapshot
- **WHEN** a WIP push contains a change under `talos/`
- **THEN** the WIP push is rejected with `df:hidden-path`

#### Scenario: Approval mode does not apply
- **WHEN** the project's protected path mode is `approval` and a commit adds `talos/new.yaml`
- **THEN** the push is rejected with `df:hidden-path` and no `push-check-exception` request is raised

### Requirement: Commit signature
Each checked task-branch commit SHALL carry an SSH signature (namespace `git`) that verifies against the current public signing key of the pushing run's persona, as carried in the run's Git route; otherwise the push SHALL be rejected with `df:signature`. This check SHALL NOT be configurable and SHALL NOT apply to pushes to the run's WIP branch (requirement "WIP exemption of the signature check"). The rejection detail SHALL say whether the signature was missing, made by another key, or invalid.

#### Scenario: Unsigned commit
- **WHEN** the agent commits with `git -c commit.gpgSign=false commit` and the runtime pushes
- **THEN** the push is rejected with `df:signature` and detail "missing signature"

#### Scenario: Signed by the persona
- **WHEN** a run of `linus` pushes commits signed through the shim
- **THEN** they pass the signature check

#### Scenario: Signed with a rotated key
- **WHEN** `linus`'s key is rotated after a commit was signed and before it was pushed
- **THEN** the push is rejected with `df:signature` and detail "signed by another key"

#### Scenario: Re-sign hint
- **WHEN** a task-branch push is rejected with `df:signature`
- **THEN** the `push.rejected` message tells the agent to re-sign the listed commits, for example with `git rebase --exec 'git commit --amend --no-edit' <base>`

#### Scenario: Commits already on the forge
- **WHEN** a task started from an existing branch pushes on top of unsigned commits that are already on the forge
- **THEN** only the task's new commits are checked for a signature

### Requirement: WIP exemption of the signature check
The gateway SHALL exempt a push from `df:signature` only when its target ref is the WIP branch of the run's Git route, never based on commit content. Commits that are only on the WIP branch SHALL NOT count as already on the forge, so a task-branch push checks their signatures.

#### Scenario: WIP snapshot push
- **WHEN** the runtime pushes an unsigned WIP snapshot to `refs/heads/factory/wip/DF-7`
- **THEN** the push is not rejected with `df:signature`

#### Scenario: Unsigned commit from the WIP branch
- **WHEN** an unsigned commit is on `refs/heads/factory/wip/DF-7` and the task branch is then pushed pointing at it
- **THEN** the task-branch push is rejected with `df:signature` and detail "missing signature"

### Requirement: Repository configuration protected on upgrade
A push policy stored before `.dark-factory/**` became a default protected glob SHALL get it as its first protected glob on upgrade, unless it already lists it. Its protected path mode SHALL stay unchanged.

#### Scenario: Existing project after upgrade
- **WHEN** project `DF` protects `deploy/**` with mode `reject` before the upgrade
- **THEN** after the upgrade its protected globs are `.dark-factory/**` and `deploy/**`, both with mode `reject`

#### Scenario: Glob already listed
- **WHEN** project `HL` protects `CODEOWNERS` and `.dark-factory/**` before the upgrade
- **THEN** after the upgrade its protected globs are unchanged
