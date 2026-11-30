# Tasks

Prerequisite: `forge-contract-generalization` is implemented. Independent of `jira-issue-tracker`: implement the issue side against the issue contract on `main` at that time (design, Context). Every task starts with a failing test (TDD).

## 1. Check while implementing (against a real Azure DevOps organisation)

Verified while planning: design, Context and D5. Each check below comes before the code that depends on it; record the result in the design.

- [ ] 1.1 Headers of a delivery: `Authorization: Basic` arrives, and headers from `httpHeaders` (`X-DF-Event`, `X-DF-Repository`) arrive.
- [ ] 1.2 Vote system threads: their `properties` (voter, vote) through `GET …/pullrequests/{id}/threads`, for every vote value including reset; status deliveries for complete and abandon.
- [ ] 1.3 The format of `basicAuthCredentials` and `httpHeaders` when creating a subscription through the API, and whether reading it back masks them.
- [ ] 1.4 `multilineFieldsFormat` Markdown when creating a work item through the REST API.
- [ ] 1.5 `queryMembership=expandedUp` with a service principal token returns indirect memberships, including through Entra groups.
- [ ] 1.6 Raw PR comment text through the API: mentions as `@<GUID>`; `threadContext` of a file comment; a work item comment's `createdBy.id` and `mentions`.
- [ ] 1.7 Retries: are duplicate deliveries retries, and what do `401` and `500` answers do to a subscription (probation, disabling)? Document the result in the setup guide.
- [ ] 1.8 Find the current source of Microsoft's REST API specs for 7.1 (the planned `MicrosoftDocs/vsts-rest-api-specs` answers 404); update design D6.

## 2. Entra authentication

- [ ] 2.1 Config tests for "Entra configuration of a plugin entry": "Missing client id", "Entra without the scheme"; add `AuthScheme::Entra`, `AuthScheme::BasicToken` and `entra` to `df-core` config.
- [ ] 2.2 Tests against a mock token endpoint: "Token exchange", "Rotated service-account token", "Token file missing"; implement the token source (D2).
- [ ] 2.3 Tests for "Token cache and renewal": "Cached token", "Renewal" (with paused time).
- [ ] 2.4 Tests for "Token failures" ("Federated credential missing in Entra") and "Tokens never logged" ("Debug log of a call"), with log capture.
- [ ] 2.5 Plugin host tests for "Entra scheme": "Entra scheme", "Plugin sets its own header on an Entra route", "Project with a stale forge credential".
- [ ] 2.6 Tests for "Token as Basic password": "Azure DevOps PAT" (plugin host), "Git with the same credential" (gateway, existing Basic path); implement `basic-token`.

## 3. Gateway

- [ ] 3.1 Assign the final field number of `ForgeCredential.bearer_token` (next free number, checked against `reserved`) and replace `<n1>` in the change's artifacts.
- [ ] 3.2 Gateway test "Bearer token toward Azure DevOps"; implement `Bearer` in `df-gateway/src/git/upstream.rs`.
- [ ] 3.3 Tests for "Git routes in the snapshot" "Run on an Entra route", and "Entra tokens renewed in the snapshot": "Long run" (paused time), "Renewal fails"; implement the renewal task (D3).

## 4. Plugin `azure-devops`

