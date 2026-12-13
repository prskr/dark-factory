# Review log: private-health-port

- BASE: bf91cb093f256589a93dfd19f3e94e0d40e21107
- Store: none
- Design: none needed (user decision 2026-12-12: the only `df-web` task moves the probe routes into `health_router`, no UI)
- Status: done
- Tech debt created: TD-142
- Backlog follow-ups: none (the out-of-scope items are rejected alternatives, not deferred work)

## Round 1 (2026-12-12)

- Implementer: 5d5e16eb, tasks 22/22 (1.3 and 5.1 with "open:" notes), checks fmt/clippy/machete/openspec/tech-debt/docs-build/Helm ok; nextest 4187 passed, 16 failed (all `dark-factory`, forgejo wasm plugin not built), container tests ran (docker)
- Check fix: wasm plugins built with the rustup toolchain's cargo; `cargo nextest run -p dark-factory --all-features` 88 passed, 0 failed, 2 skipped (incl. `serve_runs_the_agent_port_next_to_the_ui_port`). No commit; the 16 failures were missing/stale wasm plugins.
- Reviewed range: bf91cb09...5d5e16eb
- Security: 0 findings (no verify step needed)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `deploy/helm/dark-factory/templates/_helpers.tpl:417` | `checkHealthPort` ignores `telemetry.metrics.port` | fix-now | fixed (873d5d1f) |
| P4a | Spec/Orchestrator | Blocking | `crates/df-db/src/outbox/dispatcher.rs:373` | `release` clears lease and decrements attempts without checking the lease is still this dispatcher's (race with a new leader after lease expiry) | fix-now | fixed (873d5d1f) |
| P2 | Spec | Blocking | `deploy/helm/dark-factory/tests/control_plane_test.yaml:361` | NetworkPolicy scenario tested only with `allowAll` and on one rule per policy | fix-now | fixed (873d5d1f) |
| P9 | Spec | Blocking | `docs/content/security/_index.md:170`, `troubleshooting.md:40` | Task 5.1: no Cilium release named; added `policy-enforcement` condition not in D4 | fix-now | fixed (873d5d1f) |
| S2 | Standards | Blocking | `crates/df-agent-channel/docs/configuration.md:13` | No reference row for `server.healthPort` | fix-now | fixed (873d5d1f) |
| S1 | Standards | P1 | `crates/dark-factory/src/main.rs:1014` | Listener name interpolated into the log message | fix-now | fixed (873d5d1f) |
| S5 | Standards | P1 | `crates/df-agent-channel/src/session/drain_tests.rs:34,79`, `tools/tests.rs` | Spin loops without deadline (4x) | fix-now | fixed (873d5d1f) |
| P3 | Spec | P1 | `crates/df-web/src/lib.rs` | UI fallback makes every unknown path 404 without login; not in artifacts, untested | fix-now (document + test) | fixed (873d5d1f) |
| P4b | Spec | P1 | `dispatcher.rs`, design D8 | Release covers every outbox kind and does not count the cancelled attempt; D8 names only the minion | fix-now (document) | fixed (873d5d1f) |
| P6 | Spec | P1 | `deploy/helm/dark-factory/README.md:115` | `dataKey.algorithm`/`discardUnreadable` rows show removed defaults | fix-now | fixed (873d5d1f) |
| P7 | Spec | P1 | Helm `README.md:23`, `values.yaml:11`, `crates/df-core/src/config.rs:76` | UI-port-without-auth wording omits `/lifecycle-events/public-key`, says "login required" | fix-now | fixed (873d5d1f) |
| P8 | Spec | P1 | `proposal.md:27`, `design.md:114`, `tasks.md:30` | Artifacts name `sandbox.provisioning.*`; real keys are flat | fix-now | fixed (873d5d1f) |
| S6 | Standards | P1 | `crates/df-core/src/config/tests.rs` + 6 files | ~30 copies of the minimal config literal | fix-now | fixed (873d5d1f) |
| T1 | Orchestrator | P1 | `tasks.md` 1.3 | Obsolete "open:" note (serve tests ran and pass) | fix-now | fixed (873d5d1f) |
| TD9 | Spec | P2 | `crates/df-agent-channel` session teardown | Teardown aborted at shutdown leaves the sandbox, no sweep (pre-existing) | tech-debt | tech-debt (TD-142) |
| S3 | Standards | P3 | `crates/dark-factory/src/main.rs:472,600` | Tuples as data clumps | cosmetic | cosmetic |
| S4 | Standards | P3 | `crates/df-agent-channel/src/tools.rs:124` | `execute` only for tests | cosmetic | cosmetic |
| S7 | Standards | P3 | `crates/dark-factory/src/tests.rs:824` | `bind_four` name | cosmetic | cosmetic |
| S8/P5 | Standards/Spec | P3 | `deploy/e2e/e2e-local.sh:427` | Unrelated shellcheck rewrite; mention in squash message | cosmetic | cosmetic |
| S9 | Standards | P3 | several | TD-10/20/68/84/99/127 touched incidentally | cosmetic | cosmetic |

