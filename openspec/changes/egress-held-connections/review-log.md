# Review log: egress-held-connections

- BASE: 134d615c2e91a9b6204562358825c5fc6d5e6bde
- Store: none
- Status: done
- Design: none needed (`design-boards.md`)
- DOCKER_HOST: unix:///var/run/docker.sock (OrbStack)

## Round 1 (2026-12-11)

- Implementer: fa68d1aa (commits b2408f79, 78c60e70, fa68d1aa), tasks 13/14 (6.1 open: Bazel tests not run yet), checks fmt/clippy/machete ok; cargo tests 3365/3368, the 3 failures were missing wasm test plugins (orchestrator built them: `dark-factory` 85/85 ok); container tests ran (OrbStack)
- Orchestrator checks (implementer sandbox had no network): `pnpm install --frozen-lockfile` ok, `cargo deny check` ok, docs build ok, e2e `held_connections` 2/2 ok; full e2e suite running
- Reviewed range: 134d615c...fa68d1aa
- Unverified implementer claims: deny rule create/delete already published `egress_policy` before this change; existing e2e tests that expect immediate 403s now see a hold first
- Security: 0 findings (find mode); no verify step needed

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1, P1 | Standards, Spec | P1 | `crates/df-e2e/tests/held_connections.rs:131-151` | Denial e2e starts its timer after the deny click and the hidden-button wait; the final `elapsed < DENY_BOUND` is near-vacuous; the client's 403 itself is not checked | fix-now | fixed (bc11a2d8 timer; 84f71c23 deadline; 403 part rejected in round 2) |
| P2 | Spec | P1 | `crates/df-e2e/tests/ui.rs:1290-1375` | `traffic_page_pauses_resizes_and_opens_details` waits for denied events that now come only after each 60 s hold (twice); the comments still describe once-a-second denials | fix-now | fixed (bc11a2d8) |
| S7 | Standards | P1 | `crates/df-gateway/src/proxy.rs` | `"not-allowlisted"` literal grows from 2 to 7 uses in proxy.rs (TD-49) | fix-now | fixed (bc11a2d8) |
| S3 | Standards | P1 | `crates/df-e2e/tests/held_connections.rs:29` | `rows()` browser helper in a test file (the e2e skill: shared helpers in `src/`); `ui.rs` has its own `rows` | fix-now | fixed (bc11a2d8) |
| S4-S6, S8-S13 | Standards | P3 | TD-17, 20, 34, 71, 85, 86, 97, 99, 127 paths | Files of existing TD entries touched without mentioning the entry; none is worsened (`holdSeconds` default 60 in chart and config) | cosmetic | cosmetic |
| S2 | Standards | Rejected | `crates/df-e2e/tests/held_connections.rs:35,111` | Immediate `.count()` after navigation | rejected (rows are server-rendered with the page, as `ui.rs` relies on; a 0 count is the asserted state) | rejected |

User decision: Fix blocking + P1 (S1+P1, P2, S7, S3)

## Round 2 (2026-12-11)

- Implementer: bc11a2d8 (fix round 1: S1+P1, P2, S7, S3), tasks 13/14 (6.1 open), checks fmt/clippy/machete ok, `df-e2e` builds; `df-gateway` `inference` 92/92 and `proxy` 52/52 on rerun (2 timing tests failed once under the load of the parallel e2e run); e2e not run by the implementer
- Process note: the implementer edited `browser.rs` and `ui.rs` with python snippets instead of the edit tool (AGENTS.md); the diff is reviewed as usual
- S7 note: only one `"not-allowlisted"` literal was left in `proxy.rs`; it now uses `policy::Denial::NotAllowlisted.reason()`
- Reviewed range: fa68d1aa...bc11a2d8 (Standards, Spec, Security)
- Ledger check (all three reviewers): P2 fixed, S7 fixed, S3 fixed; S1+P1 not fixed. Security: 0 findings. No new findings.
- Orchestrator verification of S1+P1: (a) "the client's 403 is not asserted": the gateway records the denied event together with its 403 answer (D1), and the client-side 403 on a refusal during the hold is asserted by `proxy/tests/held.rs::a_refusal_that_arrives_during_the_hold_ends_it_at_once`; (b) valid: the e2e test checks for no event before it navigates to the inbox, but not that the hold is still running at the click, so a hold that ran out on its own during navigation would also produce the blocked event

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S1+P1 (a) | Standards, Spec | Rejected | `held_connections.rs` | The e2e test does not assert the client's 403 | rejected (the denied event is recorded with the 403; client-side 403 asserted in `held.rs:218`) | rejected |
| S1+P1 (b) | Spec | P1 | `crates/df-e2e/tests/held_connections.rs:106-122` | The test does not show the hold is still running at the deny click | fix-now | fixed (84f71c23, via P3) |

