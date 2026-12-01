# ADR-0069: Issue tracker separate from the forge, issues identified by key

- **Status:** Proposed (change `jira-issue-tracker`)
- **Date:** 2026-11-30
- **Related:** amends [ADR-0014](0014-tasks-authoritative-issues-linked.md) and [ADR-0028](0028-integrations-wit-capability-interfaces.md); [ADR-0015](0015-webhook-filtering-and-routing.md), [ADR-0051](0051-webhook-wake-rules.md)

## Context

Teams keep code on GitHub or Forgejo and issues in Jira. Today a project's issues always come from the forge plugin of its repository: the optional issue tracker URL only builds the issue link on the task page. Tasks link to an issue by number (`i64`), and WIT `issue-ref` is a repository plus a `u64`. A Jira issue is named `PROJ-123`, has no repository, and its key changes when it moves to another Jira project.

## Decision

- A project's issue tracker is either its forge or a separate tracker. The host of the project's issue tracker URL picks the integration plugin, as the repository URL host picks the forge plugin. Without an issue tracker URL, or when it maps to the forge, issues stay on the forge.
- The tracker plugin reads its own scope (for Jira, the project key) from the issue tracker URL; saving a project rejects a URL the plugin cannot parse.
- Issues are identified by an issue key, a string as the tracker shows it (`PROJ-123`, `7`), for every tracker: in tasks, factory tool arguments and WIT `issue-ref`. Issue numbers are removed.
- A linked issue also stores the tracker's fixed issue id (Jira `issue.id`; a forge uses its number). Links match on the id; the key is for display and is updated when an event or call returns a new one, so moving a Jira issue to another project keeps its tasks. Agents and humans only see and pass keys; the plugin resolves a key to its id.
- Code, pull requests, CI and repository webhooks stay with the forge. A separate tracker serves only issues and the webhooks of its issues.
- Jira Cloud is the first separate tracker, reached through one of two Atlassian accounts, both of which people can mention:
  - an Atlassian service account with a scoped API token, sent as `Authorization: Bearer` to the API gateway `https://api.atlassian.com/ex/jira/{cloudId}`;
  - a user account, for example one synced from Entra ID, with an API token created by signing in as it, sent as `Authorization: Basic email:token` (new auth scheme `basic`). Its password is never used: Jira Cloud rejects passwords on the API.
- Jira Data Center is not supported.
- API tokens expire after at most a year. Dark Factory does not track expiry: calls fail with `unauthorized` and the operator rotates the Secret.
- Tasks stay authoritative (ADR-0014): Dark Factory reacts to mentions on issues, never to status, assignee or field changes. Progress reaches the tracker as comments only.

## Consequences

- Breaking change for every forge plugin, the task table and the factory tools (`create_task.issue`, `comment_on_issue`); acceptable pre-MVP.
- A project can need two plugins and two credentials, one per host: projects get an optional issue tracker credential next to the forge credential.
- A service account needs no Jira licence, but may need Atlassian Guard (unverified: Atlassian's docs say both "5 free" and "Guard Standard / Enterprise"); a user account uses a licence. Service accounts cannot come from the identity provider, so an account synced from Entra ID is always a user account.
- The issue link on the task page comes from the tracker plugin instead of `<base>/issues/<n>`.
- Jira workflow transitions are not mirrored; every Jira site configures them differently.
- Checked on a Jira Cloud site on 2026-11-30: a service account can be @mentioned and given *Administer Projects*. A `comment_created` webhook carries the mention as `[~accountid:<id>]` in a wiki-markup `body`, the author's `accountId` and `accountType`, and the issue's `key` and project `key`.

## Alternatives considered

- **Password of a directory-synced account:** Jira Cloud no longer accepts Basic auth with passwords; such an account needs an API token like any user.
- **Service account with OAuth 2.0 client credentials:** no yearly token rotation, but the host would mint and refresh access tokens; deferred.
- **Keep numbers, map Jira as `{name: PROJ} + 123`:** no type change, but breaks when an issue moves between Jira projects and leaks the forge model into every tracker.
- **Key only, without the fixed id:** simpler, but a moved issue loses its tasks, and the next mention on its new key starts a duplicate task.
- **Separate project fields for tracker plugin and Jira project key:** more configuration for the same information the URL already carries.
- **A label on the issue as pick-up trigger:** rejected; Dark Factory reacts to mentions only.
- **Two-way sync of issue state:** rejected by ADR-0014.
