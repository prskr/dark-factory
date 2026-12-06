# Review log: mcp-oauth-servers

- BASE: 32f6dcea64b6e093f403dd97c003f35809f7f510
- Store: none
- Status: done
- Note: `bdef5288` ("WIP: commit some moving parts", `MODULE.bazel.lock`, `deploy/values-dev.yaml`) is the user's unrelated commit inside the range; reviewers ignore it, and it stays out of the change's squash.

## Round 1 (2026-12-05)

- Implementer iteration 1: `47a93498`, tasks 18/33, checks: fmt/clippy/machete/openspec/docs-build ok, `cargo deny` fails on pre-existing wasmtime-wasi-http advisories (RUSTSEC-2026-0629/0630/0631), Bazel build + 31/31 test targets ok; container tests ran (docker.sock), e2e not written.
- User decision: continue implementing before review. Implementer 1 stopped (repeated hand-backs); fresh implementer for iteration 2.
- Implementer iteration 2: `10a667c5`, `c7b491f7` (HEAD_1 = `c7b491f7`), tasks 33/33 (openspec), checks: fmt/clippy/machete/openspec/tech-debt ok, cargo nextest 7 crates ok, fake-acp-agent + df-e2e lib ok, `bazel test //... --lockfile_mode=error` 66/66, `just docs-build` ok, `just e2e-local` 116 ok; `cargo deny` fails only on pre-existing wasmtime-wasi-http advisories. Container tests: ran (docker.sock). Browser check by eye: not done (Playwright MCP down); covered by the 4 new e2e tests.
- Reviewed range: 32f6dcea...c7b491f7 (excluding `bdef5288`'s files)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| X1+P2 | Security+Spec | Blocking | `crates/df-orchestrator/src/outbound.rs:86`, `oauth/discovery.rs:158,481` | IP-literal hosts checked only with `is_public`, not `BlockedRanges` (NAT64, ALSO_BLOCKED, `gateway.blockedCidrs`); verifier: keep, confidence 8 | fix-now | open |
| P6 | Spec | Blocking | `crates/df-gateway-control/src/mcp_servers.rs:110-135` | server whose URL differs from the credential's resource still gets the token (tokens keyed by credential id, shared with a matching server) | fix-now | open |
| S2 | Standards | Blocking | `crates/df-gateway/src/mcp/report.rs:76` | `tokio::spawn` without owner; connect + RPC without timeout | fix-now | open |
| P1 | Spec | Blocking | `crates/df-gateway/src/mcp/client.rs:81` | OAuth 401 text lacks "; Dark Factory renews it if it can, call again in a minute"; tests, e2e and docs assert old text | fix-now | open |
| P3 | Spec | Blocking | `crates/df-orchestrator/src/oauth/discovery.rs:94` | transport errors from the entered authorization server shown at the URL field; test fakes non-production text | fix-now | open |
| P4 | Spec | Blocking | `crates/df-web/src/config_pages/credentials/mcp_oauth.rs:191` | client sub-fields not below the chosen option; secret outside fieldset, not indented | fix-now | open |
| P5 | Spec | Blocking | `crates/df-orchestrator/src/oauth.rs:265` | "rejected right after obtained" warning logs grant UUID, not credential name; warning and forge case untested | fix-now | open |
| P7 | Spec | Blocking | `crates/df-gateway/src/mcp/tests/call.rs` | untested: `tools/list` with `needs_authorization`, end of upstream sessions, no sandbox header + redaction, "Connected again during the session" | fix-now | open |
| P8 | Spec | Blocking | `crates/df-db/src/data_keys.rs:~281`, `catalog.rs:868` | data-key discard touch untested; "MCP credential as forge credential" not tested at project save; Forgejo expiry untested | fix-now | open |
| P9 | Spec | Blocking | `crates/dark-factory/src/mcp_reject_tests.rs` | two-replica test doesn't build B's snapshot/stream, no 1 s bound; gateway-level "next snapshot token used" untested | fix-now | open |
| P10 | Spec | Blocking | `docs/content/using/setup.md:44-60`, `integrations/forges/forgejo-oauth.md:90-100`, `using/mcp-servers.md` | docs still describe old behavior (kind table, pickers only tokens, `expired` path, credential reference row) | fix-now | open |
| S1 | Standards | Blocking | `docs/architecture.md` | not updated for moved `BlockedRanges`, `df_orchestrator::outbound`, `oauth::discovery/registration`, `df_core::oauth_connect` types, `df_db::catalog::mcp_oauth`, `OAuthConnector::store` removal | fix-now | open |
| S6 | Standards | P1 | `df-db catalog.rs:716`, `catalog/mcp_oauth.rs:120`, `df-gateway-control mcp_servers.rs:170`, `df-web credentials/mcp_oauth.rs:89`, `mcp_servers.rs:221` | five canonical-URL helpers that can disagree | fix-now | open |
| S3 | Standards | P1 | `crates/df-core/src/config.rs:359`, `deploy/helm/dark-factory/values.yaml:438` | `blockedCidrs` docs don't mention control-plane OAuth requests / start-up failure | fix-now | open |
| S4 | Standards | P1 | `crates/df-orchestrator/src/outbound/tests.rs:112` | `proxy_settings_child` mechanism name, passes silently | fix-now | open |
| S5 | Standards | P1 | `df-db catalog.rs:743`, `df-web mcp_servers.rs:418` | Avoid words "OAuth credential" in UI texts | fix-now | open |
| S7 | Standards | P1 | `crates/df-core/src/oauth_connect.rs:96` | client auth as `&'static str`, remapped by hand | fix-now | open |
| S8 | Standards | P1 | `crates/df-orchestrator/src/oauth/discovery.rs:40` | `Field` mirrors `DiscoveryField` | fix-now | open |
| S9 | Standards | P1 | `crates/df-orchestrator/src/oauth/connect.rs:137` | third `expires_in`→`expires_at` copy | fix-now | open |
| S10 | Standards | P1 | `crates/dark-factory/src/main.rs:526`, `oauth_connect.rs:37`, `lifecycle_events/client.rs:53` | `BlockedRanges`/`OutboundClients` built twice; lifecycle client hand-built | fix-now | open |
| S11 | Standards | P1 | `df-web credentials.rs:1072`, `mcp_servers.rs:681` | errors silently dropped (`.ok().flatten()`, `unwrap_or_default()`) | fix-now | open |
| S12 | Standards | P1 | `crates/df-db/src/mcp_servers.rs:44` | `sqlx::Error::Protocol(other.to_string())` mapping, file order | fix-now | open |
| S13 | Standards | P1 | `df-web oauth_connect.rs`, `credential_detail.rs`, `credentials.rs`, `catalog/oauth.rs`, `routing.rs` | ~10 `resource.is_some()` sites meaning "MCP server credential" | fix-now | open |
| P11 | Spec | P1 | `crates/df-gateway/src/mcp/mod.rs:154` | 401 dedup set not cleared on token change (D9) | fix-now | open |
| P12 | Spec | P1 | `credentials/mcp_oauth.rs:148` | whole Client fieldset gets error border; "Form on a phone" untested | fix-now | open |
| S17 | Standards | P1 | `crates/df-db/src/egress.rs`, `df-gateway-control/src/snapshot.rs` | TD-49 touched but not named in the proposal (TD-17, TD-51 already are) | fix-now (one Out-of-Scope line) | open |
| S14 | Standards | P3 | `crates/df-db/src/catalog/mcp_oauth.rs:23,197` | `ADMIN_ROLE` duplicated; admin rule in df-web and df-db | fix-now (cheap) | open |
| S15 | Standards | P3 | `crates/df-gateway-control/src/mcp_servers.rs:89` | `credentials`/`needs_authorization` names hide side effects | fix-now (cheap) | open |
| S16 | Standards | P3 | `oauth/discovery.rs:147`, `df-gateway/src/mcp/mod.rs:119` | private items before pub, constants after struct | fix-now (cheap) | open |
| N1 | Spec | P3 | `design.md`, e2e docstring | `registered_automatically` not in design Migration Plan/Impact; e2e docstring claims form coverage | fix-now (cheap) | open |

User decision: standing decision (fix blocking + P1 + cheap P2/P3, up to 5 rounds). Fix round 1 sent.

## Round 2 (2026-12-05)

- Implementer fix round 1: `9fb69ea8` (HEAD_2), tasks 33/33; claims all round-1 IDs fixed except S16 (half: discovery.rs order open). Checks: fmt/clippy/machete/openspec/docs-build ok, cargo nextest 10 crates 3692 ok (run before the last `url` dep removal + BUILD.bazel edit), bazel `//...` 65 ok + `df_gateway_control_test` fixed and rerun alone, 6 targeted e2e ok (full suite not rerun), `cargo deny` not rerun. Container tests: ran.
- Implementer notes to check: S5 UI texts now differ from the spec scenario texts; S10 lifecycle project client now honors `gateway.blockedCidrs`; P6 mechanism = empty `credential_ref` on mismatched server.
- Reviewed range: c7b491f7...9fb69ea8
- Round-1 rows: all fixed in `9fb69ea8` (reviewers confirmed) except S12 (moved into two `From` impls → S23), S16 (discovery.rs order open), S5 (reverted, see P16). Security: X1 fixed, 0 new findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P15 | Spec | Blocking | `crates/dark-factory/src/lifecycle_events/client.rs:77,107` | S10 made project lifecycle deliveries refuse `blockedCidrs`/NAT64/extra ranges and changed their timeout; no spec, docs say the opposite | revert to previous behavior (conservative; widening is a spec change for the user) | open |
| P16 | Spec | Blocking | `crates/df-db/src/catalog.rs:739`, `crates/df-web/src/config_pages/mcp_servers.rs:411` | S5 reworded UI texts that the spec scenarios fix verbatim | revert to spec texts; spec/glossary conflict left to the user | open |
| S18 | Standards | Blocking | `crates/df-gateway-control/Cargo.toml:31` | new dev-dep `df-orchestrator` (test-util) not in `docs/architecture.md` row | fix-now | open |
| S19 | Standards | Blocking | `crates/df-gateway/src/mcp/report.rs:87,104` | `lock().expect("lock")` on the call path | fix-now | open |
| S20 | Standards | Blocking | `crates/df-gateway/src/mcp/report.rs:86`, `main.rs:687` | `shutdown` never called in production; doc promises drain | fix-now | open |
| S21 | Standards | Blocking | `crates/df-web/src/config_pages/credentials/mcp_oauth.rs:159` | DOM-moving inline Alpine code; unused `x-ref` | fix-now | open |
| S22 | Standards | Blocking | `crates/df-orchestrator/src/oauth.rs:274` | `.ok().flatten()` drops error; second pool connection while tx holds row lock | fix-now | open |
| P13 | Spec | Blocking | `crates/df-orchestrator/src/oauth/discovery.rs:625` | registration request failures shown at "Client" instead of the URL field; untested | fix-now | open |
| P14 | Spec | Blocking | `crates/df-gateway/src/mcp/mod.rs:163` | dedup reset on "unknown token" lets old/new tokens re-report within a minute; test asserts the wrong behavior | fix-now | open |
| P17 | Spec | P1 | `docs/content/operations/backup.md:16` | lost data key: MCP server OAuth credentials not named | fix-now | open |
| S23 | Standards | P1 | `crates/df-db/src/data_keys.rs:65`, `oauth_clients.rs:40` | stringly `From<DbError>` with misleading variants (S12 residue) | fix-now | open |
| S24 | Standards | P1 | `crates/dark-factory/src/main.rs:526`, `lifecycle_events.rs:23` | OAuth takes its clients from the lifecycle `Delivery` | fix-now (with P15) | open |
| S25 | Standards | P1 | `crates/df-gateway/src/mcp/report/tests.rs:188` | hand-written log capture; `df_telemetry::testing::capture` exists | fix-now | open |
| S26 | Standards | P3 | `crates/dark-factory/src/lifecycle_events.rs:26` | non-test `Default` with `expect`, test-only use | fix-now (cheap) | open |
| S27 | Standards | P3 | `df-db catalog.rs:716`, `mcp_oauth.rs:5`, `df-web mcp_servers.rs:223`, `credentials/mcp_oauth.rs:7` | `canonical_of` aliased to `canonical` | fix-now (cheap) | open |
| S28 | Standards | P3 | `crates/df-db/src/oauth_clients.rs:55-90` | second `impl TokenEndpointAuth`, duplicated auth strings | fix-now (cheap) | open |
| S12, S16 | Standards | P1 | see round 1 | not fully fixed | fix-now | open |

User decision: standing decision. Orchestrator decisions for P15/P16 (no user available): take the conservative option that keeps the specs as written; flagged in the final report. Fix round 2 sent.

## Round 3 (2026-12-05)

- Implementer fix round 2: `cb878027` (HEAD_3), tasks 33/33; claims all round-2 IDs fixed. Checks: fmt/clippy/machete/openspec/docs-build ok, nextest 7 crates 3369 ok, full `bazel test //...` 66/66 (4 targets rerun after a full disk), full `just e2e-local` ok. Container tests: ran. Untested beyond existing suites: S19, S22, S23, S26, S28. Deviation: S24 `oauth_grants` builds and returns the `OutboundClients` (serve at the 100-line limit).
- Reviewed range: 9fb69ea8...cb878027
- Round-2 rows fixed in `cb878027`: P14, P16, P17, S12, S18, S19, S20, S22, S25–S28; partly: P13 (→P20), P15 (→P19/S33), S16 (mod.rs order →S35), S21 (→S29/S30), S23 (→S31), S24 (→S32). Security: X1 still fixed, 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P19+S33 | Spec+Standards | Blocking | `crates/dark-factory/src/lifecycle_events/client.rs:53-56,81-84,101` | lifecycle resolver refuses ALSO_BLOCKED (NAT64, multicast, 0/8) but the literal check only `is_public`; docs don't list the ranges | keep stricter `BlockedRanges::default()` for both (event-subscriptions spec lists a minimum set), document ranges; orchestrator decision, flagged | open |
| P20 | Spec | Blocking | `crates/df-orchestrator/src/oauth/discovery.rs:91` | `RegistrationFailed` (HTTP error) at "Client"; spec puts only a missing registration endpoint there | follow spec: URL field | open |
| S29 | Standards | Blocking | `crates/df-web/scripts/mcp-sub-fields.ts:13` | script builds element IDs | fix-now | open |
| S30 | Standards | Blocking | `crates/df-web/scripts/mcp-sub-fields.ts` | no `script_source` test | fix-now | open |
| S31 | Standards | Blocking | `crates/df-db/src/data_keys.rs:40`, `oauth_clients.rs:23`, `catalog/oauth.rs:107` | `Db(sqlx::Error)` and `Database(DbError)` twice; `From<OAuthStoreError> for DbError` flattens `Database` to `InvalidData` | fix-now | open |
| S32 | Standards | Blocking | `crates/dark-factory/src/main.rs:148,176-202` | `oauth_grants` returns a 4-tuple incl. outbound clients | fix-now (named struct) | open |
| S34 | Standards | Blocking | `crates/dark-factory/src/lifecycle_events/client.rs:190` | test makes a real internet connection | fix-now | open |
| S35 | Standards | Blocking | `crates/df-gateway/src/mcp/mod.rs:104-114` | constants/private fn order | fix-now | open |
| S36 | Standards | P1 | `crates/df-gateway/src/mcp/report.rs:553,574` | poisoned-lock branches inconsistent/untested | fix-now (`unwrap_or_else(PoisonError::into_inner)`) | open |
| S37 | Standards | P1 | `crates/df-orchestrator/src/oauth.rs:~282` | warning lacks credential id field | fix-now | open |
| S38 | Standards | P1 | `docs/content/operations/backup.md:16` | glossary term, client credentials "saved again" | fix-now | open |

User decision: standing decision. Fix round 3 sent.

## Round 4 (2026-12-05)

- Implementer fix round 3: `1d3b3840` (HEAD_4), tasks 33/33; claims all round-3 IDs fixed. Beyond the list: project-subscription save check in df-web uses `allows_literal`; `literal_host_is_public` removed from df-core. Checks: fmt/clippy/machete/openspec/docs-build ok, nextest 7 crates 3372 ok, full `bazel test //...` 66/66, full `just e2e-local` ok. Container tests: ran.
- Reviewed range: cb878027...1d3b3840
- Round-3 rows: all fixed in `1d3b3840` (P19/S33, P20, S29–S32, S34–S38). Extra changes (df-web save check via `allows_literal`, removal of `literal_host_is_public`) accepted by all axes. Security: X1 still fixed, 0 findings.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S40+P21 | Standards+Spec | Blocking | `crates/df-web/src/project_subscriptions.rs:121-124` | save error text names only loopback/private/link-local; no save test for the extra ranges (spec doesn't fix the text) | fix-now | open |
| S42 | Standards | P1 | `crates/dark-factory/src/lifecycle_events/client.rs:77-80` | `literal_allowed` middle man | fix-now | open |
| S43+P22 | Standards+Spec | P1 | `openspec/changes/mcp-oauth-servers/design.md:90,92`, `tasks.md:10` | name the removed `literal_host_is_public` | fix-now | open |
| S41 | Standards | P3 | `crates/dark-factory/src/main.rs`, `crates/df-db/src/oauth_grants.rs:171` | TD-17/TD-139 files touched without mention | recorded here: TD-17 (shutdown grace) and TD-139 (`refresh_due` LIMIT) are unaffected by the hunks; no code change | cosmetic |

User decision: standing decision. Fix round 4 sent.

## Round 5 (2026-12-05)

- Implementer fix round 4: `540c24c7` (HEAD_5), tasks 33/33. Checks: fmt/clippy ok, nextest df-web + dark-factory 1452 ok, bazel df-web + dark-factory ok, docs-build ok, openspec validate ok. Container tests: ran.
- Reviewed range: 1d3b3840...540c24c7: checked by the orchestrator (23 lines: one error text + its test case, one deleted forwarding method, two artifact lines; does exactly the three fix-list items). Deviation from the skill rule (not all test code), justified by size; no reviewers run.
- Round-4 rows: S40+P21, S42, S43+P22 fixed (`540c24c7`); S41 cosmetic.

## Final status

- Every row of rounds 1–4 is `fixed` (round 1 → `9fb69ea8`, with S12/S16 completed in `cb878027`/`1d3b3840`; round 2 → `cb878027`, with P13/P15/S21/S23/S24 completed in `1d3b3840`; round 3 → `1d3b3840`; round 4 → `540c24c7`), except S41 (cosmetic, recorded in round 4). No rejected findings. No P2 left, so no tech-debt entries.
- Finish checks (orchestrator, at `540c24c7`): `bazel build --lockfile_mode=error //crates/... //plugins/...` ok; `just docs-build` ok. Full `bazel test //...` and full `just e2e-local` last ran green at `1d3b3840` (implementer); round 4 changed only an error text, a forwarding method and artifacts.
- Known, not part of this change: `cargo deny check` fails on wasmtime-wasi-http 51.0.0 advisories (RUSTSEC-2026-0629/0630/0631).
- Orchestrator decisions taken while the user was away (to confirm): P15/P19 lifecycle deliveries keep `BlockedRanges::default()` (stricter than before: NAT64, multicast, `0/8`), not `gateway.blockedCidrs`; P16 UI keeps the spec-fixed texts with the Avoid word "OAuth credential" (spec wording change is the user's call); P20 registration HTTP errors at "MCP server URL" per spec.
- Open for the user: Kaneo `idea` tasks for the "backlog (proposed at archive)" items of the proposal (needs approval); squash of the `wip(mcp-oauth-servers)` commits (commit `bdef5288` of the user sits inside the range).
- TD created: none. TD deleted: TD-140.
- Status: done

Standing user decision (2026-12-05, user away): run up to 5 review/fix rounds without the gate question; fix blocking + P1, and also cheap P2 in touched code ("rather fix more than less", code quality matters). Remaining P2 become tech-debt drafts; Kaneo tasks, TD files and the squash wait for the user's approval.
