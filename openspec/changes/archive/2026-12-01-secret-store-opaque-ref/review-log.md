# Review log: secret-store-opaque-ref

- BASE: 19db3e1e4070b1b23f887b4752c564027394a63b
- Store: none
- Status: done
- Design: `design-boards.md` (2 boards, approved 2026-12-01). The freshness check flagged `546250ab` (TD-46/TD-79 tasks, no UI scope); the user chose to keep the boards.
- DOCKER_HOST: unix:///var/run/docker.sock

## Round 1 (2026-12-01)

- Implementer: 9128f791 + f33e52a6, tasks 32/32, checks: fmt, clippy, machete, deny, check-crates, helm-unittest (197), docs-build, `bazel test //...` (61/61) and the workspace cargo tests (3129 pass) ok; container tests ran; full e2e 107/107 (implementer report)
- Reviewed range: 19db3e1e...f33e52a6
- Security: 0 findings

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S2, P1 | Standards, Spec | Blocking | `Justfile:90`, `docs/development.md:83`, `crates/df-plugins/README.md:76`, `crates/dark-factory/src/main.rs:1199` | The issues-only probe is not built by `just plugins` or the documented steps; `just test` / `cargo test -p dark-factory` panic (verified) | fix-now | fixed (23253348) |
| S3, P2 | Standards, Spec | Blocking | `crates/dark-factory/src/forge.rs:219-224`, `crates/df-plugins/docs/configuration.md:97` | The "exports no `pull-requests`" branch is unreachable (`ForgeCorePre::new`, host.rs:293 rejects first, verified); published docs promise its message | fix-now | fixed (23253348) |
| P3 | Spec | Blocking | `crates/df-web/src/config_pages/mcp_servers/tests.rs:182` | Scenario "Server page": the credential picker `<name> (<secret reference>)` is untested | fix-now | fixed (23253348) |
| P4 | Spec | Blocking | `config_pages/tests/credentials.rs` | Scenario "Edit shows the path": the `k8s://` prefix on the edit form is not asserted | fix-now | fixed (23253348) |
| S1 | Standards | P1 | `crates/df-web/src/config_pages.rs:85,163-178,542-578`, e2e `credentials.rs:28` | `secret_path` uses the glossary _Avoid_ word "secret path" | fix-now | fixed (23253348) |
| S4 | Standards | P1 | `crates/df-web/src/components/table.rs:92`, `components/mod.rs:61` | `faint_separator` is dead after the change | fix-now | fixed (23253348) |
| S5, S6 | Standards | P1 | `df-core/src/secret_ref.rs:46`, `df-k8s/src/secrets.rs:24-63` | Private helpers sit between public items | fix-now | fixed (23253348) |
| S11 | Standards | P1 | `plugins/test-probe/src/lib.rs:316` | A new `generate!` under the crate-wide lint opt-out widens TD-135 without a mention | fix-now | fixed (23253348) |
| P5 | Spec | P1 | `df-k8s/src/secrets/tests.rs:134`, `df-core/src/secret_ref.rs` tests | 254-character key, 33-character scheme and a scheme that starts with a digit are untested | fix-now | fixed (23253348) |
| P7 | Spec | P1 | `design/agent-run.md:463` | Still names the label `dark-factory.io/persona-key` | fix-now | fixed (23253348) |
| P8 | Spec | P1 | `docs/content/using/setup.md:22` | Grammar without `#field` and the scheme rule | fix-now | fixed (23253348) |
| P9 | Spec | P1 | `config_pages.rs:611` | The new empty-state text is not asserted | fix-now | fixed (23253348) |
| P10 | Spec | P1 | `config_pages.rs:566` | Prefix padding 12/12; the board says 12/10 | fix-now | fixed (23253348) |
| S7 | Standards | P3 | `df-core/src/secret_ref.rs:156` | `random_hex_secret` in the grammar module (design D2 puts it there) | fix-now (user) | fixed (23253348) |
| S8 | Standards | P3 | `config_pages.rs:174` | Tuple `if let` could be a let-chain | fix-now (user) | fixed (23253348) |
| S9 | Standards | P3 | `config_pages.rs:1118-1125` | `Counts::columns` double zip | fix-now (user) | fixed (23253348) |
| S10 | Standards | P3 | `secret_ref.rs:120` | `rest_start` could be named `split_scheme` | fix-now (user) | fixed (23253348) |
| S12 | Standards | P3 | several files | Mechanical hunks in files with TD-17/21/25/26/34/49/70/72/99/118; no entry text is stale | fix-now (user) | fixed (23253348) |
| S13 | Standards | P3 | `9128f791` | No red phase: tests and code were written together (process deviation, noted) | none | cosmetic |
| P6 | Spec | P3 | `config_pages.rs:166-176` | "Secret reference is required." for an empty path is not in the spec; consistent with other fields | keep | cosmetic |
| P11 | Spec | P3 | `df-db/src/tasks/tests.rs:48`, `model_providers/tests.rs` | Pre-migration fixtures with the old columns also match the task 10.1 `rg` check; they are legitimate history fixtures | accept | cosmetic |

