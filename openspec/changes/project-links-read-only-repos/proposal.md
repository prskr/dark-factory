# Proposal: project links with read-only repositories

## Why

In the "home repo" pattern one project points to related projects (code, Kubernetes manifests, docs, website). Agents of one project often need to read the code of another: the manifests repository must see how the code loads its configuration, the code repository must see the current manifests. Today a run reaches exactly one repository, its own project's (`/git/<TASK-KEY>.git`), so agents guess or ask a human.

## What Changes

- **Project links.** New table `project_links`: a project links to other projects of the same instance, never to free repository URLs. A link has the flag `read`. The sibling change `project-links-delegation` adds a `delegate` flag to the same table; this change only adds `read`, and the table is designed so that `delegate` is a new column and nothing else.
- **Linked projects tab.** The project settings page gets a tab "Linked projects" (`?tab=links`): a list of the other projects of the instance, each with a checkbox "Read repository". It is saved with the page and audited like the project skills.
- **Read-only repositories in every run.** Every run of the linking project (tasks of every kind, read-only subtasks and chats) gets a read-only clone of each linked project's repository at `/data/repos/<KEY>` (the linked project's key, for example `/data/repos/WEB`). The clone is partial (`--filter=blob:none`) and is reset to the linked project's base branch at every run start, as a chat's workspace is today. The linked project's hidden paths apply to its clone.
- **More than one Git route per sandbox.** The gateway serves one more read-only route per linked project at `/git/<TASK-KEY>/<PROJECT-KEY>.git`. Each route uses the linked project's own forge credential (`fitting_credential`) and rejects every ref update with `df:read-only`. A project key that is not linked gets 403. The route of the task's own repository (`/git/<TASK-KEY>.git`) is unchanged.
- **`Assign.workspace.read_only_repos`.** A repeated list (project key, project name, proxy URL, base branch, hidden paths).
- **No filesystem write block.** `/data/repos` is a writable Landlock root next to `/data/repo` and `/data/home`: the agent may fetch and check out other branches there. Protection comes from the Git proxy (no ref update passes) and the reset at every run start (ADR-0075).
- **No symlink is followed.** The runtime works outside Landlock, so it checks that `/data/repos` is a real directory before use and removes a symlinked `/data/repos/<KEY>` as a link before it clones. A planted link can't steer it into `/data/repo` or the runtime's own files.
- **A linked repository never fails a run.** A clone, fetch, reset or hidden-path step that fails removes the directory, emits the notice `workspace.read_only_repo_skipped` and the run continues. The system prompt says that a missing directory means its clone failed in this run.
- **System prompt.** The "## Sandbox" section lists each read-only repository with its path, project name and base branch, says it is read-only and that local changes are lost at the next run start, and names its hidden paths.
- **Stale clones are removed.** At every run start the runtime removes directories under `/data/repos` that are not in the run's list (a link that was removed).
- **Size of `/data`.** `sandbox.readOnlyDataSizeLimit` (chats and read-only subtasks, `emptyDir`) and `sandbox.pvcSize` (tasks) now hold the linked clones as well; Helm sets them as `sandboxNamespace.readOnlyDataSizeLimit` and `sandboxNamespace.pvcSize`. The docs say so. No new configuration key.

## Capabilities

### New Capabilities

- `project-links`: links between projects of one instance, their `read` flag, the "Linked projects" tab, the audit entry, and which runs get which read-only repositories.

### Modified Capabilities

- `git-proxy`: read-only routes for linked projects at `/git/<TASK-KEY>/<PROJECT-KEY>.git`, caller identification for them, the linked project's credential, every ref update rejected.
- `egress-policy-distribution`: the sandbox entry carries the read-only Git routes of the run's linked projects and the snapshot carries their credentials; a link change publishes `egress_policy`.
- `run-orchestration`: `Assign.workspace.read_only_repos`.
- `workspace-lifecycle`: clone, fetch and reset of each read-only repository at every run start, skipping failures, removing stale clones, following no symlink.
- `git-hardening`: the runtime-owned Git configuration and hardened invocations apply to each read-only repository.
- `hidden-paths`: a linked project's hidden paths apply to its read-only clone.
- `sandbox-filesystem-isolation`: `/data/repos` is writable for the harness; the sandbox section of the system prompt lists the read-only repositories.

`sandbox-provisioning` keeps its requirements: the read-only data volume and its size limit do not change, only the docs of `sandbox.readOnlyDataSizeLimit` say that the clones count against it.

## Out of Scope

