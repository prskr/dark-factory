# Tasks

Write each test first and watch it fail (TDD). Scenario names refer to the change's specs. Cases of one rule are one table-driven test (`CODING_STANDARDS.md`, "Tests").

## 1. Vocabulary, roles and the check

- [ ] 1.1 `crates/df-core/src/permission.rs`: `Permission` with the 17 names of design D2 (parse, display, serde), `Resource`, `RolePermissions` with the default roles and `can(principal, roles, action, resource)` (design D8). Table-driven unit tests: every cell of the D2 table, "Union of roles", "Unknown role in the token", "Agent principal", round trip of every name.
- [ ] 1.2 `crates/df-core/src/config.rs`: `AuthConfig.role_permissions` (`rolePermissions`, default empty) merged over the defaults (design D3). Tests in `crates/df-core/src/config/tests.rs`: "Default role replaced" (mapping), "Role switched off", "Custom role" (mapping), "Typing error" (the message names the role, the wrong name and the valid names).
- [ ] 1.3 Helm: `oidc.rolePermissions` (default `{}`) in `deploy/helm/dark-factory/values.yaml`, `values.schema.json` (object of string arrays, items limited to the 17 names) and `templates/configmap.yaml`. Tests in `deploy/helm/dark-factory/tests/instance_config_test.yaml`: "Helm value", no key rendered for the default, an unknown name fails the schema. Regenerate the chart README and correct the comment of `rolesClaim`.
- [ ] 1.4 A test in `crates/df-core` compares the names in `values.schema.json` with `Permission`, so that a new permission cannot miss the schema. Check that the file is readable from the test with plain `cargo` and with Bazel (`data`).

## 2. The guard

- [ ] 2.1 `crates/df-web/src/auth/route_permissions.rs`: the table of design D9 with rules "all of" and "any of", looked up by method and `MatchedPath`; `HEAD` like `GET`. Verify first that `MatchedPath` is available in a middleware added with `Router::layer` on the merged pages router.
- [ ] 2.2 `crates/df-web/src/auth/mod.rs` and `src/lib.rs`: the login middleware loads the session as today, then checks the route's rule through `can`; `CurrentUser::may(permission)` for pages. Remove `REQUIRED_ROLE`, `ADMIN_ROLE`, `require_admin` and `has_role` with their uses. Tests: one table-driven test that sends every entry of the table with a user who lacks its permission (403, never 404); "Route without a declaration" (403 and the error log); "Role that only decides"; "No read permission"; "Request that bypasses the UI"; "Board member edits a persona" (nothing stored); "Action described for board members" (key unchanged).
- [ ] 2.3 Refusal page and toast "Your account lacks the permission `<name>`.", the page for a user without any permission, and the refusal log. Tests: "No role with permissions", "Refused action from an open page" (toast, nothing stored, log without form content).
- [ ] 2.4 Roles at refresh: adapt the tests in `crates/df-web/src/auth/tests.rs` to "Role removed at the provider", "Role added at the provider" and "Live stream of a removed role".
- [ ] 2.5 `crates/df-web/src/testkit.rs`: sessions for `controller`, `board-member`, `admin`, both, and a custom role; replace the uses of `login_admin` where the test means "only admin". Tests: "Controller changes nothing" over every state-changing entry of the table, "Board member works on a task", "Admin without board member" (new-task form).

## 3. Checks that depend on the content

- [ ] 3.1 `save_project` (`crates/df-web/src/config_pages.rs`): compare repository URL, forge credential, push policy and branch settings with the stored project (design D11); left-out fields keep the stored value. Tests: "Board member edits a project" (disabled fields not submitted; credential and policy unchanged), "Board member changes the repository URL", "Board member turns off the secret scan", "Board member creates a project", "Admin creates a project".
- [ ] 3.2 Egress rules (`crates/df-web/src/egress/`): the permission by the scope of the submitted and of the stored rule, on the rules page, the Egress tab and the traffic page. Tests: "Board member adds a project rule", "Instance rule by a board member", "Project rule widened", "Instance rule narrowed", "Make global" (request).
- [ ] 3.3 `ApprovalType` in `crates/df-db/src/requests.rs`: a method for the additional permission of a scope, default none; `NetworkAccess` answers `egress:manage` for the instance (design D4). The handlers in `crates/df-web/src/requests.rs` check it before deciding, also for "Deny always". Tests: `agent-requests` "Project scope by a board member", "Instance scope by a board member", "Instance scope by an admin who is a board member", "Admin without board member", "Deny always by a board member", "Controller answers".
- [ ] 3.4 `secret:read` on the webhook secret and `mcp:manage` / `subscription:manage` on their routes come from the table; adapt the existing tests to `forge-webhooks` "Secret endpoint without admin", `mcp-servers` "Board member without admin" (request) and `event-subscriptions` "Board member without admin".

## 4. Read-only UI