- [ ] 4.1 Crate `plugins/azure-devops` (workspace member, Bazel targets, `MODULE.bazel` manifest), settings with tests for "Empty group list"; update `docs/architecture.md`.
- [ ] 4.2 `src/operations.rs`, `cargo xtask update-azure-devops-spec` (with `--check`), host tests that validate every request and response against the extract.
- [ ] 4.3 Tests for "Repository and API addressing": "Pull request of a project with a space", "Namespace without a project".
- [ ] 4.4 Tests for "Native draft pull requests" ("Create a draft", "Mark ready"), "Existing pull request on create" ("Second create"), "Pull request comments as closed threads" ("Completion summary"); implement.
- [ ] 4.5 Tests for "Feedback from threads and votes" ("Vote and line comment", "Vote reset", "Status update thread") and "Reply in a thread" ("Reply"); implement.
- [ ] 4.6 Tests for "Merge with the allowed strategy": "Squash only", "Head moved", "Blocked by policy", "Already merged"; implement.
- [ ] 4.7 Tests for "Work items as issues" ("Read a work item", "HTML description"), "Create work items" ("Agile project", "Unknown tag"), "List work items" ("Open bugs"), "Work item comments" ("Progress comment"); implement.
- [ ] 4.8 Tests for "CI checks of a ref" ("Failed job"), "CI checks of a pull request" ("Failed policy build") and "CI job logs" ("Log of a job", "Malformed id"); implement.
- [ ] 4.9 Tests for "Service hook subscriptions": "First registration", "No merge-attempt subscription", "Other subscriptions untouched", "Missing permission"; implement with the secret placeholder and the two headers.
- [ ] 4.10 Anonymise the recorded deliveries into `plugins/azure-devops/tests/fixtures/webhooks/` (design D6). Tests for "Webhook authentication" ("Delivery without credentials", "Subscription created by hand") and "Events parsed from the payload" ("Failed CI build", "Failed pull request build", "Pull request completed", "Draft toggled", "Pull request build of a fork"); implement.
- [ ] 4.10b Tests for "Events resolved through the API" ("Vote", "Comment mentioning the bot", "Comment on a file", "Edited or deleted comment", "Work item mention") with the fixtures and mocked API answers from checks 1.2 and 1.6; implement `resolve`.
- [ ] 4.11 Tests for "Identities and roles": "Contributor", "Bot behind a PAT", "Custom groups"; implement `whoami` and `author-role`.
- [ ] 4.12 Tests for "Error mapping" ("Throttled") and the other status codes.
- [ ] 4.13 Ignored live test `crates/df-plugins/tests/azure_devops_live.rs` (D6); run it and record the date in the plugin README.

## 5. Control plane and UI

- [ ] 5.1 `ForgeKind::AzureDevOps` and its icon; router test for "Forge of a project" "Azure DevOps project".
- [ ] 5.2 Router test for "No forge credential on Entra routes" ("Form of an Azure DevOps project"); implement in the project form.
- [ ] 5.3 Router test for "Only Azure DevOps Services" ("Old URL").
- [ ] 5.4 e2e test is not possible without Azure DevOps (no local server); state it in the PR and rely on 4.13.

## 6. Build and deploy

- [ ] 6.1 Image `plugin-azure-devops` in `deploy/BUILD.bazel`, `deploy/dev.sh`, `deploy/test_images.sh`; tests for "Plugin components" ("Azure DevOps component") and "Images" ("Plugin image content").
- [ ] 6.2 Helm unit tests for "Projected token for Entra federation" ("Federated plugin entry", "No federation") and "Azure DevOps example values" ("Default release", "Example enabled"); implement in the chart and its values schema.

## 7. Docs and checks

- [ ] 7.1 Published docs: new `docs/content/integrations/forges/azure-devops.md` (federation: app registration, federated credential with the cluster issuer, service principal in the organisation with Basic access, Contributors and "Edit subscriptions"; PAT: dedicated user with Basic access and the token scopes for code, work items, builds, service hooks and identities; settings), `docs/content/integrations/forges/_index.md` (Azure DevOps in the list), `docs/content/integrations/forges/webhooks.md` (automatic registration), `docs/content/security/git-proxy.md` (bearer credentials), `crates/df-plugins/docs/configuration.md` (`authScheme: entra` and `basic-token`, `entra`), `plugins/azure-devops/README.md`, Helm chart README; `just docs-build`.
- [ ] 7.2 Backlog: the out-of-scope items marked "backlog (proposed at archive)" become Kaneo tasks at archive (skill `backlog`); nothing to do before.
- [ ] 7.3 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo deny check`, `bazel --bazelrc=.bazelrc.agents test //...`; list the container-backed tests that couldn't run.
