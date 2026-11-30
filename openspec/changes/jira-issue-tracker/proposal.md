# Proposal

## Why

Teams keep code on GitHub or Forgejo and their issues in Jira. Today a project's issues always come from the forge plugin of its repository, so such a team can neither hand an issue to Dark Factory nor talk to the agent working on it from where the issue lives. ADR-0069 and ADR-0070 settle how: Jira Cloud as a project's issue tracker, mentions as the only trigger.

## What Changes

- A project's issue tracker can be separate from its forge: the host of the issue tracker URL picks the plugin (claimed hosts only), the plugin reads its scope (Jira project key) from the URL, and saving rejects a URL the plugin cannot parse. Projects get an optional **issue tracker credential**.
- **BREAKING** Issues are identified by an issue key string (`KAN-1`, `7`) plus the tracker's fixed issue id, everywhere: tasks (`issue_number` → issue key and id), factory tool arguments (`create_task.issue` becomes a string), the web composer, WIT `issue-ref`. Links match on the id; the key is refreshed when the tracker returns a new one.
- **BREAKING** WIT `darkfactory:integrations@0.1.0`: issue functions take a tracker scope string instead of `repo-ref`, `issues` gains `scope` (URL → scope) and `list-comments`, the `webhooks` interface becomes tracker-neutral for comments, and a new world `issue-tracker` (issues + webhooks). Forgejo and GitHub plugins follow.
- New Jira Cloud plugin (`plugins/jira`): issues (get, list, create, comment, list comments) through the Atlassian API gateway, Markdown ↔ Atlassian Document Format, `comment_created` webhooks with mentions, author role from *Edit Issues*, bot identity from the credential.
- Plugin host: new auth scheme `basic` (`Authorization: Basic base64(<credential>)`) for Jira user accounts, for example accounts synced from Entra ID; service accounts use `bearer`.
- A mention on an issue whose linked tasks are all final, or that has none, starts a task with the project's **persona for tasks from mentions** (unset by default: mention dropped), for every tracker, forges included (amends ADR-0051). Its first message is fixed text from the system principal, without issue or comment text.
- New factory tool `read_issue` (tasks and chats): an issue of the project's tracker with its comments as Markdown, marked untrusted. Wake-up messages for issue comments point to it; today they point to `read_pull_request_feedback`, which cannot read issue comments. `list_issues`, `create_issue`, `comment_on_issue` and the `create_task` issue check go to the project's issue tracker.
- Dark Factory posts fixed progress comments on the linked issue: pick-up (tasks started by a mention), pull request opened, task Done, cancelled or failed.
- The project settings show the issue tracker integration and, when it differs from the forge, its webhook URL and secret.

## Capabilities

### New Capabilities
- `issue-trackers`: which tracker serves a project's issues, its credential and scope, issue identity (key and fixed id), the issue link, and progress comments on linked issues.
- `jira-integration`: the Jira Cloud plugin: accounts and auth, issue operations, document conversion, webhook signature and events, bot identity and author roles.

### Modified Capabilities
- `forge-webhooks`: endpoint and secret for issue tracker plugins, event source match against the tracker, routing by issue id, bot and member rules per serving plugin, a task started by a mention, message content pointing to `read_issue`, incoming webhook group for the tracker.
- `factory-tools`: issue keys in `comment_on_issue`, `list_issues`, `create_issue` and `create_task`; all go to the project's issue tracker; new `read_issue`.
- `chats`: chat runs are offered `read_issue`.
- `plugin-host`: auth scheme `basic`, the issue tracker credential for tracker calls, capability detection of world `issue-tracker`, `whoami` and `author-role` on the serving plugin.
- `configuration-management`: project fields issue tracker credential and persona for tasks from mentions, issue tracker feedback in the project form, grouped form.
- `task-management`: tasks store a linked issue as key and id; cancelling posts the progress comment.
- `task-ui`: the new-task composer takes an issue key and resolves it in the project's issue tracker; webhook messages show the author "Webhook events" instead of "Forge events", and tasks from mentions "Issue mention".
- `task-delegation`: delegated tasks link issues by key.
- `agent-requests`: an approved `create-issue` creates the issue in the project's issue tracker and records its key; recorded numbers are migrated.
- `forge-activity`: the transcript event of an issue comment carries the issue key, the author's display name and the issue URL.
- `helm-deployment`: the values schema accepts `authScheme: basic`; Jira is not in the default release.
- `forgejo-integration`, `github-integration`: issue functions with scope and key, `list-comments`.
- `build-pipeline`: the Jira plugin component and image.

## Impact

- **Code:** `contract/wit/integrations/integrations.wit`, `contract/mcp/factory-tools.v2.json`, `contract/proto/darkfactory/transcript/v1/transcript.proto` (two new fields in `WebhookCommentCreated`), `crates/df-core` (config `AuthScheme`, routing, `seams.rs`), `crates/df-plugins`, `crates/df-db` (migration: `tasks.issue_number` → issue key and id, `create-issue` decision records, project columns, new outbox job), `crates/df-orchestrator` (webhook application, progress comment jobs, `issue.create`), `crates/df-agent-channel` (issue tools), `crates/df-web` (project form, settings Integrations tab, composer, task details), `plugins/forgejo`, `plugins/github`, `plugins/forge-common`, new `plugins/jira`, `deploy/` (plugin image, `values.schema.json`), docs.
- **External:** Jira Cloud REST API v3 through `https://api.atlassian.com/ex/jira/{cloudId}`, Jira admin webhooks. Verified on a Jira Cloud site (2026-11-30): service accounts can be mentioned and given *Administer Projects*; `comment_created` payloads carry `[~accountid:…]` mentions. API token use and the `X-Hub-Signature` header are (unverified) and get verify-first tasks.
- **Domain model:** adds the glossary terms **Issue tracker**, **Linked issue**, **Issue key** and **Mention**; changes **Webhook** and **Webhook secret** to cover issue trackers. Adds ADR-0069 (issue tracker separate from the forge, issues identified by key) and ADR-0070 (a mention on an issue without a task starts one); ADR-0069 amends ADR-0014 and ADR-0028, ADR-0070 amends ADR-0051.
- **Out of scope:** Jira Data Center, OAuth client credentials for service accounts, warning before token expiry, Jira workflow transitions, persona by `@handle` in the comment, linking or changing the issue of an existing task (all backlog (proposed at archive)); a label as trigger (rejected), two-way sync of issue state (rejected, ADR-0014).
- **Related change:** independent of `forge-contract-generalization` (ADR-0067), which also changes `integrations.wit`, `forge-webhooks` and `plugin-host`; whichever is implemented second merges the other's changes (design, Context).