- [ ] 4.1 Draw in PenPot (skill `penpot`) a persona page as `controller`, the General tab of a project as `board-member` (two locked fields) and a request card "Waiting for a decision", each at desktop width and 390 px, and get them approved before 4.2.
- [ ] 4.2 `crates/df-web/src/components`: `read_only_note(what, permission)` and a read-only panel (`<fieldset disabled>`, no save button; Markdown fields as a plain `textarea` without the editor). Component tests for the text and for the disabled controls.
- [ ] 4.3 Shell (`crates/df-web/src/components/shell.rs`, `src/layout.rs`): navigation entries, the new-task action, the floating create button and the settings sidebar by permission; the board alert only with `credential:manage`. Tests: "Navigation of a custom role", `oauth-connect` "User who cannot connect".
- [ ] 4.4 Task and chat pages: message input, stop, interrupt, cancel, done, archive, rename, reset workspace and the actions of queued messages by `task:operate`, also in live updates (`crates/df-web/src/sse.rs`). Tests: "Controller reads a transcript", "Task page of a controller" (page).
- [ ] 4.5 Request cards by permission in the inbox, on the timeline and in both event streams. Tests: `request-inbox` "Card for a controller", "Network access card for a board member", "Network access card for a board member who is an admin", "Live update keeps the rule".
- [ ] 4.6 Settings lists and forms of personas, skills, model providers with the minion section, credential references, MCP servers, routines and egress rules: no create, edit or delete action and read-only forms without the permission. Tests: "Settings list of a board member", "Controller opens a persona", "Controller reads the settings" (table-driven over the sidebar), "Admin manages a credential reference".
- [ ] 4.7 Project settings page: replace `Editing::AsMember` and `Editing::AsAdmin` with permissions; every tab for every reader; locked fields; Security, Integrations, MCP servers, Memory and image builds read-only without their permission; subscription URLs as scheme and host without `subscription:manage`. Tests: "Board member opens the project settings", `configuration-management` "Page of a controller" and "Link to a tab the user may only read", `event-subscriptions` "Groups of the Integrations tab" and "Integrations tab of a board member" (the response does not contain the path), `mcp-servers` "Board member without admin opens the project settings", "Controller requests the webhook secret" (tab).
- [ ] 4.8 Egress UI: scopes in "Applies to", no deny choice, no "Make global", menus on the traffic page and in the graph by permission. Tests: "Board member opens the rule dialog", "Make global" (hint without the action), "Actions on the traffic page".
- [ ] 4.9 Preview endpoint and artifact image. Tests: `markdown-editor` "Admin without task permissions", `artifact-ui` "Controller opens a screenshot".

## 5. End to end

- [ ] 5.1 `dev/dex.yaml` and `deploy/e2e/dex.yaml`: users with only `controller` and only `board-member` next to the existing user. `crates/df-e2e/src/browser.rs`: a login for a named user, next to the shared login.
- [ ] 5.2 E2e test, each in its own test (skill `e2e`): a controller follows a running task live and finds no message input, at 1440 px and 390 px ("Task page of a controller").
- [ ] 5.3 E2e test: a controller switches the tabs of the project settings page and every control in the panels is disabled ("Switching tabs read-only").
- [ ] 5.4 E2e test: a board member without `admin` approves a `network-access` request at 390 px with scope project; the agent goes on ("Network access card for a board member", "Project scope by a board member").
- [ ] 5.5 E2e test: a user with a custom role from `oidc.rolePermissions` in `deploy/values-e2e.yaml` opens the inbox and gets 403 on the personas page ("Custom role").

## 6. Documentation

- [ ] 6.1 `docs/content/authentication/_index.md`: the three roles, the permission table, `auth.rolePermissions` with a complete example, 403 texts, "Verify"; `keycloak.md`, `dex.md` and `authentik.md`: create and assign the three roles. Verify with `just docs-build`.
- [ ] 6.2 `docs/content/operations/upgrades.md`: assign `admin` before the upgrade, what `board-member` loses, how an overridden role gets new permissions. Verify with `just docs-build`.
- [ ] 6.3 `docs/content/_index.md`, `docs/content/getting-started.md` (step 1: the first user needs `board-member` and `admin`), `docs/content/security/_index.md` (roles, what a controller can read), `docs/content/using/setup.md` (who configures what), `requests.md`, `network-access.md`, `mcp-servers.md`, `model-providers.md`, `skills.md` and `docs/content/integrations/lifecycle-events.md`: name the permission or role where they say "board member" or "admin". Verify with `just docs-build`.
- [ ] 6.4 `docs/authorization.md`: replace the role and guard sections with the check, the route table, the content checks and "Adding a guarded page"; remove "Planned". Update `crates/df-web/README.md` (guards) and `docs/development.md` (local users).

## 7. Integration checks

Scenarios that a MODIFIED or renamed requirement carries over unchanged keep their existing tests. Those tests only change the session they use (for example an admin instead of a board member).

- [ ] 7.1 Adapt to the open changes that were archived in the meantime (design D13): their routes have entries in the table, their tabs a read-only state, and the change that is archived second removes the outdated delta for "Board-member role required".
- [ ] 7.2 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo nextest run -p df-core -p df-db -p df-web`, the Helm tests and `just e2e-local` pass; `grep` finds no use of `require_admin`, `has_role`, `REQUIRED_ROLE` or `ADMIN_ROLE`.

## Workflow follow-up

- After the archive: remove the built part (human roles and the check) from the description of Kaneo DF-29, and remove "the `can()` permission check instead of the `admin` role check" from Kaneo DF-79.
- The commit that switches the roles carries `Breaking:` trailers for the lost rights of `board-member` and for the changed refusal text.