User decision: Fix P1 (S1+P1 (b))

## Round 3 (2026-12-11)

- Full e2e suite (started before the fix rounds, at fa68d1aa): 124 tests ok, rc=0
- Implementer: b7fe4351 (fix round 2: S1+P1 (b)), `NetworkRequest.held_until` in `df-e2e` with regenerated `.sqlx/`, fmt/clippy/machete ok, `df-e2e` builds; e2e not run by the implementer
- Reviewed range: bc11a2d8...b7fe4351 (+21/-4 test code plus one `.sqlx` file): Standards and Spec; Security: not run (test code and sqlx metadata only)
- e2e rerun of the changed tests (`the_hold`, `traffic_page_pauses_resizes_and_opens_details`) at b7fe4351: 3/3 ok (traffic page test 12.7 s)
- Ledger check: Standards: S1+P1 (b) fixed, 0 findings. Spec: S1+P1 (b) not fixed, P3 (major).
- Orchestrator verification of P3: confirmed. `extend_hold` stores `GREATEST(held_until, new)` (`crates/df-db/src/network_access.rs`), so a retry held after the original hold ran out moves the deadline the test reads after the event.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P3 (= S1+P1 (b)) | Spec | Blocking | `crates/df-e2e/tests/held_connections.rs:125-134` | `held_until` is read after the blocked event and can have moved forward by a later held retry; the test then does not prove the denial ended the original hold | fix-now | fixed (84f71c23) |

User decision: Fix blocking (P3), fix round 3

## Round 4 (2026-12-11)

- Fix round 3 launch failed twice (pi upgraded from 1.8.0 to 1.9.0 under the running session); resumed after a pi restart
- Implementer: 84f71c23 (fix round 3: P3), fmt/clippy/machete ok, `df-e2e` builds
- Reviewed range: b7fe4351...84f71c23 (+14/-7 test code, one line over the orchestrator-check limit): Spec reviewer; Security: not run (test only)
- Ledger check: P3 fixed; 0 new findings
- e2e rerun of `the_hold` at 84f71c23: 2/2 ok

## Finish (2026-12-11)

- Tasks: 14/14 (6.1 ticked by the orchestrator after the Bazel tests; the "open: e2e" note on 5.1 removed after the e2e runs)
- Container tests: ran with OrbStack (`df-db`, `df-gateway-control`, `df-web`, `dark-factory`; e2e full suite 124/124 at fa68d1aa, changed e2e tests rerun at b7fe4351 and 84f71c23)
- Bazel: `bazel --bazelrc=.bazelrc.agents test //crates/df-gateway/... //crates/df-gateway-control/... //crates/df-db/... //crates/df-web/... //crates/df-core/...` with `DOCKER_HOST`: 11/11 pass. No `Cargo.toml`/`Cargo.lock`/Bazel file changed, so no `--lockfile_mode=error` build
- `cargo deny check` ok; docs build ok. Docs changed: `docs/content/using/network-access.md`, `docs/content/security/egress-gateway.md`, `deploy/helm/dark-factory/README.md`, `design/egress.md`
- Tech debt: none created (no P2 findings); TD-72 fixed and deleted by the change
- Backlog tasks not created (Kaneo not connected): "Push notification when the gateway holds a connection" (proposal, Out of Scope)
- Rounds: 4 reviews, 3 fix rounds. Fixed: S1+P1, P2, S7, S3, S1+P1 (b), P3. Cosmetic: S4-S6, S8-S13. Rejected: S2, S1+P1 (a)
