# Review log: secret-store-plugins

- BASE: ac6e91b11c4bedd8a722d549cf2573bae744d714
- Store: none
- Status: done
- Design: `openspec/changes/secret-store-plugins/design-boards.md` (2 boards, approved)
- DOCKER_HOST: unix:///var/run/docker.sock

## Round 1 (2026-12-01)

- Implementer: f055eff0 (commits 46f9b871, 4975e079, f055eff0), tasks 40/40, checks fmt/clippy/machete/deny/openspec validate/docs-build/helm-unittest/bazel test //... ok, 3164 tests passed; container tests ran (df-db, df-web, df-gateway-control, df-agent-channel, dark-factory, openbao_live, e2e 107/107). Not run: OpenBao Kubernetes login against a real server, `bazel run //deploy:dev` (no dev cluster). 6.1 visual comparison with boards not done (no browser).
- Reviewed range: ac6e91b1...f055eff0
- Security: 0 findings (no verify step needed)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P2 | Spec | Blocking | `deploy/helm/dark-factory/tests/secret_store_test.yaml:232` | Scenario "Secret key and token with the same name": no kubeconform on that render, mount paths not asserted | fix-now | fixed (1e8179ff) |
| P4 | Spec | Blocking | `deploy/helm/dark-factory/tests/secret_store_test.yaml:105` | "Entry without image, path or scheme": error not asserted to name `image`/`path` | fix-now | fixed (1e8179ff) |
| P10 | Spec | Blocking | `crates/df-plugins/tests/openbao.rs` | Task 7.3: `X-Vault-Namespace` header untested | fix-now | fixed (1e8179ff) |
| P11 | Spec | Blocking | `crates/df-web/src/config_pages/tests/credentials.rs:260` | "Stored reference of a removed store": default scheme preselected and `aria-describedby` with note id not asserted | fix-now | fixed (1e8179ff) |
| P13 | Spec | Blocking | `crates/df-web/src/config_pages/credentials.rs` | Task 6.1 visual comparison with boards not done (checked off) | fix-now | fixed (1e8179ff) |
| S1/P1 | Std+Spec | P1 | `crates/df-k8s/crates/df-k8s/src/render/snapshots/…pvc_default.snap.new` | Stray pending insta snapshot committed | fix-now | fixed (1e8179ff) |
| P3 | Spec | P1 | `deploy/helm/dark-factory/values.schema.json:599` | Scheme pattern allows `+`, `.`, any length; config rejects at startup | fix-now | fixed (1e8179ff) |
| P5 | Spec | P1 | `contract/README.md:10` | New WIT contract not indexed | fix-now | fixed (1e8179ff) |
| S7/P7 | Std+Spec | P1 | `crates/df-core/src/secret_stores.rs:48`, `config/secret_store.rs:165` | `expect` relies on validation outside the type (public `Prefix` variant); 512-byte limit untested | fix-now | fixed (1e8179ff) |
| S8 | Std | P1 | `crates/df-core/src/secret_stores.rs:55` | `GeneratedSecretStore`/`generated` uses glossary _Avoid_ "generated store" | fix-now | fixed (1e8179ff) |
| S2–S5 | Std | P1 | `host.rs:259`, `config/secret_store.rs:81`, `tests/signing_key.rs:12`, `plugins/openbao/src/lib.rs:8`, `bao.rs:108`, `test-secret-store/src/lib.rs:27` | File structure order (impl next to type, use first, consts before items) | fix-now | fixed (1e8179ff) |
| S6 | Std | P1 | `crates/df-core/src/secret_cache.rs:54` | `with_clock` public without `test-util` gate | fix-now | fixed (1e8179ff) |
| S11 | Std | P1 | `plugins/openbao/src/lib.rs:68` | Hand-parsed base URL; use `forge_common::http::split_url` | fix-now | fixed (1e8179ff) |
| S12 | Std | P1 | `docs/architecture.md:63` | `forge-common` row omits secret store plugins | fix-now | fixed (1e8179ff) |
| S15 | Std | P1 | `crates/df-core/src/secret_cache/tests.rs:243` | Test `check_delegates` named after topic | fix-now | fixed (1e8179ff) |
| S16 | Std | P1 | `crates/df-plugins/src/policy.rs:104` | TD-127 extra-host wildcard now also applies to secret store plugins; entry not updated | fix-now | fixed (1e8179ff) |
| S17 | Std | P1 | `_helpers.tpl:505` | Plugin limit defaults duplicated in chart template and df-core; note in TD-34 | fix-now | fixed (1e8179ff) |
| P6 | Spec | P1 | `crates/dark-factory/src/main.rs:357` | Stores built after `backend.start` (design D2/4.4 say before); amend design text | fix-now | fixed (1e8179ff) |
| P9/P12 | Spec | P1 | `tasks.md` | Missing notes: 0.3 manual failure commands (missing-export check), 2.6 real-time deviation, 7.6 result, 10.1 | fix-now | fixed (1e8179ff) |
| S9 | Std | P3 | `crates/df-core/src/signing_key.rs:31` | Middle Man `secret_ref` | fix-now | fixed (1e8179ff) |
| S10 | Std | P3 | `crates/df-core/src/secret_cache.rs:128` | `start_write` called twice, second ends the write | fix-now | fixed (1e8179ff) |
| S13 | Std | P3 | `crates/df-web/src/config_pages/credentials.rs:58` | Three "only k8s" branches | fix-now | fixed (1e8179ff) |
| S14 | Std | P3 | `crates/df-core/src/config.rs:23` | `is_cluster_internal_service` re-exported `pub` | fix-now | fixed (1e8179ff) |
| P8 | Spec | P3 | `crates/df-plugins/tests/secret_store.rs:126` | "Not called" proven by reason text, not a count; sound | keep | cosmetic |

