# Design

## Context

See `proposal.md` (Why) and the fit check of the home repo pattern (artifact `DF-3-CHAT/home-repo-assessment.md`). State on `main`:

- **One Git route per sandbox.** `SandboxEntry.git` (`contract/proto/darkfactory/gateway/v1/gateway.proto`) holds one `GitRoute`; `df-gateway/src/policy.rs` keeps `git_routes: HashMap<IpAddr, GitRoute>`. `Target::parse` (`df-gateway/src/git/server.rs`) accepts only `/git/<KEY>.git/…`; `identify` checks the task key against the sandbox and takes the one route.
- **Read-only route.** `GitRoute.read_only` makes `refs::rejection` (`df-gateway/src/git/refs.rs`) reject every ref update with `df:read-only`. The push path fetches the mirror before the ref rules run (`df-gateway/src/git/push.rs`); mirrors are keyed by upstream URL, so more upstreams need no change there.
- **Snapshot.** `df-gateway-control/src/snapshot.rs` builds one route per `ActiveRun` (`df-db/src/egress.rs`) with `git_route` and `fitting_credential`, then `forge_credentials` asks a token once per referenced credential. `fitting_credential` takes an `ActiveRun`; it only needs the credential, the repository URL and the project key.
- **Assign.** `workspace_of` (`df-agent-channel/src/assign.rs`) builds `Workspace` with `proxy_repo_url`; `system_prompt` builds the "## Sandbox" section from the hidden paths and the Landlock mode. Hidden globs come from `df_db::push_checks::push_policy(project_id).hidden_globs`.
- **Runtime.** `prepare_workspace` (`factory-agent/src/workspace.rs`) has `prepare_read_only` (clone `--filter=blob:none --no-checkout` or `fetch origin`, `checkout --force --detach origin/<base>`, `reset --hard`, `clean -fdx`, `hidden_paths::enforce`). `prepare_phase` (`factory-agent/src/runner.rs`) runs it once for `/data/repo`; a failure fails the run. `Layout` (`factory-agent/src/config.rs`) has `repo_dir()` and `home_dir()`; `ruleset` (`factory-agent/src/sandbox/ruleset.rs`) grants them full access, and `verify_writable_roots` checks they are real directories. Fixed sandbox paths live in `df-sandbox-contract/src/paths.rs`.
- **Project page.** Tabs in `project_form` (`df-web/src/config_pages.rs`); the Skills tab (`config_pages/skill_choice.rs`) is the pattern for a checkbox list saved with the page: a hidden marker field, `skill_<id>` checkboxes, stored by `df_db::catalog::update_project_checked` in the project's transaction and audit entry (`audit_with_skills`).
- **Project keys** match `^[A-Z][A-Z0-9]{1,9}$` and never change after creation (`df-web` and `df-db` refuse it). Production code has no project delete.
- `read-only-workspace-emptydir` is archived: chats and read-only tasks mount an `emptyDir` at `/data` with `sandbox.readOnlyDataSizeLimit` (default `10Gi`), so they clone everything at every run.

## Goals / Non-Goals

**Goals:**
- An agent can read, search, fetch and check out the code of directly linked projects in every run.
- No change in the linked repository can come from a linking run.
- The table takes the `delegate` flag of `project-links-delegation` as one new column, without a constraint change.
- A broken link never stops the work of the linking project.

**Non-Goals:**
- Delegation to linked projects: sibling change `project-links-delegation`.
- Transitive links: rejected (proposal, Out of Scope).
- On-demand fetch, shallow or sparse clones per link: backlog (proposed at archive).
- A filesystem write block on the clones: rejected (D3, ADR-0075).
- Hidden-path content in the history of a clone: DF-64, same as for the main workspace.
- Showing, on the linked project's page, which projects link to it: backlog (proposed at archive).
- A separate size limit for the clones: rejected; `sandbox.readOnlyDataSizeLimit` and `sandbox.pvcSize` (instance configuration; Helm `sandboxNamespace.readOnlyDataSizeLimit` and `sandboxNamespace.pvcSize`) cover the whole `/data` volume (D9).
- `rewrite_git_config` does not check `.git/commondir` or `.git/objects/info/alternates` (raised in the review, unverified). It applies to `/data/repo` today as well; checked as its own security item, backlog (proposed at archive).
- A runtime timing of its own for the clones: rejected for now; they count into `RUNTIME_OPERATION_WORKSPACE_PREPARE` (D6).

