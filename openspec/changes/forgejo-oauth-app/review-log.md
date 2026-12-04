# Review log: forgejo-oauth-app

- BASE: 8ba85660a01e7a3a5eb8248e61f39dc30cc2e7ba
- Store: none
- Status: done

## Round 1 (2026-12-03)

- Implementer: 91811ebb, tasks 7/29 (1.3, 2.1–2.4, 3.1, 3.2), checks fmt/clippy/machete ok, deny/docs-build not run; df-web tests not run (only compiled); e2e not run (image build failed on stale `.sqlx` mid-edit)
- BLOCKED at task 1.1: Forgejo 15.0.11 differs from design
  - F3: scopes are enforced without `ENABLE_ADDITIONAL_GRANT_SCOPES` (unset/false/true all give 403 on `/notifications`); a grant with only `openid` has full access. Affects design F3/D8/Risks, proposal, spec "Scopes enforced" scenarios, form hint (design-boards), task 7.1, docs plan.
  - F2: reusing a used refresh token gives `400 unauthorized_client` (not `invalid_grant`) and does not invalidate the newer one; a garbage refresh token also gives `unauthorized_client`. Change 3's `is_invalid_grant` misses it, so a grant whose rotated refresh token was lost gets stuck (no delete, no mark, no alert). Proposed: treat 400 `unauthorized_client` as a lost grant (design D6, Risks, task 3.1).
  - F8: callback has no `iss` (D3 5a already covers it).
  - Task 1.2 name differences: `save_credential_ref` (not `save_credential`); `NotConnected` gained `reason`; `NewClient::public` takes the issuer.