User decision: fix blocking + P1 + P3, especially S13 (the "only k8s" branches), the other P3 items where they improve code quality. Orchestrator scope for P3: S9, S10, S13, S14 fix-now; P8 stays cosmetic (test is sound). All other rows: fix-now.

## Round 2 (2026-12-02)

- Implementer: 1e8179ff, tasks 40/40, checks fmt/clippy/machete/helm-unittest 219/helm lint/tech-debt check/docs-build/openspec validate ok, `cargo test --all-features` 3166 passed; bazel helm_chart_test, df-plugins, plugins pass. P13: boards exported read-only from PenPot, compared with Firefox screenshots of the form (no deviation; static page without Alpine/webfonts). Not run: OpenBao Kubernetes login against a real server, `bazel run //deploy:dev`, full e2e.
- Reviewed range: f055eff0...1e8179ff
- Security: 0 findings. Ledger check: all round 1 rows confirmed fixed by Spec/Standards, except S6 (regressed, see R2-S1) and S8/S9 leftovers (R2-S2, R2-S3, R2-P1).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S1 | Std | Blocking | `crates/df-gateway-control/Cargo.toml`, `src/tests/read_cache.rs:17` | Regression of S6: `with_clock` gated behind `test-util`, df-gateway-control dev-deps lack the feature; `cargo check -p df-gateway-control --all-targets` fails (verified) | | open |
| R2-S2 | Std | Blocking | `crates/df-db/src/persona_keys/tests.rs:16,338` | S8 rename leftovers: helper `generated`, test name "seen_through_generated" | | open |
| R2-S3 | Std | Blocking | `crates/df-web/src/config_pages/tests/signing_key.rs:295` | S8 rename leftover: `let generated = DefaultSecretStore::for_tests(` | | open |
| R2-S4 | Std | Blocking | `plugins/test-secret-store/src/lib.rs:27/138`, `plugins/openbao/src/lib.rs:53/131` | S5 fix incomplete: `impl Guest` far from its struct | | open |
| R2-P1 | Spec | Blocking | `design.md` D6/D8, `proposal.md:56`, `tasks.md` 4.2/4.3 | Design text still uses `GeneratedSecretStore`, `generated`, `signing_key::secret_ref`, `Prefix(SecretRef)`; D6 sketch lacks `only_scheme()` | | open |
| R2-P2 | Spec | P1 | `deploy/helm/dark-factory/README.md:135` | Scheme character/length rule not documented in chart README | | open |
| R2-P3 | Spec | P1 | `docs/content/operations/secret-stores.md:162`, chart README:134 | 512-byte `generatedPrefix` limit undocumented | | open |
| R2-S5 | Std | P1 | `crates/df-web/src/config_pages/tests/credentials.rs:1058` | `aria-describedby` parsed by hand inside assert; use/extract attribute helper | | open |

