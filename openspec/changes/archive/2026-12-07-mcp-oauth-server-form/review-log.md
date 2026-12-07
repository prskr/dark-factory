# Review log: mcp-oauth-server-form

- BASE: 324a8fc18619d480da9bc137b43ea9b6e74521fd
- Store: none
- Status: done

## Round 1 (2026-12-07)

- Implementer: 023a1d7d, 6c259ea2 (HEAD_1), tasks 18/19 (5.1 open: `cargo deny` advisories RUSTSEC-2026-0649/0650 in serde_json 1.0.154, present before the change; fixed by serde_json >= 1.0.157), checks: fmt, clippy, machete, nextest (2981 passed), openspec validate, docs build, Bazel build and tests of the touched crates, `just e2e-local` pass; container tests ran (`/var/run/docker.sock`)
- Reviewed range: 324a8fc1...6c259ea2
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-web/src/config_pages/credential_detail.rs:158`, `credentials.rs:977` | Ownership decided by the client's `resource`; after the migration deletes automatic clients an owned reference shows "Edit" and its edit is not refused | fix-now | fixed (9da68b69) |
| P2 | Spec | Blocking | `crates/df-web/src/oauth_connect.rs:431`, `config_pages/mcp_servers.rs:629` | "Connected" toast never shown on `/mcp-servers`; it leaks to a later credential page | fix-now | fixed (9da68b69) |
| P3 | Spec | Blocking | `crates/df-web/src/config_pages/mcp_servers.rs:699, 301` | Connect from the server form lands on the list, spec says the form | fix-now: spec and docs say the list | fixed (9da68b69) |
| T5.1 | Spec | Blocking | `Cargo.lock` | Task 5.1 open: `cargo deny` advisories in serde_json 1.0.154 (pre-existing) | fix-now: serde_json 1.0.157 | fixed (6f6618ad) |
| P4 | Spec | Blocking | `crates/df-db/src/catalog.rs:208` | FK-violation branch of the credential delete untested (task 2.3) | fix-now | fixed (9da68b69, branch removed: row lock suffices) |
| S11 | Standards | P1 | `crates/df-web/src/config_pages/mcp_servers.rs:429, 544` | Duplicate `ConnectRefusal` ID when the form modal opens over the list | fix-now | fixed (9da68b69) |
| P5+S6 | Spec, Standards | P1 | `mcp_servers.rs:124`, `credentials.rs:1149`, `mcp_servers/oauth.rs:417` | UUID v7 vs D1 "v4" in design and comments | fix-now | fixed (9da68b69) |
| P6 | Spec | P1 | `design.md` D9, `crates/df-e2e/src/bin/setup.rs`, `docs/content/integrations/forges/forgejo-oauth.md` | D9 and setup comment stale, unused placeholder application | fix-now | fixed (9da68b69) |
| P7 | Spec | P1 | `crates/df-web/src/oauth_connect/tests.rs:745` | "Mix-up" test asserts the `iss` refusal, not the scenario | fix-now | fixed (9da68b69) |
| S13 | Standards | P1 | `crates/df-web/src/oauth_connect.rs:321`, 4 docs pages | "credential" instead of "credential reference" | fix-now | fixed (9da68b69) |
| S8 | Standards | P1 | `crates/df-db/src/catalog.rs:750` | MCP server refusal not pluralized; plural logic triplicated | fix-now | fixed (9da68b69) |
| S1 | Standards | P1 | `crates/df-web/src/config_pages/credentials.rs:1002, 1146` | Consts between handlers | fix-now | fixed (9da68b69) |
| S2 | Standards | P1 | `crates/df-db/src/catalog.rs:29` | `ADMIN_ROLE` only used by df-web, placed between `use` lines | fix-now | fixed (9da68b69) |
| S3 | Standards | P1 | `crates/df-db/src/mcp_servers.rs:410`, `credential_detail.rs:154` | Public items after private helpers | fix-now | fixed (9da68b69) |
| S4 | Standards | P1 | `crates/fake-acp-agent/src/mcp_upstream/oauth.rs:97` | Consts after a type | fix-now | fixed (9da68b69) |
| S5 | Standards | P1 | `credentials.rs:1152`, `mcp_servers/oauth.rs:419`, `credentials.rs:946`, `mcp_servers.rs:680` | `new_id`/`new_credential_id`, `START_AGAIN`, `new_redirect_uri` duplicated | fix-now | fixed (9da68b69) |
| S7 | Standards | P1 | `crates/df-db/src/mcp_servers.rs:343` | Inline copy of `changed_meanwhile()` | fix-now | fixed (9da68b69) |
| S9 | Standards | P1 | `credentials.rs:1146`, `crates/df-db/src/catalog.rs:632` | `KIND_FIXED` defined in df-web and df-db | fix-now | fixed (9da68b69) |
| S10 | Standards | P1 | `crates/df-e2e/tests/mcp_oauth.rs:27` | Copy of `owned_credential_name` | fix-now | fixed (9da68b69) |
| S12 | Standards | P1 | `mcp_servers/oauth.rs:221`, `mcp_servers.rs:412` | String compares instead of `is_oauth()` | fix-now | fixed (9da68b69) |
| S14 | Standards | P1 | `crates/df-web/src/config_pages/credential_detail.rs:104` | `owner_line` repeats `edit_server_button`'s modal call | fix-now (user moved from P3) | fixed (9da68b69) |

User decision: Fix blocking + P1, S14 moved from P3 to P1; P3 resolved as "Connect from the form returns to the server list" (spec, docs, code).

## Round 2 (2026-12-07)

- Implementer: 6f6618ad, 9da68b69 (HEAD_2), tasks 19/19, checks: fmt, clippy, machete, deny, openspec validate, docs build, nextest --workspace with containers (4920 passed; 2 flaky under load in untouched crates `df-test-postgres` and `factory-agent`, pass alone), Bazel build and `bazel test //...`, `just e2e-local` pass; no container test skipped
- Reviewed range: 6c259ea2...9da68b69
- Security: 0 findings. Ledger check: every round 1 finding confirmed fixed by the Standards and Spec reviewers.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P3 | Spec | Blocking | `docs/content/integrations/forges/forgejo-oauth.md:124` | Troubleshooting table lacks the "another credential reference" callback refusal | fix-now | fixed (3be3950c) |
| R2-P1 | Spec | P1 | `design.md` D6, `tasks.md` 2.3 | Describe the removed FK-to-"in use" mapping | fix-now | fixed (3be3950c) |
| R2-P2 | Spec | P1 | `tasks.md` 3.3 | "the page as `return_to`" stale after the P3 decision | fix-now | fixed (3be3950c) |
| R2-S1 | Standards | P1 | `crates/df-web/src/oauth_connect.rs:44` | `take_toast` between constants | fix-now | fixed (3be3950c) |
| R2-S2 | Standards | P1 | `crates/df-web/src/config_pages/mcp_servers.rs:41` | `tower_sessions` import in the `crate::` group | fix-now | fixed (3be3950c) |
| R2-S3 | Standards | P1 | `crates/df-web/src/oauth_connect/tests.rs:792` | Repeats the state extraction of `start_with_url` | fix-now | fixed (3be3950c) |
| R2-S4 | Standards | P1 | `crates/df-e2e/tests/mcp_oauth.rs:27` | Middle-man wrapper of `owned_credential_name` | fix-now | fixed (3be3950c) |
| R2-S5 | Standards | P1 | `crates/df-web/src/config_pages/credential_detail.rs:102` | `edit_server_button` without doc comment | fix-now | fixed (3be3950c) |
| R2-S6 | Standards | P1 | `docs/content/using/mcp-servers.md:102` | "the credential's own page" (glossary) | fix-now | fixed (3be3950c) |
| R2-S7 | Standards | P3 | `deploy/e2e/e2e-local.sh:363` | File of TD-137 touched without mention; entry still matches | none | cosmetic |

User decision: Fix blocking + P1.

## Round 3 (2026-12-07)

- Implementer: 3be3950c (HEAD_3), tasks 19/19, checks: fmt, clippy, nextest df-web and df-e2e with containers (1446 passed), openspec validate, docs build pass; no e2e run (only a wrapper call changed in `df-e2e`)
- Reviewed range: 9da68b69...3be3950c, checked by the orchestrator: 25 lines added, 29 removed; production hunks are a constant block moved, an import regrouped and a doc comment; the docs row, design D6 and task texts match the fix list. No reviewer run.

## Finish (2026-12-07)

- Container tests: ran in every round (`/var/run/docker.sock`), none skipped
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` passes (`Cargo.lock` changed in 6f6618ad)
- Docs: `just docs-build` passes; pages changed: `docs/content/integrations/forges/forgejo-oauth.md`, `docs/content/operations/oauth-grants.md`, `docs/content/security/mcp-endpoint.md`, `docs/content/using/mcp-servers.md`, `docs/content/using/setup.md`
- Tech debt: none (no P2 findings)
- Deferred work: the proposal's follow-ups are proposed at archive (tasks.md, "Workflow follow-up"); DF-195 created during the design