## Decisions

### D1. Links to projects, one table with one column per flag

```sql
CREATE TABLE project_links (
    project_id        UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    linked_project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    read              BOOLEAN NOT NULL DEFAULT FALSE,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, linked_project_id),
    CONSTRAINT project_links_not_self CHECK (project_id <> linked_project_id)
);
CREATE INDEX project_links_linked_project_idx ON project_links (linked_project_id);
```

- Links to projects, not free URLs: the project already has URL, base branch, credential and hidden paths, and the link is a visible trust decision (ADR-0075).
- Every flag defaults to `FALSE`. "A link without a set flag is not stored" is the rule of the one write function `df_db::project_links::replace_links(tx, project_id, links)`: it deletes the project's links and inserts the ones with at least one flag. There is deliberately no `CHECK (read)`: the sibling adds `delegate BOOLEAN NOT NULL DEFAULT FALSE` and extends the function's filter to `read OR delegate`, with no constraint to drop.
- `ON DELETE CASCADE` on both sides, for test cleanup and a later project delete.
- Alternative: one row per (link, flag) (`kind TEXT`). Rejected: the UI edits flags per linked project, and per-flag rows make "which flags does this link have" a pivot.

### D2. Route path `/git/<TASK-KEY>/<PROJECT-KEY>.git`, project key as the name

- `Target::parse` splits the part before `.git/` at the first `/`: no `/` is the task repository (unchanged), one `/` is task key plus project key. Both must be canonical (`TaskKey` round-trip; project key `^[A-Z][A-Z0-9]{1,9}$`). Anything else is `404`, as today.
- The task key stays in the path so that caller identification stays as it is (`OtherTask`).
- The project key is the name: unique, fixed after creation, and what agents see in task keys. The clone directory is the same key (`/data/repos/WEB`), so prompt, path and URL use one identifier.
- New `Rejection::NotLinked { project }` → 403 "df: `<KEY>` is not a linked project of this task", reason `not-linked`.

### D3. Protection at the proxy plus a reset, no Landlock rule (board decision)

A read-only Landlock rule on `/data/repos` would stop `git fetch` and `git checkout` in the clones. The agent may change the clones; nothing it changes leaves the sandbox (every ref update on a linked route is rejected with `df:read-only`) and nothing survives the next run start (D5). `/data/repos` gets `Rights::Full` like `/data/repo` and is checked by `verify_writable_roots`. Recorded as ADR-0075.

### D4. Contracts

`gateway.proto` (final numbers are assigned when the change is implemented):

```proto
message SandboxEntry {
  // …
  // Read-only routes of the run's linked projects, one per project key.
  repeated LinkedGitRoute read_only_repos = <n1>;
}

// A read-only Git route of a linked project, served at `/git/<TASK-KEY>/<project_key>.git`.
message LinkedGitRoute {
  string project_key = 1;
  // `read_only` is true, `task_branch`, `wip_branch`, commit identity and signing key are empty.
  GitRoute route = 2;
}
```

Reusing `GitRoute` keeps one forwarding path (`ForgeTarget::new(route, credential)`) and the existing `df:read-only` rule. `Policy` gets `linked_routes: HashMap<IpAddr, HashMap<String, GitRoute>>` and `linked_git_route(ip, project_key)`.

`agent.proto`:

