# Design

## Context

- After `forge-contract-generalization` the contract has `repo-ref.namespace`, `verify-secret`, `pull-requests.add-comment`, string job ids, display names, `resolve` and `webhook-registration`. The issue side is today's: `issue-ref {repo, number}`, `issues.get/list/create/add-comment`. `jira-issue-tracker`, planned in parallel, would change it to `tracker-ref`, `issue-ref {id, key}`, `issues.scope` and `list-comments`; whichever change lands second adapts the plugin's issue module (`api/work_items.rs`), which keeps the mapping to the contract in one place.
- The plugin host injects `Authorization` from the project's forge credential (`credential_refs` → Kubernetes Secret). The gateway gets forge credentials in the policy snapshot as `ForgeCredential {username, password}` and sends `Basic` (`df-gateway/src/git/upstream.rs`).
- Plugin entries have `hosts` (with `apiUrl`), `extraHosts`, `authScheme`, `settings`, `webhookSecret` (`df-core/src/config.rs`).
- The control plane has no egress NetworkPolicy (`deploy/helm/dark-factory/templates/netpol.yaml` only restricts ingress), so it can reach `login.microsoftonline.com`.
- Verified on Microsoft Learn, the generated interfaces of `microsoft/azure-devops-node-api` and the Azure CLI DevOps extension (2026-12-01), and with recorded deliveries (2026-11-30, D5): Git with an Entra bearer token, PATs as `Basic base64(":" + PAT)` with an empty user name (Microsoft Learn, "Use personal access tokens"), Basic access level for Azure Repos, events and their payloads, merge-strategy policy type `fa4e907d-c16b-4a4c-9dfa-4916e5d171ab` with `allowNoFastForward`/`allowSquash`/`allowRebase`/`allowRebaseMerge`, vote values, thread statuses, `queryMembership=ExpandedUp`. The rest is checked while implementing (group 1 of `tasks.md`).

## Goals / Non-Goals

**Goals:**
- An Azure DevOps project behaves like a GitHub project: draft PR, feedback, wake-ups, merge, CI reads, issues.
- No long-lived secret for Azure DevOps when the cluster has a public issuer; a PAT where it hasn't.

**Non-Goals:**
- Azure DevOps Server, Entra client secrets and certificates, several Entra identities per plugin entry, a keyword trigger for mentions: backlog (proposed at archive).

## Decisions

### D1 Configuration

```yaml
plugins:
  azure-devops:
    path: /plugins/azure-devops/plugin.wasm
    authScheme: entra                 # or basic-token: PAT in each project's forge credential
    entra:                            # only with authScheme: entra
      tenantId: 00000000-…
      clientId: 11111111-…
    hosts:
      - host: dev.azure.com           # base-url https://dev.azure.com
    extraHosts: [vssps.dev.azure.com] # identities and memberships
    settings:
      work-item-type: Issue
      member-groups: '[Project]\Contributors,[Project]\Project Administrators'
    webhookSecret: { name: df-webhook-azure-devops, key: secret, generate: true }   # { ref: k8s://df-webhook-azure-devops/secret, generate: true } after secret-store-opaque-ref
```

- The Entra identity belongs to the plugin entry, not to a project: one service principal serves every organisation it was added to. Projects on an `entra` route need no `forge_credential_id` (spec `configuration-management`).
- With `basic-token`, nothing is new for credentials: the PAT is the project's forge credential (a Secret reference), the host sends `Basic base64(":" + PAT)` (new scheme `basic-token`; the generic `basic` that `jira-issue-tracker` plans encodes the whole secret value as `user:token`, which the Git proxy can't use as a password), and the gateway sends `git_username:PAT` as for other forges (Azure DevOps accepts any non-empty user name for Git, Microsoft Learn "Authentication overview"). The PAT should belong to a dedicated user; its scopes are listed in the setup guide (task 7.1).
- Alternative: an Entra credential kind in `credential_refs` per project. Rejected for now: credential references only point at secrets (a secret reference after `secret-store-opaque-ref`), and one service principal per instance is the expected setup. Several identities: backlog (proposed at archive).

### D2 Token source (`df-plugins::entra`)

- `EntraTokenSource { tenant, client, token_file: PathBuf }`, one per plugin entry with `authScheme: entra`; `token() -> Result<SecretString, EntraError>` with a `tokio::sync::Mutex<Option<Cached>>` so concurrent calls share one request; renews when < 10 min remain.
- Requests go through the control plane's `reqwest` client (already a dependency) to `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token`; scope `499b84ac-1321-427f-aa17-267ca6975798/.default`.
- `AADSTS…` errors map to `unauthorized` with code and `error_description`. The assertion is a `SecretString`.
- The plugin host asks the source for a token before each call on an `entra` route and injects `Bearer`.