- Artifacts updated 2026-12-03 (`/openspec-update-change`, commit 0eb017bd): F2/F3/F8 results recorded, `unauthorized_client` deletes the grant (new delta `specs/oauth-grants`), scope setting no longer required, scopes hint "Forgejo limits the token to these scopes.", task 1.2 names; 1.1 ticked, 3.1 reopened for `unauthorized_client`.
- Implementer (resumed): HEAD_1 2daee016 (commits 3c7ceafe, 317aa576, 2daee016), tasks 23/29. Checks: clippy, fmt, machete, deny, openspec validate, docs-build, helm unittest ok; tests of df-core, df-db, df-orchestrator, df-plugins, df-gateway-control, df-web, dark-factory pass (container-backed ran); `df-e2e --lib` passes. Bazel `--lockfile_mode=error` build not run.
- BLOCKED: kind cluster never got ready, so no e2e test ran. Open: 6.6, 7.1, 7.2 (written, not run), 7.3, 7.4 (not written; 7.4 needs a way to read the data key), 9.2.
- Implementer notes to check in review: project save does not re-check the credential under the row lock (D7); Helm schema `apiUrl` relaxed to `^https?://` for the plain-HTTP e2e Forgejo; `OAuthConnector` trait in df-web with adapter in dark-factory; plugin host records HTTP status of answers; account step only unit-tested (`whoami_with` against a mock).
- User decision (2026-12-04): review now; the user ran the e2e tests that exist (6.6, 7.1 setup, 7.2) and they passed. 7.3, 7.4 (not written) and 9.2 stay open tasks. Helm schema `apiUrl` `^https?://` kept (user decision).
- Reviewed range: 8ba85660...2daee016
- Security: 0 findings (no verify step needed).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `docs/content/using/setup.md:38-53` | Still says OAuth is not in the form and cannot be connected; kinds table lacks "Forgejo OAuth application"; OAuth row described as opening the edit dialog (verified) | fix-now | fixed (1c145216) |
| P2 | Spec | Blocking | `crates/df-e2e/tests/` | Tasks 7.3, 7.4 not written ("Scoped token…", "Scopes enforced…" have no test); 9.2 not run | fix-now | open (tests written in 1c145216, not run; 9.2 not run) |
| P3 | Spec | Blocking | `crates/df-web/src/config_pages.rs:1144`, `crates/df-db/src/catalog.rs:773` | Project save checks credential fit without the credential row lock (D7); concurrent issuer edit can strand a project (fails closed) (verified) | fix-now | fixed (1c145216) |
| S1 | Standards | Blocking | `crates/df-orchestrator/src/oauth/connect.rs:36` | `getrandom::fill(..).expect(..)` in production path; MUST return the error (verified) | fix-now | fixed (1c145216) |
| P7 | Spec | Blocking | `crates/df-plugins/docs/configuration.md:36` | Mounted reference says `authScheme` decides the header; OAuth always Bearer not documented | fix-now | fixed (1c145216) |
| P4 | Spec | P1 | `crates/df-web/src/oauth_connect.rs:388` | Connect audit written after commit, failure only logged: a connect can lack its audit entry (verified) | fix-now | fixed (1c145216) |
| P5 | Spec | P1 | `crates/df-web/src/oauth_connect/tests.rs:174` | "Bot account" test does not assert toast / "Connected as df-bot" on the detail page | fix-now | fixed (1c145216) |
| P6 | Spec | P1 | `crates/df-web/src/oauth_connect/tests.rs:622` | Disconnect tests don't assert "Not connected" on the page | fix-now | fixed (1c145216) |
| P8 | Spec | P1 | `docs/content/integrations/forges/forgejo-oauth.md:16` | Requirements omit `INVALIDATE_REFRESH_TOKENS` left on (D10) | fix-now | fixed (1c145216) |
| P9 | Spec | P1 | `crates/df-web/src/config_pages/credentials.rs:787` | OAuth name truncates; boards: never truncates | fix-now | fixed (1c145216) |
| S2 | Standards | P1 | `crates/df-web/src/oauth_connect.rs:252` | Hand-rolled constant-time compare; use `subtle::ConstantTimeEq` (workspace dep) | fix-now | fixed (1c145216) |
| S3 | Standards | P1 | `crates/df-gateway-control/src/snapshot.rs:283` | Value interpolated into log message; use a field | fix-now | fixed (1c145216) |
| S4 | Standards | P1 | `crates/df-web/src/config_pages/credential_detail.rs:73` | Session toast rendered inline with own `role`, not via toast region (df-web AGENTS) | fix-now | fixed (1c145216) |
| S5 | Standards | P1 | docs forgejo-oauth.md:97, architecture.md:49, layout.rs:163, e2e board_alert.rs, alert_tests.rs | Glossary _Avoid_ "banner" → "board alert" | fix-now | open (partly; rest is R2-S9) |
| S6 | Standards | P1 | `deploy/e2e/e2e-local.sh:370` | Secret `forgejo-oauth` applied in shell, duplicating `data::OAUTH_SECRET_NAME`; belongs in `setup` (e2e skill) | fix-now | fixed (1c145216) |
| S7 | Standards | P1 | `crates/df-db/src/catalog/oauth.rs`, `crates/df-web/src/oauth_connect.rs` | Item order (constants first, public before private, impl next to type) | fix-now | open (partly; rest is R2-S8) |
| S8 | Standards | P1 | `crates/df-e2e/src/db.rs:60` | Doc comment of `task_status` moved onto a new function | fix-now | fixed (1c145216) |
| S9 | Standards | P1 | `crates/df-web/src/testkit/oauth.rs:203` | Fake connector copies `store_connected` transaction; web tests exercise the copy. Move the store transaction into df-db and call it from both | fix-now | fixed (1c145216) |
| S10 | Standards | P1 | `crates/df-db/src/board_alerts.rs:36`, `catalog/oauth.rs:353,396` | Reason parsing duplicated 3× | fix-now | fixed (1c145216) |
| S12 | Standards | P1 | `docs/architecture.md:51` | Rows of df-orchestrator, df-core, df-plugins omit new modules | fix-now | regressed (R2-S2) |
| S13 | Standards | P1 | `crates/df-web/src/oauth_connect.rs:175` | Connect refusal answers htmx POST with `error_page(409)`; df-web AGENTS: 409 shows in place (verified) | fix-now | fixed (1c145216; empty alert region is R2-P10) |
| S14 | Standards | P1 | `crates/df-web/src/oauth_connect.rs:410,448` | Unused `SharedConnector`; `NoOAuthConnector` public but test-only | fix-now | fixed (1c145216) |
| S17 | Standards | P1 | `crates/df-e2e/tests/board_alert.rs:43`, `forgejo_oauth.rs:36` | CSS locators instead of role/label (e2e skill) | fix-now | fixed (1c145216; scoping is R2-S10) |
| S11 | Standards | P2 | `crates/df-core/src/oauth_connect.rs:18` | Issuer as `String`, compared as text in 4 places; `ApiUrl` exists | fix-now (user) | fixed (1c145216) |
| S15 | Standards | P3 | `credential_detail.rs:225`, `credentials.rs:630` | Redirect URI field duplicated | fix-now (user) | fixed (1c145216) |
| S16 | Standards | P3 | `credential_detail.rs:54`, `credentials.rs:103` | Three label sources for the OAuth kind | fix-now (user) | fixed (1c145216) |
| S18 | Standards | P3 | `crates/df-web/src/auth/mod.rs:151` | Auth middleware loads board alerts | fix-now (user) | fixed (1c145216) |
| S19 | Standards | P3 | `crates/df-db/src/catalog/oauth.rs` | "OAuth credential" naming vs glossary; spec uses "Forgejo OAuth credential" | none | cosmetic |
| S20 | Standards | P3 | several | Hunks touch TD-17/34/49/115/127/137/139 without changing them; note in squash commit | none | cosmetic |