- Delegation of tasks to linked projects (`delegate` flag, `create-task` approval, ADR-0043 amendment): sibling change `project-links-delegation`, backlog (proposed at archive) if it is not proposed by then.
- Transitive links (a run of `A` gets the repositories of the projects `B` links to): rejected. A link is a trust decision for one pair of projects; following chains would open repositories nobody decided on.
- Fetching a linked repository on demand instead of at every run start (a per-link flag to save start time and disk): backlog (proposed at archive).
- Links to free repository URLs: rejected (ADR-0075).
- A Landlock rule that makes the clones read-only: rejected (ADR-0075); it would stop `git fetch` and `git checkout` by the agent.
- `rewrite_git_config` does not check `.git/commondir` or `.git/objects/info/alternates` (raised in review, unverified, applies to `/data/repo` today): a separate security check, backlog (proposed at archive).
- Keeping hidden-path content out of the history of a linked clone: same gap as for the main workspace, DF-64.
- Repository file read tools for agents without a workspace: DF-97 stays as it is; chats get the clones from this change, which covers its "other repositories" part only for linked projects.
- Tech debt in the touched files stays, none of it is in the way:
  - TD-7 (behaviors without a test in `factory-agent/src/tests/`): this change adds tests for its own behavior only.
  - TD-49 (scope strings in `df-db/src/egress.rs` and `df-gateway-control/src/snapshot.rs`): the linked routes add no scope or reason string.
  - TD-55 (timing code repeated per operation in `factory-agent/src/runner.rs`): the clones add no timing of their own (design D6).
  - TD-87 (first turn never reports `Running`): unrelated to the prepare phase.
  - TD-68 (keep-alive tests wait on real deadlines) and TD-119 (repeated test fixtures), both listed for `factory-agent/src/tests/`: the new runtime tests need no keep-alive wait and live in the new module `factory-agent/src/read_only_repos.rs`.
  - TD-20, TD-34 and TD-127 (`deploy/helm/dark-factory/values.yaml`, `df-core/src/config.rs`): both files are only named as the source of the size keys; nothing in them changes.
  - TD-93 and TD-122 (`crates/df-e2e/tests/`): the new e2e tests are new files and touch neither the review loop nor the Artifacts tab.

## Dependencies and order

- `read-only-workspace-emptydir` is archived (`openspec/changes/archive/2026-12-12-read-only-workspace-emptydir`); this change builds on its `emptyDir` volume and `sandbox.readOnlyDataSizeLimit`.
- `read-only-subtasks` (in flight) also adds a field to `Workspace` and changes `assign.rs`. The two changes are independent; the one implemented second rebases and assigns the next free field number.
- `project-links-delegation` is implemented after this change: it adds the `delegate` column to the table created here.

## Impact

- **Database:** migration with `project_links`; new `df-db` module `project_links` (read, replace, list for active runs); `df-db/src/egress.rs` `ActiveRun` gets the linked repositories.
- **Contracts:** `gateway.proto` `SandboxEntry.read_only_repos` (new message `LinkedGitRoute`, field number `<n1>`); `agent.proto` `Workspace.read_only_repos` (new message `ReadOnlyRepo`, field number `<n2>`).
- **Gateway:** `df-gateway/src/git/server.rs` (path parsing, identification, rejection `not-linked`), `df-gateway/src/policy.rs` (routes per sandbox).
- **Gateway control:** `df-gateway-control/src/snapshot.rs` (routes and credentials of linked projects).
- **Control plane:** `df-agent-channel/src/assign.rs` (`workspace_of`, `system_prompt`, proxy URLs).
- **Runtime:** `factory-agent/src/workspace.rs` (prepare of read-only repositories), `factory-agent/src/runner.rs` (prepare phase), `factory-agent/src/sandbox/ruleset.rs` and `factory-agent/src/config.rs` (`/data/repos`), `df-sandbox-contract/src/paths.rs` (`SANDBOX_REPOS_DIR`).
- **Web:** `df-web/src/config_pages.rs` and a new `df-web/src/config_pages/project_links.rs` (tab).
- **Docs:** new page `docs/content/using/linked-projects.md`; updates of `docs/content/security/git-proxy.md`, `docs/content/security/sandbox.md`, `docs/content/using/hidden-paths.md`, `docs/content/using/chats.md`, `docs/content/using/_index.md`, `docs/content/operations/sandbox-nodes-and-resources.md`, `deploy/helm/dark-factory/README.md`, `crates/factory-agent/docs/configuration.md`.
- **Domain model:** glossary terms "Project link" and "Linked project" (new, `product/GLOSSARY.md`, section Projects); ADR-0075 "Project links give runs read-only clones, protected at the Git proxy" (new).
