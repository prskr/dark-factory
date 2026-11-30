# Tasks

No prerequisite (independent of `jira-issue-tracker`; if that change is implemented first, merge its WIT and spec changes). Every task starts with a failing test (TDD).

## 1. Contract

- [ ] 1.1 Change `contract/wit/integrations/integrations.wit` as in design D1 (namespace, `pull-requests.add-comment`, `author.display-name`, `actor-name` as `option<string>`, string job ids, `ci.status` with pull request number, `verify-secret`, unresolved events and `webhooks.resolve`, interface `webhook-registration`, world `forge-with-registration`); remove the "PR number is an issue number" comment.
- [ ] 1.2 Regenerate the bindings in `crates/df-plugins`, `plugins/forgejo`, `plugins/github`, `plugins/test-probe`; `cargo build --workspace` and `--target wasm32-wasip2` for the plugins.
- [ ] 1.3 Test for "Capability detection", scenario "Plugin with webhook registration": `test-probe` exports `webhook-registration` and the host reports all capabilities.

## 2. Repository namespace

- [ ] 2.1 Unit tests for `RepoRef::from_url` (D2): `peter/dark-factory.git`, `acme/My%20Project/_git/api` → `acme/My Project` + `api`, user info, empty name.
- [ ] 2.2 Implement `RepoRef::from_url` in `df-core`, replace `df-orchestrator::pr::repo_ref` and every caller.
- [ ] 2.3 Tests for "Repository match": scenarios "Namespace with several segments", "Same name in another namespace", and the existing ones still pass.
- [ ] 2.4 Tests for "Repository URL without user info": "Clone URL with user name", "Clone URL with a password" (password not in logs, via log capture); implement in `df-web`.
- [ ] 2.5 Migration D3 with a `df-test-postgres` test (rows with and without user info); regenerate `.sqlx/`.

## 3. Shared secret and placeholder

- [ ] 3.1 Tests for "Shared secret check in the host": "Matching shared secret", "Wrong shared secret", "Shared secret outside a webhook"; implement `verify-secret` in `df-plugins`.
- [ ] 3.2 Tests for "Signature verification": "Shared secret accepted", "Wrong shared secret" through `POST /webhooks/test-probe`; existing scenarios still pass.
- [ ] 3.3 Tests for "Webhook secret in request bodies": "Marked request", "Unmarked request", "Plugin without a webhook secret" against a mock upstream; implement D4.

## 4. Pull request comments, display names, job ids

- [ ] 4.1 Add `add_pull_request_comment` to the `Forge` seam and router; switch `pr/sync.rs` and `tools/feedback.rs` to it; existing summary and `comment_on_pull_request` tests still pass.
- [ ] 4.2 Forgejo: test "Summary on a pull request" (`add-comment`) and "User with a full name"; implement.
- [ ] 4.3 GitHub: tests "Summary on a pull request", "Feedback author with a name", "Webhook actor"; implement; the request is checked against the OpenAPI extract (add the operation to `src/operations.rs`, `cargo xtask update-github-spec`).
- [ ] 4.4 Test for "Structured event fields", scenario "Review with a display name"; store the display name as the actor.
- [ ] 4.5 Tests for "Feedback authors with display names": "Author with a display name", "Author without a display name".
- [ ] 4.6 Tests for `read_ci_status` "Job id as a string" and `read_ci_log` "Empty job id"; update the existing scenarios to string ids; change `factory-tools.v2.json` (D7) and the Forgejo and GitHub plugins.
- [ ] 4.7 Tests for "Pull request number reaches the forge": "Pull request build" (test-probe returns checks only with the number), "Forge without pull request refs"; implement D9.

## 4b. Two-step webhooks

- [ ] 4b.1 Tests for "Unresolved events completed after the match": "Vote resolved", "Unknown repository", "Resolution fails", "Nothing to act on" through `POST /webhooks/test-probe` (test-probe returns an unresolved event); implement D8.
- [ ] 4b.2 Forgejo and GitHub `resolve` return `invalid-input`; unit test each.

## 5. Webhook registration

- [ ] 5.1 Table `webhook_registrations` and its `df-db` queries with tests; regenerate `.sqlx/`.
- [ ] 5.2 Tests for "Registration for forges that offer it": "Forge with registration", "Forge without registration", "Repeated registration" (test-probe counts subscriptions).
- [ ] 5.3 Tests for "Registration triggers": "Project created" (job in the same transaction), "Startup after a secret rotation", "Name change only"; implement the outbox job and the startup enqueue (D5).
- [ ] 5.4 Test for "Registration needs a public URL": "Instance without publicUrl".
- [ ] 5.5 Router tests for "Registration status in the project settings": "Registered" (no secret field), "Missing permission"; e2e test that the group shows the status of a project on the test-probe forge (skill `e2e`).
- [ ] 5.6 Test for "Secret never in plugin memory": "Registration report" (status row and captured logs don't contain the secret).

## 6. Docs and checks

- [ ] 6.1 Update the published docs: `docs/content/integrations/forges/_index.md` (namespace, `_git`, user info), `docs/content/integrations/forges/webhooks.md` (shared secret, registration status), `docs/content/integrations/forges/ci-reads.md` (string job ids), `crates/df-plugins/docs/configuration.md` and `crates/df-plugins/README.md` (placeholder rule, `webhook-registration`), `plugins/forgejo/README.md` and `plugins/github/README.md` (`add-comment`, display names); `just docs-build`.
- [ ] 6.2 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `bazel --bazelrc=.bazelrc.agents test //...`; list the container-backed tests that couldn't run.
