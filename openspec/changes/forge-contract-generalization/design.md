# Design

## Context

- `jira-issue-tracker` is planned in parallel and also changes `integrations.wit` (issues, webhook source, `comment-created.actor-name` as `string`) and the `forge-webhooks` and `plugin-host` specs. The two changes are independent; whichever is implemented second merges the other's changes (for `actor-name`: one field, `option<string>`).
- `repo-ref {owner, name}` comes from `df-orchestrator::pr::repo_ref`, which takes the last two path segments of the repository URL. For `https://dev.azure.com/acme/Platform/_git/api` that gives `_git/api`.
- `webhook-signature.verify(signature)` compares an HMAC-SHA256 of the body. Azure DevOps service hooks can't sign. They send Basic authentication or fixed headers (Microsoft Learn, "Service hooks consumers", checked 2026-12-01).
- Top-level PR comments go through `Forge::add_issue_comment` with the PR number: `df-orchestrator/src/pr/sync.rs` (completion summary) and `df-agent-channel/src/tools/feedback.rs` (`comment_on_pull_request`).
- `ci.check.job-id: option<u64>`; `read_ci_log.job` is `integer` in `contract/mcp/factory-tools.v2.json`.
- Webhook secrets are per plugin, read at startup (spec `forge-webhooks`, "Webhook secret rotation").

## Goals / Non-Goals

**Goals:**
- A forge-neutral contract that an Azure DevOps plugin can implement without hacks, while Forgejo and GitHub keep their behaviour.
- The webhook secret stays in the host, also when a plugin registers subscriptions.

**Non-Goals:**
- `webhook-registration` for Forgejo and GitHub: backlog (proposed at archive).
- Several webhook secrets per plugin: rejected.
- A package version bump: rejected; pre-MVP every plugin is built from this repository.

## Decisions

### D1 WIT changes

```wit
interface types {
    record repo-ref {
        /// Path before the repository name; may contain `/` (`peter`, `acme/Platform`).
        namespace: string,
        name: string,
    }
}

interface pull-requests {
    record author { login: string, display-name: option<string>, role: author-role }
    /// A top-level comment on the pull request. Not idempotent (like `issues.add-comment`).
    add-comment: func(id: pull-request-ref, body: string) -> result<posted-comment, error>;
}

interface ci {
    record check { name: string, state: ci-state, url: option<string>, job-id: option<string> }
    /// `pull-request`: the number when the host asks for a pull request's CI; forges that build
    /// pull requests on a ref of their own (Azure DevOps `refs/pull/<n>/merge`) need it.
    status: func(repo: repo-ref, %ref: string, pull-request: option<u64>) -> result<ci-status, error>;
    job-log: func(repo: repo-ref, job-id: string) -> result<log-tail, error>;
}

interface webhook-signature {
    verify: func(signature: list<u8>) -> bool;
    /// True if `candidate` equals the plugin's webhook secret (constant time). False outside `handle-webhook`.
    verify-secret: func(candidate: list<u8>) -> bool;
}

interface webhooks {
    record review-submitted { ..., actor: string, actor-name: option<string>, ... }
    record pull-request-closed { ..., actor: string, actor-name: option<string>, ... }
    record comment-created { ..., actor: string, actor-name: option<string>, ... }

    /// What a plugin could not complete without the forge's API: opaque to the host.
    record unresolved-event { kind: string, data: string }
    variant parsed-item { event(webhook-event), unresolved(unresolved-event) }
    // `parsed-event.event: webhook-event` becomes `parsed-event.item: parsed-item`.

    /// Completes an unresolved event on the instance of the matched project (credential and
    /// network as for other calls). Empty list: nothing to act on (e.g. a deleted comment).
    resolve: func(repo: repo-ref, unresolved: unresolved-event) -> result<list<webhook-event>, error>;
}

/// Optional: the plugin creates the forge's webhook subscriptions itself.
interface webhook-registration {
    use types.{repo-ref, error};
    record registration-report { created: u32, updated: u32, unchanged: u32 }
    /// Idempotent. `url` is the control plane's webhook URL. Request bodies refer to the
    /// secret as `{{webhook-secret}}`, marked with `x-df-insert-webhook-secret: 1`.
    ensure-subscriptions: func(repo: repo-ref, url: string) -> result<registration-report, error>;
}

world forge-with-registration { include forge; export webhook-registration; }
```

- `actor-name` is `option<string>`, because GitHub webhooks carry no name.
- The comment "a pull request number is a valid issue number" on `issue-ref` is removed. The host no longer relies on it.
- `resolve` is part of `webhooks`, not a separate interface: Forgejo and GitHub implement it as `invalid-input` (they never return unresolved events), so the host needs no capability check.
- Why two steps: Azure DevOps payloads lack the voter's id, a comment's file context and mention ids (payloads recorded 2026-11-30, see `azure-devops-integration` design D5). Network access during parsing would need the project before the payload is parsed and verified; `resolve` runs only after the secret check and the repository match.
- Alternative: `actor: author-ref` record (discussed while planning). Rejected in favour of a plain `actor-name` field, the shape `jira-issue-tracker` also plans, so the two changes merge into one shape.

