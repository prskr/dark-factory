# Review log: forge-auth-modes

- BASE: b5a4b12751768fd6729ac56911b9873537fa23ad
- Store: none
- Status: done

## Round 1 (2026-12-02)

- Implementer: c1172cf6 (HEAD_1), tasks 37/37, checks fmt/clippy/machete/deny/openspec validate/docs-build/helm/bazel build+test ok, all crate tests pass; e2e: only `credential_github_app_fields` run; container tests ran (DOCKER_HOST=unix:///var/run/docker.sock); live test `github_app_live` (6.3) not run: sandbox TLS interception (UnknownIssuer)
- Task 1.1: checked with test App 6026437 on 2026-12-02; GraphQL `viewer` with installation token is `User`/`<slug>[bot]` (implementer: no design impact, unverified claim)
- Reviewed range: BASE...c1172cf6
- Security: 0 findings (no verify step needed)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-plugins/src/auth.rs:166-176` | Err arm returns the raw mint error, not the pause; a plain 503 maps to `Transport` (1 s), the next attempts hit the pause, retries run out. Scenario "Mint answered with 503" fails with the real `HostCredentialTokens`; tests mask it (`Some(1)`, `retry-after: 1`). Docs github-app.md claim wrong too. Verified by orchestrator. | pending | open |
| S1 | Standards | Blocking | `crates/df-db/BUILD.bazel:32` | `crate_features = ["test-util"]` on the production `df_db` target compiles `set_status_for_test` (`expect`, skips transition rules) into every Bazel build; convention is a separate `*_test_util` target. Verified. | pending | open |
| S2 | Standards | Blocking | `crates/df-plugins/tests/github.rs:550` | Test waits ~2 s on the real clock (sleep only allowed on a paused clock or in a poll loop). Verified. | pending | open |
| P4 | Spec | Blocking | `crates/df-plugins/src/auth/no_secret_in_logs.rs:19` | Task 4.5 partial: the log capture covers a mint, not a plugin call through the router. | pending | open |
| P2 | Spec | Blocking | `crates/df-plugins/tests/github_app_live.rs` | Task 6.3: live test not run with the test App (sandbox TLS interception). Needs a run outside the sandbox. | fix-now (user runs it) | fixed (user run on 875a5a8f, 2026-12-03) |
| S5+S9 | Standards | P1 | `df-plugins/src/forge.rs:593`, `auth/github_app.rs:81`, `df-core/src/routing.rs:126,188` | D4 route rule in three places (one string-based); `api_urls` returns `Vec<String>` beside `ApiUrl`. | pending | open |
| P5 | Spec | P1 | `crates/df-db/src/catalog/credential_kind_tests.rs:147` | "Kind change of a used reference" race tested with hand SQL, one order only. | pending | open |
| P6 | Spec | P1 | `plugins/github/src/api/feedback.rs:98` | Uses `bot-login`/`viewer`, not `whoami`; D7/task text stale; the test sets `viewer` = bot, so `bot-login` is unproven. | pending | open |
| P3 | Spec | P1 | `crates/df-plugins/src/auth/github_app/tests.rs:340` | No mint timeout test. | pending | open |
| S3 | Standards | P1 | `crates/df-e2e/tests/credentials.rs:18` | Test name `credential_github_app_fields` is a topic, not a behavior. | pending | open |
| S16 | Standards | P1 | `proposal.md` | TD-68, TD-115, TD-116, TD-127 files changed, entries not named as out of scope. | pending | open |
| S12 | Standards | P1 | `crates/df-plugins/src/lib.rs:17` | `Clock`, `SystemClock`, `HostCredentialTokens::with_clock` public only for tests; gate behind `test-util`. | pending | open |
| S11 | Standards | P1 | `crates/df-plugins/src/auth.rs:231` | Hand-rolled `constant_time_eq`; `subtle` already in Cargo.lock. | pending | open |
| S10 | Standards | P1 | `df-web/src/config_pages/mcp_servers.rs:151`, `providers.rs:382` | Same token-only picker check duplicated. | pending | open |
| S8 | Standards | P1 | `df-web/src/config_pages/credentials.rs:34,482`, `df-db/src/catalog.rs:209,590` | Kind names and labels repeated as strings beside `CredentialKind::name()`. | pending | open |
| S6 | Standards | P1 | `crates/dark-factory/src/policy_watch.rs:35` | Tuple param, two `PolicySources` types, `sources.sources`. | pending | open |
| V1 | Spec | P1 | `crates/df-e2e` | Row markup changed (chip in the edit button); only the new e2e test ran. Run the credential, provider and MCP server e2e tests. | pending | open |
| P7 | Spec | P1 | `crates/df-web/src/components/table.rs:103` | New component `entry_button_with_chip` not recorded in design-boards.md. | pending | open |
| S13 | Standards | P1 | `df-gateway-control/src/tests/store_tokens.rs` | `StoreTokens`/`BorrowedTokens` duplicate each other; use `HostCredentialTokens`. | pending | open |
| S14 | Standards | P1 | `df-gateway-control/src/snapshot.rs:300` | Inline tests ~580 lines; move to `snapshot/tests.rs`. | pending | open |
| S4 | Standards | P3 | `df-plugins/src/auth.rs`, `forge.rs:589`, `snapshot.rs:568` | Item ordering. | cosmetic | cosmetic |
| S15 | Standards | P1 (user moved from P3) | `df-web/src/config_pages/credentials.rs:381` | `chevron_select` special-cases `name == "kind"`. | fix-now | open |
| S7 | Standards | Rejected | `crates/dark-factory/src/credential_tokens.rs:29` | Kind-combining wrapper as Middle Man. | — | rejected (design D3 / task 5.4 require the combination by kind; change 3 adds the `oauth` arm) |

User decision: fix Blocking + P1 + S15 (S15 moved P3 → P1). All other `pending` decisions are fix-now. P2 (live test) cannot run in the sandbox: the user runs it outside; it stays open until then.

## Round 2 (2026-12-03)

- Fix round 1 sent to the implementer (DOCKER_HOST=unix:///var/run/docker.sock answers).
- Implementer: 18f8970e (HEAD_2), tasks 37/37, checks fmt/clippy/machete/deny/openspec validate/xtask checks/docs-build ok; bazel build --lockfile_mode=error ok, bazel test 27/27; cargo tests 68 targets ok with DOCKER_HOST; e2e: 6 credential/provider tests ran and passed (no MCP-named e2e tests exist); live test `github_app_live` still not run (P2, user)
- Reviewed range: c1172cf6...18f8970e
- Security: 0 findings
- Round 1 rows: P1, S1, S2, P4, S5+S9, P5, P6, P3, S3, S16, S12, S11, S10, S8, S6, V1, P7, S13, S14, S15 → fixed (18f8970e), confirmed by the round 2 reviewers. P2 still open (user runs the live test). V1: `crates/df-e2e/tests/mcp.rs` exists but never opens the MCP UI; no MCP UI e2e test was skipped.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P1 | Spec | Blocking (regression in the last round) | `crates/df-db/src/catalog/credential_kind_tests.rs:179` | The deterministic row-lock test was replaced by `tokio::join!` on one thread; the saves may never overlap, so the test no longer proves the lock of "Kind change and assignment at once". | pending | open |
| R2-P2 | Spec | Blocking (regression in the last round) | `crates/df-web/src/config_pages/credentials.rs:425` | S15 refactor lost `disabled selected` on the "No GitHub forge is configured" placeholder. | pending | open |
| R2-S1 | Standards | P1 | `crates/df-plugins/src/auth/github_app/tests.rs:905` | The mint-timeout test depends on a 100 ms vs 600 ms gap on the real clock. | pending | open |
| R2-P4 | Spec | P1 | `tasks.md:50` (7.5), design D2 | A failed mint now reaches the host as `RateLimited(pause)`, not `Transport`; the D2 sentence and task 7.5 text describe the old path. | pending | open |
| R2-P3 | Spec | P1 | `tasks.md:29` (4.5) | The verify command misses `--test github trace_log`. | pending | open |
| R2-S3 | Standards | P1 | `crates/df-web/BUILD.bazel:209-252` | `df_web_test` copies the library's srcs, compile_data and deps; a new asset could reach only one of them. | pending | open |
| R2-S2 | Standards | P1 | `crates/df-db/src/catalog.rs:599` | `NOT_A_TOKEN` sits mid-file, and df-web uses df-db's error text as form text. | pending | open |
| R2-S4 | Standards | P1 | `crates/df-core/src/routing.rs:255` | The test name promises a `Resolved` check that it doesn't make. | pending | open |

User decision: fix Blocking + P1 (all eight R2 rows are fix-now).

## Round 3 (2026-12-03)

- Fix round 2 sent to the implementer.
- Implementer: 875a5a8f (HEAD_3), checks fmt/clippy/machete/deny/openspec validate/xtask checks/docs-build ok; cargo tests 28 targets ok with DOCKER_HOST; bazel build --lockfile_mode=error ok, bazel test 22/22. `Transport` arm of `token_error` kept for other seam implementations (change 3, oauth).
- Reviewed range: 18f8970e...875a5a8f (13 files, 169+/109-)
- Security: 0 findings
- Round 2 rows R2-P1, R2-P2, R2-S1, R2-P4, R2-P3, R2-S3, R2-S2, R2-S4 → fixed (875a5a8f), confirmed by the round 3 reviewers. P2 (live test) still open.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-S1 | Standards | P3 | `crates/df-db/src/catalog.rs:600` | Blank line lost between `lock_token_credential` and the `CredentialUsers` doc comment. | cosmetic | cosmetic |
| R3-P1 | Spec | P3 | `crates/df-db/src/catalog/credential_kind_tests.rs:205` | The deterministic lock test does the kind change with raw SQL that mirrors `save_credential_ref`'s lock order (faithful today); a comment would say so. | cosmetic | cosmetic |

User decision: no further fix round; the nits stay in the ledger. The user runs the live test (P2) outside the sandbox and reports the result.

## Finish (2026-12-03)

- P2: fixed. The user ran `cargo test -p df-plugins --test github_app_live -- --ignored` outside the sandbox on `origin/feat/forge-auth-modes` = 875a5a8f: `app_token_reads_the_pull_request_list_and_whoami_is_the_bot ... ok`.
- Container tests: ran in every round (DOCKER_HOST=unix:///var/run/docker.sock); none skipped.
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` ok (orchestrator, 875a5a8f).
- Docs: `just docs-build` ok. Pages added/changed: `docs/content/integrations/forges/github-app.md` (new), `docs/content/integrations/forges/_index.md`, `docs/content/security/git-proxy.md`, `docs/content/operations/upgrades.md`, setup and webhooks pages, `crates/df-plugins/docs/configuration.md`, `plugins/github/README.md`, `docs/architecture.md`.
- Tech debt created: none (no P2-class findings). Fixed by the change: TD-21, TD-25, TD-26, TD-118.
- Backlog (created by the user): DF-181 "GitHub App creation from a manifest", DF-182 "Installation ID found from the repository". Workload identity kind and App-level webhook: no task, already covered by other work (user).
- Status: done. Rounds: 3 reviews, 2 fix rounds.