User decision: Fix blocking + P1 (2026-12-13)

## Round 2 (2026-12-13)

- Implementer: 873d5d1f (fix round 1), tasks 22/22, checks fmt/clippy/machete/openspec/tech-debt/docs-build ok, nextest 3926 passed 0 failed (docker), Helm 244/244
- Reviewed range: 5d5e16eb...873d5d1f
- Security: 0 findings
- Round 1 fix-now rows confirmed fixed by the round 2 reviewers

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-P3 | Spec | Blocking | `crates/df-db/src/outbox/dispatcher.rs:376` | Release after a re-claim's release matches `attempts` again and decrements twice: one attempt over the limit | fix-now | fixed (173bfb16) |
| R2-P1 | Spec | Blocking | `deploy/helm/dark-factory/templates/_helpers.tpl:423` | Clash check with the metrics port only while the exporter is on; spec requires it always | fix-now (drop the condition) | fixed (173bfb16) |
| R2-P2 | Spec | Blocking | `deploy/helm/dark-factory/README.md:175,196` | `ports.health` rows don't mention the `telemetry.metrics.port` clash | fix-now | fixed (173bfb16) |
| R2-S3 | Standards | P1 | `openspec/changes/private-health-port/proposal.md` | TD-20, TD-99, TD-127 touched, not named (TD-84 added too) | fix-now | fixed (173bfb16) |
| R2-S1 | Standards | P1 | `crates/df-core/src/testing.rs:19` | Constant between `use` blocks | fix-now | fixed (173bfb16) |
| R2-S2 | Standards | P1 | `crates/df-core/src/config/tests.rs`, `lifecycle.rs:180` | `MINIMAL_CONFIG_YAML` under four names | fix-now | fixed (173bfb16) |
| R2-N | Spec | P1 | `design.md` D4, `crates/dark-factory/src/main.rs:878` | D4 says Cilium `main` was checked (now 1.20); doc comment "only the assets" | fix-now | fixed (173bfb16) |

User decision: Fix blocking + P1 (2026-12-13)

## Round 3 (2026-12-13)

- Implementer: 173bfb16 (fix round 2), checks fmt/clippy/machete/openspec/tech-debt/docs-build ok, nextest df-core/df-db/dark-factory 1410 passed 0 failed (docker), Helm 244/244; also named TD-84 out of scope (tech-debt gate hit)
- Reviewed range: 873d5d1f...173bfb16
- Security: 0 findings. Spec: 0 findings, all round 2 rows confirmed fixed. Standards: all round 2 rows confirmed fixed, one nit.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-S1 | Standards | P3 | `crates/dark-factory/src/main.rs:879` | Doc comment line ~120 chars, neighbours wrapped near 100 | cosmetic | cosmetic |

## Finish (2026-12-13)

- Container tests: ran in every round (docker); none skipped.
- Bazel build: not needed (no `Cargo.toml`/`Cargo.lock` change).
- Docs: `just docs-build` ok. Pages changed: `docs/content/architecture/_index.md`, `docs/content/authentication/_index.md`, `docs/content/observability/telemetry.md`, `docs/content/operations/troubleshooting.md`, `docs/content/operations/upgrades.md`, `docs/content/security/_index.md`, `crates/df-agent-channel/docs/configuration.md`, `deploy/helm/dark-factory/README.md`, `docs/authorization.md`, `docs/development.md`, ADR-0072 and `docs/adr/README.md`.
- Tech debt: TD-142 written; `cargo xtask tech-debt check` ok.