User decision: fix blocking + P1 (all 8 rows fix-now).

## Round 3 (2026-12-02)

- Implementer: 111fcc54, tasks 40/40, per-crate `cargo check -p <crate> --all-targets` clean for all 12 touched crates (R2-S1 verified by orchestrator), clippy/fmt/docs-build/openspec validate ok, 3166 tests passed, `bazel build --lockfile_mode=error //crates/... //plugins/...` ok, e2e credentials test passed in a real browser. Not run: OpenBao Kubernetes login against a real server, `bazel run //deploy:dev`.
- Reviewed range: 1e8179ff...111fcc54
- Security: not run (plugin changes are moves only, checked with `git diff --color-moved`; rest is tests, docs, design text and a dev-dependency)
- Ledger check: R2-S1..S5, R2-P2, R2-P3 fixed (111fcc54); R2-P1 partly fixed, remainder is R3-1.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R3-1 (S1-S3, P1-P3) | Std+Spec | Blocking | `design.md:247`, `tasks.md:44`, `tasks.md:52` | R2-P1 remainder: `&state.secrets.generated`, "to `GeneratedSecretStore`", "its `generated`" (twice) still in design/tasks text | fix-now | fixed (5285b7df) |

User decision: fix blocking + P1 (R3-1 fix-now; orchestrator checks the diff).

## Round 4 (2026-12-02)

- Implementer: 5285b7df (text only, design.md and tasks.md), `openspec validate --strict` ok.
- Reviewed range: 111fcc54...5285b7df, checked by the orchestrator (6 changed lines, exactly R3-1).

## Finish

- Container tests: all ran (df-db, df-web, df-gateway-control, df-agent-channel, dark-factory, `openbao_live` against OpenBao 2.7.3, full e2e 107/107 in round 1, e2e credentials test after the form refactor). Not run, outside the test suite: OpenBao Kubernetes login against a real server (needs a TokenReview), `bazel run //deploy:dev` (no dev cluster).
- Bazel: `bazel build --lockfile_mode=error //crates/... //plugins/...` ok at 111fcc54 (last Cargo.toml change).
- Docs: `just docs-build` ok. Pages added or changed: `docs/content/operations/secret-stores.md` (new), `docs/content/integrations/secret-stores/_index.md` (new), `crates/df-plugins/docs/secret-store-plugins.md` (new), `crates/df-plugins/docs/configuration.md`, `docs/content/using/setup.md`, `docs/content/operations/{_index,backup,upgrades}.md`, `docs/content/integrations/{_index,forges/webhooks}.md`, `docs/content/security/_index.md`, `docs/content/using/verify-persona-commits.md`, `deploy/helm/dark-factory/README.md`, `plugins/openbao/README.md`, `contract/README.md`, ADR-0065, ADR-0067, `docs/adr/README.md`.
- Tech debt: no new entries (no P2 findings). TD-77 and TD-39 deleted by the change; TD-127 and TD-34 extended (S16, S17).
- Deferred work: the proposal's out-of-scope backlog items are proposed at archive (as the proposal states).
