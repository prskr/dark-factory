# Review log: image-build-retention

- BASE: 68222f289b
- Store: none
- Implementer: vibe
- Status: done

## Implementation

- Run dir: /tmp/vibe-image-build-retention-49XN
- Freed disk before start: `cargo clean` (72.9 GiB)

| Sections | Commit | Tasks | Notes |
|---|---|---|---|
| 1–2 | b1fde2f836 | 3/17 | session b9131a78; D5 changed by 1.1: registry 403 `DENIED` → Refused, `identitytoken` unsupported (check vs specs in review); df-db `delete_log` renamed `reset_log`; D3 "kept" = "not due at now" |
| 3 | 2ad3396585 | 7/17 | session d7289e7e; spec "Not deleted: 405 Method Not Allowed" vs D5 status + registry message (open for review); `push_credentials` None also without `.dockerconfigjson` key; 3xx → ConfigFault; proposed glossary term "Push Secret" |
| 4 | 699465c9c9 | 10/17 | session 0805030b; 4.2/4.3 needed no production change; `OrchestratorConfig` carries `imageBuild`, `spawn_leader_tasks` takes `&SandboxWiring` |
| 5 | 04720ebd23 | 12/17 | session edd77d9f; e2e ran with a manual Role grant (startup check needs task 6.1's RBAC); full e2e suite not finished (300 s limit), `image_build` binary green; demo seed project count 27→28 |
| 6–7 | ca2660dee6 | 17/17 | session 567af392; `image_build` e2e binary 6/6 green on the chart's Role (no manual grant); full e2e suite not finished (300 s cap, 36 passed, 0 failed); Helm tests 2/2; glossary "Push Secret" added; ADR-0076 Accepted |

## Round 1 (2026-12-23)

- Implementer: ca2660dee6, tasks 17/17, checks fmt/clippy/machete/tests/docs-build ok, Bazel build (lockfile) ok, container tests ran (docker.sock); full e2e suite never finished in one call
- Reviewed range: 68222f289b...ca2660dee6
- Security: 0 findings (startup.rs and retention SQL not read line by line)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-orchestrator/src/image_builds/registry/client.rs:281` | registry 403 `DENIED` recorded as Refused; spec: only 405/`UNSUPPORTED`; D4: operator-fixable → config fault | fix-now | fixed (15860f60c8) |
| P2 | Spec | Blocking | `deploy/helm/dark-factory/templates/_helpers.tpl:351` | `retentionSeconds` ≥ 1e6 renders as `2.592e+06` | fix-now | fixed (15860f60c8) |
| S1 | Standards | P1 | `crates/df-orchestrator/src/build_retention/tests.rs` | scan tests repeat df-db due/in-use rules (CODING_STANDARDS "test each behavior once") | fix-now | fixed (15860f60c8) |
| S2 | Standards | P1 | `crates/df-orchestrator/src/image_builds/registry/client.rs:156` | unused `Default` impl with `expect` | fix-now | fixed (15860f60c8) |
| S3 | Standards | P1 | `crates/df-orchestrator/src/image_builds/registry.rs:45`, `product/GLOSSARY.md:182` | `RegistryCredential` uses glossary _Avoid_ word; glossary definition too | fix-now | fixed (15860f60c8) |
| P3 | Spec | P1 | `crates/df-db/src/image_builds/retention.rs` | in-use protects any not-due build, spec says "kept build" | fix-now (reword) | fixed (15860f60c8) |
| P4 | Spec | P1 | `crates/df-orchestrator/src/build_retention.rs:~165` | missing `.dockerconfigjson` key logged as "Secret does not exist" | fix-now | fixed (15860f60c8) |
| P5 | Spec | P1 | `docs/content/operations/image-builds.md` | credential forms read / `identitytoken` ignored undocumented | fix-now | fixed (15860f60c8) |
| S7 | Standards | P1 | `crates/df-orchestrator/src/image_builds/registry/client.rs:48` | realm request bypasses `OutboundClients`/BlockedRanges without stated reason | fix-now (comment) | fixed (15860f60c8) |
| D1 | Standards | P1 | `docs/content/operations/image-builds.md:180`, `docs/content/using/setup.md:189` | literal `<time>` may be dropped as raw HTML | fix-now (verify, escape) | fixed (15860f60c8) |
| S4 | Standards | P1 (user) | `crates/df-db/src/image_builds/retention.rs:145` | due predicate duplicated in `image_in_use` | fix-now | fixed (15860f60c8) |
| P6 | Spec | P1 (user) | design D5 | `UNSUPPORTED` honored on 4xx only, unstated | fix-now | fixed (15860f60c8) |
| P7 | Spec | P3 | tasks.md 7.3 | ADR accepted before archive (orchestrator's request) | none | cosmetic |
| S5 | Standards | P3 | `crates/df-e2e/src/kube.rs:42` | kubectl wrapper shape repeated | none | cosmetic |
| S6 | Standards | P3 | `crates/df-orchestrator/src/build_retention.rs:239` | `credential_for` also runs in-use check | none | cosmetic |
| S8 | Standards | P3 | `crates/df-orchestrator/src/image_builds/registry/client.rs:244` | `errors.remove(0)` guarded | none | cosmetic |
| S9 | Standards | P3 | `crates/df-orchestrator/src/image_builds/registry/client/tests.rs:422` | test pins a constant | none | cosmetic |
| S11 | Standards | P3 | `crates/df-db/src/image_builds/logs.rs:436` | `delete_log` name reused | none | cosmetic |
| S10 | Standards | Rejected | `deploy/helm/dark-factory/values.yaml:231` | hunk in a file with TD-20/TD-127 | none | rejected (unrelated to the entries) |

User decision: Fix blocking + P1, plus S4 and P6.

## Round 2 (2026-12-23)

- Implementer: 15860f60c8 (9 fixups on ca2660dee6), tasks 17/17, checks fmt/clippy/machete, df-orchestrator+df-db tests, Helm unittest, Bazel df_db_test + helm targets, docs-build ok; container tests ran (docker.sock); e2e not rerun (chart render for e2e values unchanged)
- Reviewed range: ca2660dee6...15860f60c8
- Security: 0 findings. All round-1 fix-now rows confirmed fixed by Standards and Spec.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P8 | Spec | Blocking | `crates/df-db/src/image_builds/tests.rs:1034` | in-use by a non-latest build still within retention time (reworded spec clause) untested | fix-now | open |
| P9 | Spec | P1 | `crates/df-orchestrator/src/image_builds/registry/client/tests.rs:315` | `UNSUPPORTED` on 5xx stays `Unavailable` (D5) untested | fix-now | open |
| S12 | Standards | P1 | `openspec/changes/image-build-retention/design.md:82` | 403 rule stated twice; unbalanced parenthesis | fix-now | open |
| S13 | Standards | P1 | `openspec/changes/image-build-retention/design.md:29` | "next to `decisive_build_id`" wrong (different migration) | fix-now | open |

User decision: Fix blocking + P1.

## Round 3 (2026-12-23)

- Implementer: 4d44f3ef97 (3 fixups), tests df-db + df-orchestrator 1561 passed, clippy ok, container tests ran (docker.sock)
- Reviewed range: 991657bb66...4d44f3ef97, checked by the orchestrator (test code and design text only, each hunk matches its fix-list item; no reviewer spawned)
- P8 fixed (4d44f3ef97: `an_image_with_the_digest_of_a_build_within_its_retention_time_is_in_use`), P9 fixed (4d44f3ef97), S12 fixed (4d44f3ef97), S13 fixed (4d44f3ef97)
- Open blocking findings: none.

## Finish (2026-12-23)

- Full e2e suite (`just e2e-local`): 41 binaries, 148 passed, 0 failed (incl. `build_page_shows_deleted_log_and_image`, `control_plane_reads_only_the_push_secret`)
- Container-backed tests: ran in every round (docker.sock); none skipped
- Bazel: `build --lockfile_mode=error //crates/... //plugins/...` ok
- Docs: `just docs-build` ok; pages changed: `docs/content/operations/image-builds.md`, `operations/upgrades.md`, `security/sandbox.md`, `using/setup.md`
- Tech debt: none (S4 fixed instead of deferred)
- Backlog: DF-234 (images of builds without a digest), DF-235 (plain-`http` registries), DF-236 (images of deleted projects), all `planned`/`idea`; existing DF-219 (GHCR, Docker Hub)
- Rounds: 3 reviews (round 3 checked by the orchestrator), 2 fix rounds; fixed 16 (P1–P6, P8, P9, S1–S4, S7, S12, S13, D1), cosmetic 7 (P7, S5, S6, S8, S9, S11), rejected 1 (S10)
