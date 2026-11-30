# ADR-0067: Forge-neutral plugin contract: namespaces, shared secrets, secret injection by the host

- **Status:** Proposed (change `forge-contract-generalization`)
- **Date:** 2026-12-01
- **Related:** amends [ADR-0028](0028-integrations-wit-capability-interfaces.md) and [ADR-0015](0015-webhook-filtering-and-routing.md); [ADR-0068](0068-azure-devops-through-workload-identity-or-pat.md)

## Context

The WIT contract was shaped by Forgejo and GitHub: a repository is `owner/name`, webhooks carry an HMAC signature of the body, a pull request number is an issue number, and CI job ids are numbers. Azure DevOps has `organization/project/_git/repo`, sends a shared secret (Basic authentication or a header) instead of a signature, keeps work items and pull requests apart, and needs two numbers to find a log. Its webhook subscriptions have to be created per project and event, which needs the webhook secret, but plugins must never see secrets.

## Decision

- `repo-ref.owner` becomes `namespace`, the path before the repository name, which may contain `/`. The host derives it from the repository URL; the only forge-specific rule is dropping a final `_git` segment.
- The host offers `verify-secret` next to `verify`: a constant-time comparison of a candidate with the plugin's webhook secret.
- Top-level pull request comments get their own `pull-requests.add-comment`.
- CI job ids are opaque strings.
- Plugins can export `webhook-registration`. Request bodies refer to the secret with the placeholder `{{webhook-secret}}`, on requests carrying the marker header `x-df-insert-webhook-secret`; the host fills it in, only toward the plugin's own hosts.
- Webhooks are handled in two steps where a forge's payload is incomplete: `handle-webhook` (no network) may return unresolved events, and after the secret check and repository match the host calls `webhooks.resolve` on the project's instance, with credential and network.

## Consequences

- Breaking change to every forge plugin, `RepoRef` users and the `read_ci_log` tool; acceptable pre-MVP.
- GitLab subgroups would fit the namespace without another contract change.
- The secret reaches the forge in a request body. A forge that echoes it in a response would show it to the plugin; each plugin that registers webhooks must verify that its forge masks it.

## Alternatives considered

- **`owner = "org/project"` without a rename:** works, but bends the meaning of `owner` for every reader.
- **A plugin call that parses repository URLs:** puts the forge rule in the plugin, but costs a call per operation and per webhook event.
- **The host creates subscriptions itself:** keeps the secret further away, but puts forge-specific code in the host.
- **Network access in `handle-webhook`:** one step, but the plugin would call the forge for unverified, unmatched payloads.
- **The secret in the webhook URL:** ends up in access logs.