### D3 Gateway credentials

```proto
message ForgeCredential {
  string username = 1;
  string password = 2;
  // Set instead of username/password for Entra routes (azure-devops-integration).
  // Final number assigned at implementation time.
  string bearer_token = <n1>;
}
```

- The control plane keys an Entra credential in `Snapshot.forge_credentials` as `entra:<plugin>`, and `GitRoute.credential_ref` of a run on that route points to it.
- A renewal task in `crates/dark-factory` asks each `entra` token source for a token every minute while a run on that route is active; a token newer than the one in the last snapshot publishes `egress_policy` (the existing "changes propagate within a second" path).
- The gateway sends `Bearer` when `bearer_token` is set. Azure DevOps documents `git -c http.extraheader="AUTHORIZATION: bearer <token>"` for Entra tokens, also of service principals (Microsoft Learn, "Authentication overview" of Azure Repos).

### D4 Plugin structure

`plugins/azure-devops` mirrors `plugins/github`: `api/` (one file per area: pulls, threads, merge, work items, builds, hooks, identities), `webhook.rs`, `settings.rs`, `error.rs`, `operations.rs`, and the shared HTTP transport from `plugins/forge-common`.

| Operation | Azure DevOps call |
|---|---|
| `create` / `get` / `update` | `POST`/`GET`/`PATCH …/git/repositories/{repo}/pullrequests[/{id}]`; `isDraft` |
| `find-open` / `list-open` | `GET …/pullrequests?searchCriteria.status=active&searchCriteria.sourceRefName=&searchCriteria.targetRefName=` with `$top`/`$skip` |
| `add-comment` | `POST …/pullrequests/{id}/threads` with `status: closed` |
| `list-feedback` | `GET …/pullrequests/{id}/threads` and `…/reviewers`; votes and their time from system threads (property names: check while implementing, task 1.2) |
| `reply` | `POST …/pullrequests/{id}/threads/{threadId}/comments` with `parentCommentId: 1` |
| `merge` | `GET …/policy/configurations` (type `fa4e907d-c16b-4a4c-9dfa-4916e5d171ab`, settings `allowNoFastForward`, `allowSquash`, `allowRebase`, `allowRebaseMerge`), then `PATCH …/pullrequests/{id}` with `status: completed`, `lastMergeSourceCommit`, `completionOptions.mergeStrategy`, `bypassPolicy: false`, `deleteSourceBranch: false`; poll `GET` up to 30 s; blocking policies from `…/policy/evaluations` |
| `create-branch` | `GET …/refs?filter=heads/{from}`, `POST …/refs` with `oldObjectId` zero |
| issues `get` / `create` | `GET …/wit/workitems/{id}`, `POST …/wit/workitems/${type}` (JSON Patch, `multilineFieldsFormat` Markdown: check while implementing, task 1.4); tag check through `GET …/wit/tags` |
| issues `list` | `POST …/wit/wiql` (ids), `GET …/wit/workitems?ids=` in batches of 200 |
| issues `add-comment` | `POST …/wit/workItems/{id}/comments?format=markdown` (`7.1-preview.4`) |
| `ci.status` | `GET …/git/repositories/{repo}/commits/{sha}/statuses`, `GET …/build/builds?repositoryId=&repositoryType=TfsGit&branchName=` filtered by `sourceVersion`, `GET …/build/builds/{id}/timeline`; with a PR number also `branchName=refs/pull/{n}/merge` and `GET …/pullrequests/{n}/statuses` |
| `ci.job-log` | `GET …/build/builds/{buildId}/logs/{logId}` |
| `ensure-subscriptions` | `GET/POST/PUT https://dev.azure.com/{org}/_apis/hooks/subscriptions` (consumer `webHooks`, action `httpRequest`; inputs `url`, `basicAuthCredentials` (format: check while implementing), `httpHeaders` `X-DF-Event:<kind>` and `X-DF-Repository:<url>`, one per line) |
| `resolve` vote | `GET …/pullrequests/{id}` (fork check: `forkSource`), `…/reviewers`, `…/threads` (newest vote system thread: author and vote) |
| `resolve` comment | `GET …/pullrequests/{id}` (fork check), `GET …/pullrequests/{id}/threads/{threadId}` (`threadContext`, raw `content` with mention ids) |
| `resolve` wi-comment | `GET …/wit/workItems/{id}/comments/{commentId}?api-version=7.1-preview.4` (`createdBy.id`, `mentions`) |
| `whoami` | `GET https://dev.azure.com/{org}/_apis/connectionData` → `authenticatedUser.id` |
| `author-role` | `GET https://vssps.dev.azure.com/{org}/_apis/identities?descriptors=&queryMembership=expandedUp` (as a service principal: check while implementing, task 1.5), group names matched against `member-groups` |