```proto
message Workspace {
  // …
  // Read-only clones of the linked projects' repositories, ordered by project key. The runtime
  // prepares each at `/data/repos/<project_key>` and skips one that fails.
  repeated ReadOnlyRepo read_only_repos = <n2>;
}

message ReadOnlyRepo {
  // The linked project's key: the directory name below `/data/repos`.
  string project_key = 1;
  string project_name = 2;
  // `https://<gateway>/git/<TASK-KEY>/<project_key>.git`; never the forge URL.
  string repo_url = 3;
  string base_branch = 4;
  // The linked project's hidden globs.
  repeated string hidden_paths = 5;
}
```

### D5. Runtime: prepare after the workspace, skip on failure, remove stale clones

In `prepare_phase`, after `prepare_workspace` succeeded and before the harness starts, a new `read_only_repos::prepare(git, layout.repos_dir(), &workspace.read_only_repos, …)` in `factory-agent/src/read_only_repos.rs`:

0. Create `/data/repos` if it is missing, then check it with `sandbox::aliases::ensure_real_directory` (canonical path equals the path, a directory). A failure fails the run before anything below it is read or removed. The runtime runs outside Landlock as the same user as the harness (ADR-0054), and `verify_writable_roots` only runs later in `confine()`, so this check must come first: a symlinked `/data/repos` (left by a run with `sandbox.landlock: disabled`) would otherwise make step 1 delete the entries of its target.
1. Remove every entry of `/data/repos` whose name is not a listed key (stale links). Entries are inspected with `symlink_metadata`: a symlink or a file is removed with `remove_file` (the link, never its target), a directory with `remove_dir_all`.
2. For each listed repository, in order: validate the key (D2 pattern); if `/data/repos/<KEY>` exists and is not a real directory (`symlink_metadata`), remove it as a link and clone fresh. Without this, a planted `/data/repos/WEB -> /data/repo` would make `prepare_read_only` (its `.git` check follows symlinks) rewrite the config of, fetch, reset and clean the main workspace. Then create a `Git` for `/data/repos/<KEY>` (`Git` is bound to one `repo_dir`) with the workspace's CA settings; build the `GitConfigParams` of the workspace with the repository's URL and hidden paths and an empty hook directory; run the steps of `prepare_read_only` on `/data/repos/<KEY>`. `prepare_read_only` is reused by passing a small per-repository view instead of the whole `Workspace` (refactor, no behavior change for `/data/repo`).
3. On any error of step 2, including `rewrite_git_config`, reset, clean and `hidden_paths::enforce`: `remove_dir_all` of the directory and a notice `workspace.read_only_repo_skipped` (level warning, message "Read-only repository `WEB` skipped: <error>"). The next repository continues.
4. Hidden paths removed from a clone are reported with the existing code `workspace.hidden_paths_removed`, but the message names the clone (`/data/repos/WEB: removed …`), so it does not read as if the task's own workspace was cleaned. `hidden_paths::removed_notice` gets the directory as an argument.

Git hardening (`git-hardening`) holds for the clones because `prepare_read_only` calls `rewrite_git_config` before any Git command and every command goes through the hardened `Git` invocations; the new requirement "Read-only repositories are hardened like the workspace" pins it with tests.

Removing the directory on failure keeps one rule for the agent: present means current, missing means failed. A stale clone from an older run would be silently out of date.

Sequential, not parallel: simple, and a blobless clone of a few repositories adds seconds. The transient Git retries of `run_network_cmd` apply.

### D6. Timing

The clones run inside the measured `WorkspacePrepare` span; its `ok` stays the result of the main workspace. A separate `RuntimeOperation` value would mean a new enum value in a shared enum for a number nobody asked for yet.

### D7. System prompt

`system_prompt` gets the read-only repositories. The part is independent of the Landlock mode and placed after the hidden-path paragraph:

```text
Read-only repositories of linked projects, reset to their base branch at every run start:
- /data/repos/WEB: project "Website", base branch main. Hidden: secrets/**.
- /data/repos/OPS: project "Ops manifests", base branch main.
You may fetch and check out other branches there. Every push is rejected and local changes are lost at the next run start. A directory that is missing could not be cloned for this run.
```

The control plane does not know at `Assign` time which clone will fail, so the prompt states the rule ("missing means failed") and the transcript notice names the cause. Alternative: the runtime rewrites the system prompt file after the clones. Rejected: it would make the runtime a second author of the prompt text, which today comes only from the control plane. The Landlock "Writable:" sentence stays unchanged: `/data/repos` is introduced by this paragraph, and listing it as "writable" there would contradict "read-only".

### D8. Snapshot

- `df_db::project_links::read_repos_of_projects(pool, project_ids)` returns, per linking project, the linked projects with `read`: key, name, repository URL, base branch, forge credential (`CredentialRef`, as `ActiveRun.forge_credential` is loaded). `ActiveRun` gets `read_only_repos: Vec<LinkedRepo>` filled by `active_runs` from one extra query for the projects of the active runs.
- `fitting_credential(reference, repo_url, project_key, routes)` replaces the `ActiveRun` argument; the main route and the linked routes call it the same way. A linked project whose URL is not `https://` (or `http://` with `network.allowPlainHttp`) gets no route and a warning, like the main route; its clone then fails in the runtime and is skipped.
- `forge_credentials` collects references from the main and the linked routes.
- `replace_links` publishes `Notification::EgressPolicy` in the save transaction when the links changed. A changed repository URL, base branch or credential of a linked project already reaches the snapshot at its next build.

### D9. Size of `/data`

No new key. A read-only workspace's `emptyDir` and a task's PVC now hold the clones too. The keys: instance configuration `sandbox.readOnlyDataSizeLimit` and `sandbox.pvcSize` (`df-core/src/config.rs`, `SandboxProvisioningConfig`), set through the Helm values `sandboxNamespace.readOnlyDataSizeLimit` and `sandboxNamespace.pvcSize` (`deploy/helm/dark-factory/values.yaml`). Blobless clones fetch only the blobs of the checked-out tree. The docs of both keys say so (task 7.2); operators of home repos with large linked repositories raise the limit.

`docs/content/operations/sandbox-nodes-and-resources.md` shows a Helm example with `sandbox:` / `readOnlyDataSizeLimit`, which the chart schema rejects (the key is under `sandboxNamespace`). Task 7.2 corrects it while touching the page.

### D10. Tab and save

- New module `df-web/src/config_pages/project_links.rs` modeled on `skill_choice.rs`: marker field `links_tab`, checkbox `link_<project_id>_read` per other project, ordered by key. A post without the marker leaves the links alone. The sibling adds `link_<project_id>_delegate` as a second checkbox per row.
- The tab is shown to everyone who may edit the project (board members, like Skills). Linking reads another project's code, but every board member can already open tasks in every project, so no new right is involved; DF-29 (permission model) can restrict it later.
- `update_project_checked` takes `links: Option<&[LinkInput]>` and calls `replace_links` in the same transaction; the `project.update` audit entry gets `links` before and after (`[{ "project": "WEB", "read": true }]`), next to the skills.
- Linked projects come from `df_db::catalog::list_projects`; a posted id that is not a project or is the project itself is ignored (the not-self check also exists in the database).

### D11. Implementation order

`read-only-workspace-emptydir` is archived, so nothing blocks the start. `read-only-subtasks` (in flight) also adds a `Workspace` field and edits `assign.rs`: whichever lands second rebases and takes the next free field number (task 1.1). `project-links-delegation` starts after this change is merged.

## Risks / Trade-offs

- [Run start gets slower with many or large linked repositories] → blobless clones; on task PVCs later runs only fetch; on-demand fetch is a backlog item.
- [Chats clone all linked repositories on every run (`emptyDir`)] → accepted; the size limit and the docs cover it.
- [The agent edits a clone and believes the change is saved] → the prompt says that changes are lost and pushes are rejected; the rejection message is explicit.
- [Hidden-path content of a linked project reaches the agent through the clone's history] → same gap as the main workspace (DF-64); the docs say so.
- [A linking project's board member sees another project's code through agent output] → accepted: board members see all projects today.
- [The linked project's credential is used for runs of another project] → by design; it is only used for fetches, and the link is the board's decision.
- [Push to a linked route still fetches the mirror before the ref rule rejects it] → existing behavior of read-only routes; no upstream ref changes.
- [The runtime works outside Landlock in a directory the agent can write (`/data/repos`)] → no symlink is followed: `/data/repos` is checked as a real directory before use, entries are inspected with `symlink_metadata`, links are removed as links (D5).

## Migration Plan

One forward migration creates `project_links`; existing projects have no links and runs behave as before. Rollback: as for every release, restore the database backup taken before the upgrade and roll back the release (`docs/content/operations/upgrades.md`). Old runtimes ignore the unknown `read_only_repos` field and old gateways the unknown sandbox field, so a mixed rollout only lacks the clones.