### D2 Repository namespace in the host

`df-core` gets `RepoRef::from_url(&Url) -> Result<RepoRef>` (replaces `df-orchestrator::pr::repo_ref`):
- path segments percent-decoded; the last one is the name without `.git`; a directly preceding `_git` is dropped; the rest, joined with `/`, is the namespace; an empty namespace or name is an error.
- `_git` is the only forge-specific rule in the host; it is documented in `docs/content/integrations/forges/_index.md`.
- Repository match (`forge-webhooks`) normalizes both URLs the same way and compares host, namespace and name case-insensitively.
- Alternative: a plugin call `parse-repo-url` (as `issues.scope`). Rejected: one more call on every forge operation, and webhook matching would need it per event.

### D3 User info removed on save

`df-web` removes user info when a project is saved. A migration rewrites `projects.repo_url` (`regexp_replace(repo_url, '^(https?://)[^/@]+@', '\1')`) and is checked against a project with and without user info.

### D4 Secret placeholder

`df-plugins` intercepts outgoing requests in its `wasi:http` handler (where it already sets `Authorization`):
- Header `x-df-insert-webhook-secret: 1` present and the host allowed → body buffered (the existing body limit applies), every `{{webhook-secret}}` replaced, header removed.
- The secret is kept as `SecretString`. Request bodies are never logged, so it doesn't leak in debug output.
- The response goes back to the plugin unchanged. Whether Azure DevOps masks the password in subscription responses is checked while implementing (`azure-devops-integration`, task 1.3). If a forge echoed it back, the plugin would see the secret, so the docs require each plugin that exports `webhook-registration` to verify this.
- Alternative: the host creates the subscriptions. Rejected: forge-specific code in the host.

### D5 Outbox job `webhooks.register`

- Payload `{project_id}`. Enqueued in the transaction that creates a project or changes its `repo_url`, and at startup for each project whose route serves a plugin with `webhook-registration`.
- Handler: no `publicUrl` → status failed ("publicUrl is not set"). Otherwise `ensure-subscriptions(repo_ref, "<publicUrl>/webhooks/<plugin>")`. Retries follow the forge retry policy (`forge_retry_policy`); other errors are final.
- Status in `df-db` (new table `webhook_registrations(project_id PK, state, message, updated_at)`), shown in the "Incoming webhook" group.
- At startup each project registers once. Since a rotation needs a restart, this covers rotations. Several replicas may enqueue the same job; it is idempotent.

### D6 Pull request comments

The `Forge` seam gets `add_pull_request_comment(project, number, body)`. `pr/sync.rs` and `tools/feedback.rs` switch to it. Forgejo and GitHub implement it with the issue comment endpoint they use today, so their behaviour doesn't change.

### D7 Job ids

`df-core` `CiCheck.job_id: Option<String>`. `read_ci_log.job` becomes `{"type": "string", "minLength": 1}` in `factory-tools.v2.json` (changed in place, pre-MVP). Forgejo and GitHub format their numbers as decimal strings and parse them back; an unparsable id is `invalid-input`.

### D8 Two-step webhook handling in the host

```
POST /webhooks/<plugin> → handle-webhook (no network, secret verified)
  per parsed-item: repository match (as today)
    event       → existing pipeline
    unresolved  → resolve(repo, unresolved) on the project's instance → events → existing pipeline
```

- `resolve` runs inside the request, like `whoami` and `author-role` today; its errors answer `500` so the forge redelivers (spec `forge-webhooks`, "Processing error").
- The `unresolved-event.data` string never reaches the database, logs or prompts; only the resolved events' structured fields are stored.

### D9 CI of a pull request

`read_ci_status` with `pull_request` passes the number next to the head SHA. Forgejo and GitHub ignore it.

## Risks / Trade-offs

- [Breaking contract on top of a breaking contract] → both changes are implemented one after the other, all plugins are in this repository.
- [Secret in request bodies] → only with the marker, only to allowed hosts, never in URLs or headers; tests check that an unmarked body stays unchanged.
- [`_git` rule might clash with a forge that uses `_git` as a real namespace] → accepted; no known forge does.
- [Startup registration calls the forge once per project] → a few calls at each start; acceptable for a single-tenant instance.

## Migration Plan

One release: migration D3 and table D5, plugins rebuilt against the new WIT. Rollback: restore the database backup, as for other breaking migrations pre-MVP.