User decision: fix blocking + P1, plus S7, S8, S9, S10 and S12 (moved from P3 to fix-now). S13, P6 and P11 stay cosmetic.

## Round 2 (2026-12-01)

- Implementer: 23253348 (fix round 1), tasks 32/32, checks: fmt, clippy, machete, tech-debt check, openspec validate, docs-build, cargo tests of df-core, df-k8s, df-web, dark-factory and df-e2e (1922 pass), e2e `credential_reference_shows_secret_reference` ok (implementer report). Not rerun: full e2e, Bazel, df-db, df-gateway-control (untouched).
- Note: the renames of S1 (`secret_path` → `secret_ref`) and S7 (`random_hex_secret` → `df_core::random_hex_secret`, in `seams.rs`) leave design.md D2/D7 and task 6.1 naming the old names.
- Reviewed range: f33e52a6...23253348
- Security: 0 findings. All round-1 fix-now rows were verified as fixed by the Standards and Spec reviewers.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| R2-S1, R2-P2 | Standards, Spec | P1 | `crates/dark-factory/src/forge.rs:592-593` | Test comment names the `pull-requests` check this round removed | | open |
| R2-P3, R2-S3 | Spec, Standards | P1 | `docs/content/using/setup.md:25-26` (~692) | "The form writes `k8s://<secret>/<key>`" claims more than the grammar-only check; one line is not wrapped at 100 | | open |
| R2-P1, R2-S4 | Spec, Standards | P1 | `design.md` D2/D7, `tasks.md` 6.1, `design-boards.md` | Change artifacts still name `secret_path` (glossary _Avoid_ word) and `df_core::secret_ref::random_hex_secret` | | open |
| R2-S2 | Standards | P3 | `crates/df-web/src/config_pages.rs:86` | `CredentialForm.secret_ref` holds only the part after `k8s://`, unlike `CredentialRef.secret_ref`; reviewer calls it acceptable | | cosmetic |

User decision: fix the three P1 items.

## Round 3 (2026-12-01)

- Implementer: 6bfc31a1 (fix round 2): one comment line, `setup.md` paragraph, text renames in design.md, tasks.md and design-boards.md; openspec validate, docs-build, fmt and the TD-79 test ok.
- Reviewed range: 23253348...6bfc31a1, checked by the orchestrator (21 changed lines, comment, docs and artifact text only, each line matches its fix-list item). R2-S1/R2-P2, R2-P3/R2-S3, R2-P1/R2-S4: fixed (6bfc31a1).

## Finish

- Container tests: all ran (implementer, round 1 full workspace; fix round 1 the touched crates; e2e 107/107 in round 1, credentials e2e again after the rename).
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` ok (Cargo.lock, df-k8s and test-probe manifests changed).
- Docs: `just docs-build` ok. Pages changed: `docs/content/using/{setup,model-providers,mcp-servers,verify-persona-commits}.md`, `docs/content/integrations/forges/{_index,webhooks}.md`, `docs/content/operations/{backup,upgrades}.md`, `crates/df-plugins/docs/configuration.md`; also `crates/df-k8s/README.md`, `crates/df-plugins/README.md`, `deploy/helm/dark-factory/README.md`, `design/agent-run.md`, ADR-0020/0056/0065 and the ADR index, `docs/architecture.md`, `docs/development.md`.
- Tech debt: none created (no P2 findings). TD-46 and TD-79 deleted by the change.
- R2-S2 note for change 2 of the secret storage plan: once the form offers a scheme choice, the form field `secret_ref` (the part after the prefix) must be renamed or become the full reference.