### D5 Webhook mapping

Recorded deliveries (2026-11-30, a real organisation, resource versions 1.0 and 2.0) showed:
- `git.pullrequest.merged` ("Merge attempted") fires on every merge preview of an active pull request (draft toggle, reactivation), so it can't signal a merge.
- `git.pullrequest.updated` without a `notificationType` filter carries every kind of change; the kind is only in `message.text`. A vote names the voter only by display name.
- `ms.vss-code.git-pullrequest-comment-event`: `resource` is the comment itself (not `{comment, pullRequest}` as in the documentation); no repository URL (only its GUID in `_links`), no `threadContext`, mentions rendered as `@<display name>`. New, reply, edit and delete are distinguishable from `id`, `parentCommentId`, `publishedDate`, `lastContentUpdatedDate` and `isDeleted`.
- `workitem.commented`: mentions as `data-vss-mention="version:2.0,<GUID>"` in `System.History`; the author only as `"Name <upn>"` in `System.ChangedBy`; `commentVersionRef.commentId`. The same delivery `id` arrived twice.
- `build.complete`: PR builds on `refs/pull/<n>/merge` with `triggerInfo` `pr.number`, `pr.isFork`, and source branch and head commit in the `parameters` JSON string.
- A service principal can be mentioned in PR and work item comments.

| Subscription (`X-DF-Event`) | Event type and filter | Parsed or resolved |
|---|---|---|
| `vote` | `git.pullrequest.updated`, `notificationType` reviewer vote | resolved → `review-submitted` |
| `status` | `git.pullrequest.updated`, `notificationType` status | parsed: `completed` → `pull-request-closed(merged)`, `abandoned` → not merged, else nothing |
| `comment` | `ms.vss-code.git-pullrequest-comment-event` | edits and deletions dropped while parsing; new comments resolved → `review-submitted(commented)` (file context) or `comment-created` |
| `build` | `build.complete`, status failed | parsed → `ci-failed`; fork builds dropped |
| `wi-comment` | `workitem.commented` | resolved → `comment-created` |

- `X-DF-Repository` gives the repository for every kind; it is trusted only after `verify-secret`. The host strips user info anyway (`forge-contract-generalization`).
- Fork check of votes and comments in `resolve` (`forkSource` of the pull request).
- Mention ids: `@<GUID>` in raw PR comment text read through the API (format: check while implementing), `mentions` of work item comments.
- Unresolved event `data`: `{"pr": n}` for votes, `{"pr": n, "thread": t, "comment": c}` for comments, `{"workItem": w, "comment": c}` for work item comments.
- Duplicate deliveries: harmless, the host already deduplicates queued messages per event; the plugin does nothing extra.

### D6 Verification and tests

- Fixtures: anonymised copies of the recorded deliveries (names, e-mails, organisation, project and repository replaced) in `plugins/azure-devops/tests/fixtures/webhooks/`.
- `cargo xtask update-azure-devops-spec` builds an OpenAPI extract of the operations in `src/operations.rs`. Source: the REST specs Microsoft publishes for 7.1. The repository named while planning (`MicrosoftDocs/vsts-rest-api-specs`) answers 404, so finding the current source is task 1.7.
- An ignored live test `crates/df-plugins/tests/azure_devops_live.rs` reads `ADO_PAT`, `ADO_ORG`, `ADO_PROJECT`, `ADO_REPO` (the plugin with `basic-token`) and covers draft, ready, comment, feedback, merge, work item, CI read, subscription registration and a delivered webhook.

## Risks / Trade-offs

- [Entra federation needs a public issuer] → PAT (`basic-token`) as the second way; docs explain both.
- [PAT expiry] → not tracked, calls fail `unauthorized` and the operator rotates the secret.
- [Unverified webhook fields] → verification tasks first; fixtures come from real deliveries recorded in the live test.
- [Bot not mentionable] → recorded deliveries show a service principal being mentioned in PR and work item comments; the live test checks the PAT user too.
- [`member-groups` lookups cost a request per author] → cached per call like GitHub's permission lookups.
- [Token expiry during a long push] → renewal 10 minutes ahead; a push longer than that is accepted as rare.

## Migration Plan

Additive after `forge-contract-generalization`: new plugin, new auth scheme, new proto field. Operators enable `plugins.azure-devops` by hand.
