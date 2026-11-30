# Proposal

## Why

Azure DevOps (`azure-devops-integration`) doesn't fit four assumptions of the WIT contract `darkfactory:integrations`: a repository is `owner/name`, a webhook is signed with an HMAC of the body, a pull request number is also an issue number, and a CI job id is a number. It also needs Dark Factory to create its webhook subscriptions, which no forge plugin can do today. Pre-MVP, we fix the contract once, forge-neutrally, before a third forge plugin builds on it.

## What Changes

Independent of `jira-issue-tracker`, which also changes `integrations.wit` (issues, webhook source) and the `forge-webhooks` and `plugin-host` specs; whichever of the two is implemented second merges the other's changes.

- **BREAKING** WIT `repo-ref.owner` becomes `namespace`: the path before the repository name, which may contain `/` (`acme/Platform` on Azure DevOps). The host derives it from the repository URL from all path segments except the last, drops a final `_git` segment, removes user info and percent-decodes it. The repository match of webhooks compares host, namespace and name.
- **BREAKING** Repository URLs are stored without user info (`https://acme@dev.azure.com/...` is saved as `https://dev.azure.com/...`).
- New host function `webhook-signature.verify-secret(candidate)`: true if the candidate equals the plugin's webhook secret, compared in constant time. This is for forges that send a shared secret (Basic authentication or a header) instead of an HMAC signature.
- **BREAKING** New `pull-requests.add-comment(id, body)`. The control plane posts top-level pull request comments (completion summary, `comment_on_pull_request`) through it, no longer through `issues.add-comment`. Forgejo and GitHub implement it with their issue comment endpoint.
- **BREAKING** CI job ids become opaque strings: `ci.check.job-id: option<string>`, `ci.job-log(repo, job-id: string)`, and the `job` argument of the factory tool `read_ci_log` is a string.
- **BREAKING** `ci.status` gets an optional pull request number, for forges whose pull request builds run on a ref of their own (Azure DevOps `refs/pull/<n>/merge`).
- **BREAKING** Two-step webhooks: `handle-webhook` may return *unresolved* events where the payload lacks what the control plane needs (Azure DevOps: the voter, a comment's file, mention ids). After the secret check and the repository match, the host calls the new `webhooks.resolve` on the project's plugin instance, with credential and network, which returns the normal events.
- WIT `author` gets `display-name: option<string>`. `review-submitted`, `pull-request-closed` and `comment-created` get `actor-name: option<string>`. Forge activity in the transcript shows the display name and falls back to the login.
- New optional interface `webhook-registration` with `ensure-subscriptions(repo, url)`. It is idempotent: it creates or updates the forge's webhook subscriptions for the repository. The host fills the webhook secret into a request body where the plugin wrote the placeholder `{{webhook-secret}}` and marked the request with `x-df-insert-webhook-secret: 1`, only for the plugin's own hosts. The plugin never sees the secret.
- Outbox job `webhooks.register`: runs for every project whose forge plugin exports `webhook-registration`, when the project is created, when its repository URL changes and at startup. The "Incoming webhook" group in the project settings shows the result: registered (with time) or the error.
- Forgejo, GitHub and the test-probe plugin follow the contract. None of them exports `webhook-registration`.

## Capabilities

### New Capabilities
- `webhook-registration`: Dark Factory registers its webhook subscriptions in the forge, secret injection by the host, triggers and status in the project settings.

### Modified Capabilities
- `plugin-host`: shared-secret check, secret placeholder in request bodies, capability detection of `webhook-registration`.
- `forge-webhooks`: verification accepts an HMAC signature or a shared secret; repository match by namespace; the actor's display name in the event fields; unresolved events completed by `resolve`.
- `ci-reads`: job ids are strings; the pull request number reaches the forge.
- `factory-tools`: `read_pull_request_feedback` shows authors with their display name.
- `configuration-management`: repository URLs are stored without user info.
- `forgejo-integration`, `github-integration`: `add-comment` on pull requests, display names.

## Impact

- **Code:** `contract/wit/integrations/integrations.wit`, `contract/mcp/factory-tools.v2.json`, `crates/df-core` (`RepoRef`, seams), `crates/df-orchestrator` (`pr::repo_ref`, `pr/sync.rs`, webhook application, new outbox job), `crates/df-plugins` (bindings, router, secret placeholder, `verify-secret`), `crates/df-agent-channel` (`tools/feedback.rs`, `tools/ci.rs`), `crates/df-db` (registration status per project, migration that removes user info from `projects.repo_url`), `crates/df-web` (project form, "Incoming webhook" group), `plugins/forgejo`, `plugins/github`, `plugins/forge-common`, `plugins/test-probe`, docs.
- **External:** none. Forgejo and GitHub keep their behaviour; only the contract and the host change.
- **Domain model:** new glossary term **Webhook registration**; **Webhook secret** now also covers a shared secret. New ADR-0067 (forge-neutral contract: namespace, shared secret, secret injection by the host).
- **Out of scope:** `webhook-registration` for Forgejo and GitHub (backlog (proposed at archive)), several webhook secrets per plugin (rejected: one secret per plugin is enough, every forge supports it).
