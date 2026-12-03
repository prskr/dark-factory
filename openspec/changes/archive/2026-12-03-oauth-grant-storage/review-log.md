# Review log: oauth-grant-storage

- BASE: d15da64a1dce3461f24d2e837fd7a46cb804c85a
- Store: none
- Status: done

Preflight notes: TD-17 named out of scope (0c29cc3b). That commit changed `proposal.md` after `design-boards.md`; the edit adds no UI scope, so `/prepare-change` was not rerun. Container socket: `/var/run/docker.sock`.

## Round 1 (2026-12-03)

- Implementer: ed607700 (+ 5218cb7f ticks), tasks 30/30, checks fmt/clippy/machete/deny/openspec validate/check-crates/docs-build/helm-unittest/bazel build+test ok, container tests ran (none skipped); no browser check of 8.1 (df-web assets missing)
- HEAD_1: 5218cb7f
- Reviewed range: d15da64a...5218cb7f
- Security: no findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-orchestrator/src/oauth.rs:208` | `PlainHttpRefused` skips the valid-token fallback (spec: Refresh before use, Renewal margin) | fix-now | fixed (401a27d8) |
| S3 | Standards | Blocking | `crates/df-db/src/data_keys.rs:116,149` | tokio Mutex held across DB and secret store awaits | fix-now | fixed (401a27d8) |
| S1+P3 | Standards+Spec | Blocking | `crates/df-orchestrator/src/oauth/sweep/tests.rs:94` | real-clock sleep in sweep test; task 6.6 asks paused time | fix-now | fixed (401a27d8) |
| S2 | Standards | Blocking | `crates/df-orchestrator/src/oauth/tests.rs:67,433` | refresh-once tests rely on 100 ms delay, not `wait_for_lock_wait` | fix-now | fixed (401a27d8) |
| P4 | Spec | Blocking | `deploy/helm/dark-factory/tests/instance_config_test.yaml:240` | no assertion that no Secret `df-db-key-1` renders | fix-now | fixed (1ba1412b, via P9) |
| P6 | Spec | Blocking | `docs/content/operations/oauth-grants.md:28`, `docs/content/using/setup.md` | docs describe connect flows not built | fix-now | fixed (1ba1412b, via P10) |
| P2 | Spec | P1 | `crates/df-orchestrator/src/oauth.rs:226` | `refresh_rejected` lock timeout untested | fix-now | fixed (401a27d8) |
| P7 | Spec | P1 | migration `:27` | resource CHECK untested (fragment, scheme) | fix-now | fixed (401a27d8) |
| P5 | Spec | P1 | `crates/df-db/src/catalog.rs:508`, `crates/df-web/src/config_pages/credentials.rs:615` | kind-change refusal / edit 404 not in spec | fix-now (spec + D10) | fixed (401a27d8) |
| P8 | Spec | P1 | `deploy/helm/dark-factory/templates/configmap.yaml:87` | task 9.1/D11 say `_helpers.tpl` | fix-now (wording) | fixed (401a27d8) |
| S4 | Standards | P1 | `oauth.rs:291`, `oauth/credential.rs:92,97`, docs, `credentials.rs:531` | glossary _Avoid_ "OAuth token" | fix-now | fixed (401a27d8, rest 1ba1412b) |
| S5 | Standards | P1 | `crates/df-core/src/sealed/tests.rs:169,222` | test names | fix-now | fixed (401a27d8) |
| S7 | Standards | P1 | `config/data_key.rs:20`, `values.yaml:259` | TD-34 list lacks `dataKey` | fix-now | fixed (401a27d8) |
| S9 | Standards | P1 | `crates/df-db/src/oauth_grants.rs:25` | `LOCK_TIMEOUT` belongs next to `REQUEST_TIMEOUT` | fix-now | fixed (401a27d8) |
| S12 | Standards | P1 | `crates/df-db/src/data_keys.rs:428` | fabricated `sqlx::Error::Protocol` | fix-now | fixed (401a27d8) |
| S15 | Standards | P1 | `crates/df-plugins/src/auth/github_app.rs:113` | impossible-case error path | fix-now | fixed (401a27d8) |
| S6 | Standards | P3 | several | item order, `grant_of` placement | fix-now (user) | fixed (401a27d8) |
| S10 | Standards | P3 | `crates/df-db/src/oauth_grants.rs:261` | sweep margin duplicated SQL/Rust | fix-now (user: rule in Rust) | fixed (401a27d8) |
| S11 | Standards | P3 | several | small duplications | fix-now (user) | fixed (401a27d8) |
| S13 | Standards | P3 | `data_keys.rs`, `endpoint.rs` | tuple clump, names `Use`/`Wire` | fix-now (user) | fixed (401a27d8) |
| S14 | Standards | P3 | `crates/df-web` credentials | repeated `kind == OAuth` | fix-now (user: predicate function) | fixed (401a27d8) |
| S16 | Standards | P3 | `oauth.rs:168`, `sweep.rs:39` | public test-only builders | — | cosmetic |
| S8 | Standards | Rejected | forge.rs, egress.rs, values | TD entries in touched files | — | rejected (hunks are test code/wiring, unrelated to entries) |

User decision: Blocking + P1 + S6, S10 (keep the rule in Rust), S11, S13, S14 (predicate function).

## Round 2 (2026-12-03)

- Implementer: 401a27d8 (fix round 1), tasks 30/30, checks all ok, container tests ran (none skipped)
- HEAD_2: 401a27d8
- Reviewed range: 5218cb7f...401a27d8
- Security: no findings
- Round-1 rows: all fix-now rows fixed (401a27d8) except P4 (gap, see P9) and P6 (partial, see P10)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P9 | Spec | Blocking | `deploy/helm/dark-factory/tests/instance_config_test.yaml:248` | "no Secret df-db-key-1 in any template" limited by suite `templates:` list; a new template file rendering it passes | fix-now | fixed (1ba1412b) |
| P10 | Spec | Blocking | `docs/content/operations/oauth-grants.md:89,115,141,146` | still tells operators to "connect again", which this version cannot do | fix-now | fixed (1ba1412b) |
| S17 | Standards | P1 | `crates/df-core/src/renewal.rs:25` | private `capped_margin` between public fns | fix-now | fixed (1ba1412b) |
| S18 | Standards | P1 | `crates/df-core/src/seams.rs:629`, `crates/df-web/src/config_pages.rs:553` | `is_connected_by_flow` merges "form doesn't create" and "no picker accepts yet" | fix-now | fixed (1ba1412b) |
| S19 | Standards | P1 | `design.md:373` vs `crates/df-db/src/catalog.rs:509` | D10 says the predicate names the rule once; catalog still compares strings | fix-now | fixed (1ba1412b) |
| S20 | Standards | P1 | `docs/tech-debt/TD-34.md:5,17` | `values.schema.json` not in paths; Fix line lacks `dataKey` | fix-now | fixed (1ba1412b) |
| S4r | Standards | P1 | `design.md:266` | "no-expiry OAuth token" (_Avoid_ word) | fix-now | fixed (1ba1412b) |
| P11 | Spec | P1 | `specs/configuration-management/spec.md:7` | blank line before scenario removed | fix-now | fixed (1ba1412b) |
| P12 | Spec | P1 | `tasks.md:41` | task 6.2 still describes plain-HTTP as an error for a valid grant | fix-now | fixed (1ba1412b) |
| P13 | Spec | P2 | `crates/df-db/src/oauth_grants.rs` `refresh_due` | no SQL LIMIT: loads every grant expiring within 15 min, filters in Rust; matters with many grants expiring in one window | tech-debt | tech-debt (TD-139) |
| P14 | Spec | Rejected | `oauth/tests.rs:437` | "lock-timeout test waits 12 s" | — | rejected (fixture sets 300 ms lock timeout, `oauth/fixture.rs:113`) |

User decision: Blocking + P1 (P9, P10, S17, S18, S19, S20, S4r, P11, P12 fix-now; P13 tech debt at finish).

## Round 3 (2026-12-03)

- Implementer: 1ba1412b (fix round 2), tasks 30/30, checks fmt/clippy/openspec/tech-debt/docs-build/helm-unittest/cargo tests ok (machete, deny, Bazel not rerun: no dependency change), container tests ran
- HEAD_3: 1ba1412b
- Reviewed range: 401a27d8...1ba1412b
- Security: no findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P15 | Spec | Blocking | `docs/content/operations/oauth-grants.md:91` | says grants without a known expiry stay on their key; `refresh_rejected` refreshes and re-encrypts them after a `401` | fix-now | fixed (af65cab9) |
| S21 | Standards | P3 | `docs/content/operations/oauth-grants.md:117` | "not connected" vs glossary "needs authorization" (state comes with changes 5/6; docs match code) | — | cosmetic |

User decision: fix P15, then finish.

## Round 4 (2026-12-03)

- Implementer: af65cab9 (fix round 3), docs only, `just docs-build` ok
- Reviewed range: 1ba1412b...af65cab9, checked by the orchestrator (4-line docs change matching P15)

## Finish (2026-12-03)

- Container tests: ran in every round (`/var/run/docker.sock`), none skipped
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` ok
- Docs: `just docs-build` ok; pages added or changed: `docs/content/operations/oauth-grants.md` (new), `operations/secret-stores.md`, `operations/backup.md`, `operations/upgrades.md`, `operations/troubleshooting.md`, `security/_index.md`, `database.md`, `using/setup.md`, `deploy/helm/dark-factory/README.md`
- Tech debt created: TD-139
- Backlog follow-ups (FIPS build; changes 5 and 6): proposed at archive, per tasks.md "Workflow follow-up"