User decision (round 1): fix Blocking + P1 + S11 (P2 → fix now) + the low-effort code smells S15, S16, S18. S19 (naming follows the spec's "Forgejo OAuth credential") and S20 (no code; name the untouched TD entries in the squash commit) stay cosmetic.

## Round 2 (2026-12-04)

- Implementer: HEAD_2 1c145216 (fix round 1; sent back once because it had not committed). Checks: fmt, clippy, machete, deny, openspec validate, docs-build, Bazel `--lockfile_mode=error` build ok; tests of df-core, df-db, df-orchestrator, df-plugins, df-gateway-control, df-web, dark-factory, df-e2e lib/seed pass (container-backed ran). 7.3/7.4 written; targeted e2e run in progress (/tmp/e2e1.log), full suite + E2E_REPEAT=2 (9.2) and Helm unittest not run yet; 6.6, 7.1–7.4, 9.2 unticked.
- Reviewed range: 2daee016...1c145216
- Security: 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S1 | Standards | Blocking | `crates/df-e2e/Cargo.toml:18` | df-core `test-util` feature in a normal dependency of df-e2e; a workspace build unifies it into the production binary's df-core (architecture.md allows it only in dev-deps) (verified) | | open |
| R2-S2 / R2-P11 | Standards, Spec | Blocking | `docs/architecture.md:46-51` | Rows stale after the move: authorization URL/PKCE now in `df_core::oauth_connect`, storage + audit in `df_db::catalog::store_connected`, `save_project_checked` not named | | open |
| R2-P10 | Spec | Blocking | `crates/df-web/src/config_pages/credential_detail.rs:133` | Empty `role="alert"` `#connect-refusal` on every OAuth credential page; web-ui-shell "No alert": no empty alert region (verified) | | open |
| R2-S3 | Standards | P1 | `crates/df-web/src/oauth_connect.rs:933` (+3) | `StartRequest` built from a `Client` 4× | | open |
| R2-S4 | Standards | P1 | `crates/df-db/src/catalog/oauth.rs:23`, `df-orchestrator/src/oauth.rs:44` | `INSTANCE_SUBJECT` defined twice | | open |
| R2-S5 | Standards | P1 | `crates/df-db/src/catalog/oauth.rs:197-245` | df-db returns df-core's `ConnectError` with stringified sqlx errors; library code returns typed errors | | open |
| R2-S7 | Standards | P1 | `crates/df-web/src/oauth_connect/tests.rs:1147` | Dead `app` parameter | | open |
| R2-S8 | Standards | P1 | `credentials.rs:627`, `df-core/src/oauth_connect.rs:318`, `catalog/oauth.rs:66` | Item order (rest of S7) | | open |
| R2-S9 | Standards | P1 | `crates/df-web/src/alert_tests.rs:49,62-67` | "banner" left in test strings and names (rest of S5) | | open |
| R2-S10 | Standards | P1 | `crates/df-e2e/tests/forgejo_oauth.rs:549-561` | `get_by_label` on the whole page, not scoped to the dialog (e2e skill) | | open |
| R2-S11 | Standards | P1 | `deploy/e2e/e2e-local.sh:370`, `crates/df-e2e/src/bin/setup.rs:50` | Client secret passed as CLI argument (process list); use clap `env` | | open |
| R2-S6 | Standards | P3 | `crates/df-orchestrator/src/oauth/connect.rs:651` | `OAuthGrants::store_connected` only delegates | | open |
| R2-P12 | Spec | P3 | `crates/df-web/src/config_pages.rs:1228` | Credential fit error shows only after other field errors are fixed; scenario still met | none | cosmetic |

User decision (round 2): fix Blocking + P1 + R2-S6. R2-P12 stays cosmetic.

- Targeted e2e on 1c145216: `board_alert_fits_a_phone` ok; `oauth_connect_shows_the_bot`, `forgejo_oauth_token_is_scoped` failed (Forgejo skipped the consent page for an already authorized app; connect itself succeeded); `forgejo_oauth_credential_serves_a_task` failed (push and PR #2 succeeded, test waited for in_review, scripted task stays `waiting`). Test fixes added to fix round 2.
- Fix round 2: first implementer left the edits uncommitted with ~460 df-web test failures undiagnosed and was stopped; a fresh implementer took over the round.

## Round 3 (2026-12-04)

- Implementer: HEAD_3 b3f28c5f (23648b0c fixes, a4710561 serialized e2e connects + task ticks, b3f28c5f lock hash). Tasks 29/29. The df-web failures were the test Postgres container out of disk space (/var/lib/docker full), not a regression. Checks: fmt, clippy, machete, deny, openspec validate, Bazel `--lockfile_mode=error` build ok; tests df-core 458, df-db 621, df-orchestrator 232, df-web 1328, dark-factory 80, df-e2e lib 52 pass (container-backed ran); Helm unittest not run (`helm unittest` not installed; round changed nothing under deploy/helm). `test-util` not in dark-factory's normal df-core graph.
- E2E: targeted 4/4 pass; full suite (2 threads) green after serializing the OAuth connects of the e2e binary (shared board session holds one pending connect); E2E_REPEAT=2 of the four tests pass.
- Reviewed range: 1c145216...b3f28c5f
- Security: 0 findings. Spec: 0 findings (R2-P10, R2-S2/P11 fixed; e2e tests still prove their scenarios). Round 2 rows: all fixed (23648b0c) — R2-S2 except the df-web row (R3-S2), R2-S6 except the trait-level forward (R3-S3), R2-S8 with a new slip (R3-S1).
- No critical/major finding; nothing blocking.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-S2 | Standards | P1 | `docs/architecture.md:49` | df-web row: `OAuthConnector` implemented "over df-orchestrator and df-plugins"; storage now through df-db | | open |
| R3-S6 | Standards | P1 | `crates/df-e2e/tests/forgejo_oauth.rs:529` | `unwrap_or_default()` drops the locator error; timeout says nothing about what was last seen (e2e skill) | | open |
| R3-S4 | Standards | P1 | `crates/df-orchestrator/src/oauth/connect/tests.rs:1-52` | Storage tests now only exercise `df_db::catalog::store_connected`; module doc still claims storage. Move them to df-db or reword | | open |
| R3-X1 | Spec (note) | P1 | `crates/df-core/src/oauth_connect.rs:28` | `ConnectError::Changed` now used only by a test stub (`dark-factory/src/tests.rs:330`) (verified) | | open |
| R3-S1 | Standards | P1 | `crates/df-db/src/oauth_clients.rs:147` | `impl Client` after private `ClientRow`, not next to `Client` | | open |
| R3-S5 | Standards | P1 | `crates/df-orchestrator/src/oauth/connect/tests.rs:3-13`, `fixture.rs:23` | Split import groups; lost blank line | | open |
| R3-S3 | Standards | P2 | `crates/dark-factory/src/oauth_connect.rs:96`, `crates/df-web/src/testkit/oauth.rs:173` | `OAuthConnector::store` is a one-line forward to df-db in both impls. Matters when the trait grows more forwards or the store path changes; fix: df-web calls `store_connected` with `DataKeys` in `WebState`, drop `store` from the trait | | open |
| R3-S7 | Standards | P3 | `crates/df-e2e/tests/forgejo_oauth.rs:466` | Mutex guard held across the browser connect; intended (serializes connects), documented | none | cosmetic |

User decision (round 3): fix the P1s (R3-S1, S2, S4, S5, S6, X1), R3-S3 becomes a tech-debt entry, then finish.

## Round 4 (2026-12-04)

- Implementer: HEAD_4 e8344f0d (fix round 3). Tasks 29/29. Checks: fmt, clippy, machete, docs-build ok; tests df-core 458, df-db 625, df-orchestrator 227, df-web 1328, dark-factory 80, df-e2e lib 52 pass (container-backed ran). No Cargo.toml change; no e2e run (no runtime behavior change).
- Reviewed range: b3f28c5f...e8344f0d, checked by the orchestrator (99+/180−: removal of the unused `ConnectError::Changed`, `impl Client` moved, one docs row, one `?` in an e2e test, storage tests moved from df-orchestrator to df-db with the same cases; the "store commits first, then edit" case is covered by df-db `a_new_client_id_deletes_the_grant_clears_the_mark_and_bumps_the_generation`). No reviewer run: no behavior change.
- R3-S1, S2, S4, S5, S6, X1: fixed (e8344f0d). R3-S3: tech-debt (TD-140).

## Finish (2026-12-04)

- Container-backed tests: ran in every round (unix:///var/run/docker.sock); e2e targeted, full suite and E2E_REPEAT=2 green at b3f28c5f; round 3 changed no runtime behavior.
- Bazel `build --lockfile_mode=error //crates/... //plugins/...`: ok at b3f28c5f (last Cargo.toml change); Helm unittest not run in rounds 2–3 (`helm unittest` not installed; no deploy/helm change after round 1, where it passed).
- `just docs-build`: ok. Docs pages added or changed: `docs/content/integrations/forges/forgejo-oauth.md` (new), `docs/content/integrations/forges/_index.md`, `docs/content/operations/backup.md`, `docs/content/operations/oauth-grants.md`, `docs/content/operations/upgrades.md`, `docs/content/security/git-proxy.md`, `docs/content/using/setup.md`, `crates/df-plugins/docs/configuration.md`.
- Tech debt created: TD-140 (R3-S3).
- Backlog: DF-186, DF-187, DF-188, DF-189 created (state planned); DF-184 (MCP OAuth) already existed. Label `idea` not attached: the label ID in skill `backlog` does not exist in the workspace (labels are per task there); pending.
- Status: done.
