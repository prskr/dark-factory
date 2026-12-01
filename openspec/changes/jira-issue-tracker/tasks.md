# Tasks

> **Verify first:** group 1 checks the Jira facts still marked (unverified) before any code depends on them. **Design first:** the PenPot boards (group 0) need the user's approval before tasks 9.2 and 9.3, the UI tasks.

## 0. Design agreement (PenPot)

- [ ] 0.1 Update the PenPot boards "Projects · settings page, general" and "Projects · new project" (Issue tracker credential after Issue tracker URL, Persona for tasks from mentions in "Forge events", the issue tracker hint with Jira icon and project key), and the Integrations tab board (a second Incoming webhook entry for the Jira plugin with "Comment created"), light, dark and 390 px (skill `penpot`). Verify: the user approves the boards before 9.2 starts

## 1. Verify Jira facts

- [ ] 1.1 Against a Jira Cloud site with a service account (scoped token, `bearer`) and a user account (API token, `basic`), run `/tmp/jira-check.sh` (or the same calls by hand) and record in `design.md` D9: `GET /rest/api/3/myself` through `https://api.atlassian.com/ex/jira/<cloudId>` works for both, and `user/permission/search` with *Administer Projects* returns the human. Verify: results written into `design.md`, "(unverified)" removed or a decision raised with the user
- [ ] 1.2 Register an admin webhook with a secret for `comment_created`, mention the service account, and record the raw request (headers and body) as fixture `crates/df-plugins/tests/fixtures/jira/comment_created.json` plus its headers; confirm `X-Hub-Signature: sha256=<hex>` is the HMAC-SHA256 of the body. Verify: fixture committed, finding noted in ADR-0069 Consequences
- [ ] 1.3 Move an issue to another Jira project and check whether `GET /rest/api/3/issue/<old key>` returns the moved issue; record the result in the `jira-integration` scenario "Old key after a move" (drop the scenario's "(unverified)" or change the scenario). Verify: spec updated, `openspec validate jira-issue-tracker --strict` passes
- [ ] 1.4 Post a comment and create an issue with 32,767 and 32,768 characters through the Jira API and record the limit Jira enforces and its `400` body in `design.md` (Risks, "Jira size limits") and the `jira-integration` scenario "Comment over Jira's size limit" (drop "unverified"). Verify: values recorded, `openspec validate jira-issue-tracker --strict` passes

## 2. Contract

- [ ] 2.1 Change `contract/wit/integrations/integrations.wit` per design D1: `tracker-ref`, `issue-ref {id, key}`, `author-role` and `review-verdict` moved to `types`, `issues.scope` and `issues.list-comments` with `issue-comment`/`comment-page`, `tracker-ref` parameters, `comment-created.actor-name`, `event-source`, `author-role(scope, login)`, world `issue-tracker`. Verify: `wasm-tools component wit contract/wit/integrations` and the dummy world embeds of `contract/README.md` for `forge`, `issue-provider` and `issue-tracker` pass
- [ ] 2.2 Update `contract/README.md` (worlds, issue identity, `scope`, `list-comments`, tracker events). Verify: `just docs-build` passes if the README is mounted, else by reading
- [ ] 2.3 In `contract/mcp/factory-tools.v2.json` change `create_task.issue` to a string key (1–255 characters), switch issue numbers to keys in `list_issues`, `create_issue` and `comment_on_issue` descriptions, and add `read_issue` (`key`, `since`, `limit` default 50 max 100, untrusted-input sentence). Verify: `cargo nextest run -p df-agent-channel embedded_schemas_compile`
- [ ] 2.4 Add `issue_key` and `actor_name` to `WebhookCommentCreated` in `contract/proto/darkfactory/transcript/v1/transcript.proto` (design D10): assign the final numbers (the next free ones in the message at implementation time, checked against its `reserved` entries) and replace `<n1>` and `<n2>` in `design.md`. Verify: `build/with_tools.sh buf format -d --exit-code contract/proto` (as in `lefthook.yml`) and `cargo build --workspace`

## 3. Host: auth, routing, seam

- [ ] 3.1 Write failing `df-plugins` tests for `plugin-host` "Credentials injected by the host" (all four scenarios, "Basic scheme" with `Ym90QGFjbWUuY29tOnRvaw==`), then add `AuthScheme::Basic` in `df-core/src/config.rs` and the header in `df-plugins`. Verify: `cargo nextest run -p df-plugins -p df-core auth_scheme`
- [ ] 3.2 Write failing `df-core` routing tests for `issue-trackers` "Issue tracker of a project" (three scenarios) and "Claiming tracker plugin not loaded", then implement `issue_route` (design D2). Verify: `cargo nextest run -p df-core routing`
- [ ] 3.3 Regenerate the `df-plugins` bindings for the new WIT; change the `Forge` seam in `df-core/src/seams.rs` to keys and ids (`get_issue(p, key)`, `add_issue_comment(p, issue_id, body)`), add `list_issue_comments` and `issue_scope(url)`; route issue calls, `whoami` and `author_role` through `issue_route` with the forge or tracker credential; update the fakes and the `test-probe` plugin. Write failing tests first for `plugin-host` "Outgoing HTTP restricted to allowed hosts" ("Jira through the API gateway"), "Capability detection" ("Issue tracker plugin", with a probe exporting world `issue-tracker`), "Webhook parsing without a project" ("Role lookup of a Jira author") and `issue-trackers` "Issue tracker credential" ("Tracker credential used"). Verify: `cargo nextest run -p df-plugins`
- [ ] 3.4 Document `authScheme: basic`, tracker routing and the Jira example (design D3) in `crates/df-plugins/docs/configuration.md`. Verify: `just docs-build`

## 4. Forge plugins on the new contract

- [ ] 4.1 Port `plugins/forgejo` and `plugins/forge-common` to the new WIT (`scope` = `owner/name`, key = id = number as text, `author-role(scope, …)`), add `list-comments`. Write failing `df-plugins` tests first for `forgejo-integration` "Issues" ("Comment on a PR", "Key and id") and "Forgejo issue comments" (both scenarios). Verify: `cargo nextest run -p df-plugins forgejo`
- [ ] 4.2 Same for `plugins/github`: tests for `github-integration` "Issues" (three scenarios) and "GitHub issue comments" (both), checked against the OpenAPI fixture. Verify: `cargo nextest run -p df-plugins github`

## 5. Jira plugin

- [ ] 5.1 Create `plugins/jira` (Cargo and Bazel targets for world `issue-tracker`, README with settings `issue-type`), add it to `docs/architecture.md`, and add the Jira OpenAPI spec as test fixture next to `github_openapi`. Write failing tests first for `jira-integration` "Jira plugin world" and `build-pipeline` "Plugin components" ("Component targets the issue tracker world"). Verify: `cargo build -p jira-plugin --target wasm32-wasip2` (name as chosen) and `cargo nextest run -p df-plugins jira_world`
- [ ] 5.2 Write failing `df-plugins` tests (mock HTTP server, requests validated against the Jira OpenAPI spec) for "Jira accounts" (both), "Jira error mapping" (both) "Jira scope from the URL" (both), "Jira issues" (all three), "Jira issue state", "Jira list issues" (both), "Jira create issue" and "Jira comments list" (both); then implement them per design D9. Verify: `cargo nextest run -p df-plugins jira`
- [ ] 5.3 Write failing tests for "Markdown and Jira documents" (both scenarios plus one round trip per supported node), then implement the converter with `comrak`. Verify: `cargo nextest run -p jira-plugin` (host-side unit tests of the converter)
- [ ] 5.4 Write failing tests for "Jira webhook signature" (both), "Jira webhook events" (both, using the fixture of 1.2) and "Jira bot account and author role" (all three), then implement `handle-webhook`, `whoami` and `author-role`. Verify: `cargo nextest run -p df-plugins jira_webhook jira_role`
- [ ] 5.5 Build and publish the plugin image (`//deploy:plugin_jira_image`, only `/plugin.wasm`), include it in the deploy target; write the image test for `build-pipeline` "Images" ("Jira plugin image content"). Do not enable it in default Helm values; document `plugins.jira` in `deploy/helm/dark-factory/README.md`. Verify: `bazel --bazelrc=.bazelrc.agents test //deploy/...` (image test) and `helm template` with a `plugins.jira` entry renders the image volume
- [ ] 5.6 Write failing Helm tests for `helm-deployment` "Plugin auth scheme values" (all three), then add `basic` to the `authScheme` enum in `deploy/helm/dark-factory/values.schema.json`. Verify: the chart's Helm unit tests (`lefthook` pre-commit Helm test command)

## 6. Database

- [ ] 6.1 Add the migration of design D4 (`tasks.issue_id`/`issue_key` filled from `issue_number`, `create-issue` decision records `issue_number` → `issue_key`, `projects.issue_tracker_credential_id`, `issue_tracker_scope`, `mention_persona_id`) and the `df-db` queries (create, find non-final tasks by issue id, refresh key, `created_issue`/`outcome_recorded` on keys). Write failing `df-db` tests first for `task-management` "Existing linked issues migrated", `agent-requests` "Outcome of the issue job" ("Outcome recorded before the change") and `issue-trackers` "Linked issue identity" ("Forge issue"). Verify: `cargo nextest run -p df-db tasks` (container-backed) and regenerated `.sqlx/`

## 7. Tools

- [ ] 7.1 Write failing `df-agent-channel` tool tests for `factory-tools` "comment_on_issue" (both), "list_issues" (all six), "create_issue" (all four), "create_task links an issue" (all six), "read_issue" (all four), "read_issue in every run", `chats` "Tools of a chat run" (all five), `task-delegation` "Delegated task with a linked issue" ("Child can comment", "Child linked to a Jira issue" with the fake tracker) and `issue-trackers` "Claiming tracker plugin not loaded"; then switch the handlers to keys and add `read_issue` (design D8). Verify: `cargo nextest run -p df-agent-channel tools` (container-backed)
- [ ] 7.2 Write failing `df-orchestrator` tests for `agent-requests` "Approving create-issue creates an issue" (all three, Jira via the fake tracker) and "Outcome of the issue job" ("Number reported" with a key, "Body over Jira's limit" with the fake tracker answering `invalid-input`), then report the created key. Verify: `cargo nextest run -p df-orchestrator issues`
- [ ] 7.3 Update `product/agent-playbook.md` and the built-in skill text that mention issue numbers to keys and `read_issue`. Verify: `rg -n "issue number" product/agent-playbook.md` finds nothing outdated

## 8. Webhooks and mentions

- [ ] 8.1 Write failing `df-orchestrator` webhook tests for `forge-webhooks` "Issue tracker match", "Issue events match by issue id", "Forge issue comments with a separate tracker" (both), "Bot authored events dropped" ("Agent comments on its Jira issue"), "Wake policy per project" ("Jira customer with members policy" and the existing scenarios with the plugin-reported role), "Structured event fields" (all three), "Message content" (all four), `forge-activity` "Issue comment activity" (all three), `issue-trackers` "Linked issue identity" ("Issue moved in Jira") and `task-delegation` "Mention wakes the child" and "Outsider with members policy"; then implement the tracker path of design D5 up to waking tasks, the `url` of `comment-created` in both forge plugins and the neutral message prefix (design D6). Verify: `cargo nextest run -p df-orchestrator webhooks` (container-backed)
- [ ] 8.2 Write failing tests for `forge-webhooks` "Task from a mention" (all six, "Redelivered mention" with two concurrent deliveries), "First message of a task from a mention" and `task-management` "Task creation queues the assignment prompt" ("Task created by a mention"), then implement task creation with the advisory lock and the prompt of design D6. Verify: `cargo nextest run -p df-orchestrator mention`
- [ ] 8.3 Document the Jira setup in a new page `docs/content/integrations/issue-trackers/jira.md` (service account or Entra user account, token scopes, *Administer Projects*, cloud id, `plugins.jira`, admin webhook with secret and JQL, project settings, token rotation, what mentions do) and update `docs/content/integrations/forges/webhooks.md` (mentions start tasks, `issue.mention`, issue comments now point to `read_issue` and have a link, forge issue comments of projects with a separate tracker are ignored; the forge subscriptions stay as they are). Verify: `just docs-build`

## 9. Web UI

- [ ] 9.1 Write failing `df-web` router tests for `forge-webhooks` "Webhook secret endpoint" (all three) and `issue-trackers` "Tracker scope from the URL" (both), "Issue tracker credential" ("Missing tracker credential"), then add `?plugin=` and the save-time scope check. Verify: `cargo nextest run -p df-web projects` (container-backed)
- [ ] 9.2 After 0.1: write failing `df-web` tests for `configuration-management` "Grouped project form" (all four), "Persona for tasks from mentions" (all three), "Issue tracker feedback in the project form" (all three) and `forge-webhooks` "Incoming webhook of a separate issue tracker"; then add the fields, hints and the second webhook entry. Add e2e test `project_form_issue_tracker_fields` for the field order inside the "Repository" group at desktop and 390 px. Verify: `cargo nextest run -p df-web` and the e2e test (skill `e2e`)
- [ ] 9.3 Write failing `df-web` tests for `task-ui` "New task composer" (all seven) and `issue-trackers` "Issue link", then switch the composer and task details to keys and the plugin's URL. Verify: `cargo nextest run -p df-web composer task_detail`
- [ ] 9.4 Write failing `df-web` tests for `task-ui` "Webhook messages in the queued stack" (both) and "Readable system authors" (all four), then rename the author of reason `webhook` to "Webhook events", add "Issue mention" for `issue.mention` and change the wake-up prefix to "Webhook event on your task" (design D6), updating the existing assertions in `crates/df-web/src/task_pages/tests/messages.rs`, `crates/df-web/src/transcript/tests.rs` and `crates/df-core/src/webhooks.rs`. Verify: `cargo nextest run -p df-core -p df-web webhook`
- [ ] 9.5 Update `docs/content/using/tasks.md` (issue keys in the composer; author **Webhook events** instead of **Forge events**, **Issue mention**), `docs/content/integrations/forges/webhooks.md` (queued-stack prefix **Webhook events**) and `docs/content/using/setup.md` (project issue tracker fields). Verify: `just docs-build` and `rg -n "prefix \*\*Forge events" docs/content` finds nothing

## 10. Progress comments

- [ ] 10.1 Write failing tests for `issue-trackers` "Progress comments" (all five), "Task link in progress comments" and `task-management` "Cancelling a task" (all three), then add the `issue.progress` outbox job, `Effect::EnqueueIssueProgress` in `task_transition` and the enqueue after `pr.sync` opens a pull request (design D7). Verify: `cargo nextest run -p df-core task_transition` and `cargo nextest run -p df-orchestrator progress` (container-backed)
- [ ] 10.2 Document the progress comments in `docs/content/integrations/issue-trackers/jira.md` and `docs/content/integrations/forges/_index.md`. Verify: `just docs-build`

## 11. Integration checks

- [ ] 11.1 Run `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo nextest run --all-features -p df-core -p df-db -p df-plugins -p df-orchestrator -p df-agent-channel -p df-web` and `bazel --bazelrc=.bazelrc.agents test //...`; name container-backed tests that could not run. Verify: all green
- [ ] 11.2 Manual check on the Jira site of group 1 with a dev instance: mention the service account on an unlinked issue of a project with a persona for tasks from mentions, see the pick-up comment, the agent's `read_issue` and reply, a second mention waking the task, and the Done comment after merge. Verify: findings written to `review-log.md`

## Workflow follow-up

- On archive: set ADR-0069 and ADR-0070 to Accepted, mark ADR-0014, ADR-0028 and ADR-0051 "amended by" in their files and `docs/adr/README.md`, and check the proposal's out-of-scope items against the Kaneo backlog (skill `backlog`): propose tasks for the ones without a `DF-<n>`, create those the user approves, and write their keys into the proposal and design.
