# Review log: project-image-builds

- BASE: cd071b78b442428421d6f5bfa39544f0e4fa3cd8
- Store: none
- Status: done

## Round 1 (2026-12-14)

- Implementer: 6054c8a0, tasks 23/23, checks fmt/clippy/machete/openspec validate/docs-build/helm unittest (251)/Bazel build ok; cargo tests df-web 1540, df-orchestrator 315, df-db 826, df-k8s, df-e2e, df-gateway, dark-factory 83 pass; e2e-local 129 ok, `held_connections::an_approval_within_the_hold_lets_the_fetch_through` fails (cause unknown, not checked on main); container tests ran (DOCKER_HOST=unix:///var/run/docker.sock); 390 px browser check not done (no browser in sandbox)
- Reviewed range: cd071b78...6054c8a0
- Security: 0 findings (noted, not a finding: `buildNamespace.excludedCidrs: []` lets build pods reach in-cluster IPs; documented)

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P1 | Spec | Blocking | `crates/df-web/src/image_builds/log.rs:10` | `EXPOSE` missing from step instructions (spec "Build log view") | fix-now | fixed (a051cae0) |
| P2 | Spec | Blocking | `crates/df-web/src/image_builds/page.rs:137` | Running build shows "<time> by X · <dur> · running", spec "running for <duration>"; test asserts only the name | fix-now | fixed (a051cae0) |
| P3 | Spec | Blocking | task 5.1 | 390 px no-horizontal-scroll check not done, task ticked | fix-now | fixed (a051cae0) |
| P4 | Spec | Blocking | task 10.1 | `cargo test --workspace` not run in full; ticked | fix-now | fixed (run: 5769 tests; 2 env failures, see round 2) |
| E1 | Orchestrator | Blocking | `crates/df-e2e/tests/held_connections.rs` | `an_approval_within_the_hold_lets_the_fetch_through` fails every run; regression not ruled out (seed changed) | fix-now | rejected (fails identically on cd071b78; needs pod egress to pypi.org, added to `internet_tests` in 2eed55eb) |
| P5 | Spec | Blocking | `crates/df-db/src/image_builds.rs:294` | Builds cancelled implicitly (newer build, source switch) get no audit entry (spec "Build actions are audited") | fix-now | fixed (a051cae0) |
| P6 | Spec | Blocking | `crates/df-web/src/config_pages/project_page.rs:74` | "No project image" notice stays after saving a usable source (not swapped) | fix-now | fixed (a051cae0) |
| S1 | Standards | P1 | `crates/df-web/src/image_builds/stream.rs:126` | Build page IDs/selectors not `Region`s | fix-now | fixed (a051cae0) |
| S2 | Standards | P1 | `crates/df-web/src/image_builds/list.rs:129` | 409 uses `error_page` instead of in-place message | fix-now | fixed (a051cae0) |
| S3 | Standards | P1 | `docs/architecture.md` | New `BuildProvider` seam and build ownership not recorded | fix-now | fixed (a051cae0) |
| S4 | Standards | P1 | `crates/df-db/src/image_builds.rs:386` | State list written out in SQL | fix-now | fixed (a051cae0) |
| S5 | Standards | P1 | several | Glossary _Avoid_ words "sandbox image", "rebuild" | fix-now | fixed (a051cae0) |
| S6 | Standards | P1 | `crates/df-e2e/tests/image_build.rs:21` | Test-wide mutex instead of isolated fixtures | fix-now | fixed (a051cae0) |
| S7 | Standards | P1 | `deploy/e2e/e2e-local.sh:321` | Value extraction and duplicated registry prefix in shell, belongs in `setup` | fix-now | fixed (a051cae0) |
| S8 | Standards | P1 | `docs/content/operations/image-builds.md:65` | Prose lines over ~100 chars | fix-now | fixed (a051cae0) |
| P9 | Spec | P1 | `docs/content/using/setup.md:202` | Image name lacks "in lower case" | fix-now | fixed (a051cae0) |
| S9 | Standards | P2 | `df-db/src/runs.rs:439` et al. | "Has a usable image" rule written 4 times (2 SQL, 2 Rust); matters when the gate rule changes | fix-now (user) | fixed (a051cae0) |
| S10 | Standards | P2 | `df-web/src/lib.rs:72` et al. | `(default_image, image build config)` data clump in 5 shapes; matters with the next image source | fix-now (user) | fixed (a051cae0) |
| S11 | Standards | P3 | `df-web/src/config_pages/image_source.rs:48` | Texts duplicate `ImageProblem::lacks` | cosmetic | cosmetic |
| S12 | Standards | P3 | `df-db/src/image_builds.rs:73` | `BuildOutcome` mirrors `BuildPodOutcome` | cosmetic | cosmetic |
| S13 | Standards | P3 | `df-db/src/image_builds/logs.rs:13` | Repeated container/source string switches | cosmetic | cosmetic |
| S14 | Standards | P3 | `df-k8s/src/builds.rs:196` | `create`/`delete` hand-roll `api_call` | cosmetic | cosmetic |
| S15 | Standards | P3 | `df-db/src/image_builds.rs:131` | SELECT column list 5× | cosmetic | cosmetic |
| P7 | Spec | P3 | `crates/df-e2e/tests/image_build.rs:135` | e2e checks `runs.image`, not the pod spec | cosmetic | cosmetic |
| P8 | Spec | P3 | `deploy/helm/.../build-namespace.yaml:2` | Namespace-collision guard not in spec (sensible, documented) | cosmetic | cosmetic |

User decision: Fix blocking + P1, plus S9 and S10 (moved from P2 to fix now).

## Round 2 (2026-12-14)

- Implementer: a051cae0, 2eed55eb; tasks 23/23; fmt/clippy/machete/openspec validate/docs-build/xtask/helm unittest 251/Bazel build ok; `cargo nextest run --workspace --all-features` 5769 tests, failures only `factory-agent` skills read-only (sandbox umask 007) and `df-test-postgres` grace-period test (passes alone, disk); e2e-local 130 ok, 2 internet tests skipped by the egress probe; container tests ran
- Reviewed range: 6054c8a0...2eed55eb (plus ledger check)
- Security: 0 findings. Ledger check: all round-1 fix-now rows confirmed fixed by Spec and Standards.

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P10 | Spec | Blocking | `crates/df-orchestrator/src/run_image.rs:25` | Regression from S9/S10: an unpinned run of a build project that passed the gate fails with `NoImage` if `imageBuild` became incomplete (restart); before it used the latest successful build's digest | fix-now | open |
| P11 | Spec | Blocking | `docs/adr/0060-project-image-builds.md:9` | Changed line still says agents can never change `.dark-factory/` (always protected), contradicting push-checks spec and the ADR's line 21 | fix-now | open |
| P12 | Spec | P1 | `openspec/changes/project-image-builds/tasks.md:33,58` | Stale round-1 notes on 5.1 (390 px open) and 10.1 (workspace not tested) | fix-now | open |
| S16 | Standards | P1 | `crates/df-core/src/seams.rs:127` | Build types sit under the `ForgeClient` section banner | fix-now | open |
| S17 | Standards | P1 | `docs/architecture.md:48` | df-core row doesn't name `image_build` (`ImageSources`, `ImageStatus`, Rust half of the usable-image rule) | fix-now | open |
| S21 | Standards | P1 | `crates/df-db/src/image_builds/tests.rs:856` | Helper doc says "actor name", returns the whole actor JSON | fix-now | open |
| S22 | Standards | P1 | `deploy/e2e/e2e-local.sh:494` | `internet_tests` is another hand-kept test-name list (TD-137) | fix-now (extend TD-137) | open |
| S18 | Standards | P3 | `crates/df-core/src/image_build.rs:191` | `Option<(i64, ImageBuildState)>` tuple repeated | cosmetic | cosmetic |
| S19 | Standards | P3 | `crates/df-web/src/config_pages/project_page.rs:120` | `saved` repeats `notice_region` body | cosmetic | cosmetic |
| S20 | Standards | P3 | `crates/df-web/src/lib.rs:70` | `pub use df_core::ImageSources` re-export used only by tests | cosmetic | cosmetic |
| S23 | Standards | P3 | `crates/df-db/src/runs.rs` et al. | TD-15/22/66/34/17/68 files touched mechanically | no action | rejected (mechanical signature changes, none touches the entries' code) |
| S24 | Standards | P3 | `openspec/changes/project-image-builds/specs/image-builds/spec.md:3,32` | Change artifacts use _Avoid_ words "sandbox image", "rebuild" | at archive | cosmetic |
| P13 | Spec | P3 | `crates/df-web/src/image_builds/page.rs:137` | "running for" placed via `replacen(" · ")`; a display name containing " · " misplaces it | cosmetic | cosmetic |

User decision: Fix blocking + P1.

## Round 3 (2026-12-15)

- Implementer: c5b40e6f, tasks 23/23; fmt/clippy/machete/openspec validate/docs-build/xtask ok; nextest df-orchestrator, df-db, df-core 1719 pass; e2e not run (no e2e code touched); container tests ran
- Reviewed range: 2eed55eb...c5b40e6f (plus ledger check)
- Security: 0 findings. Standards: 0 findings. Ledger: P10, P11, P12, S16, S17, S21, S22 fixed (c5b40e6f).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| P15 | Spec | P1 | `crates/df-orchestrator/src/run_image.rs:39` | No test that an unpinned run whose decisive build failed (after an earlier success) gets `NoImage` and pins nothing; behavior is correct | fix-now | open |
| P16 | Spec | P1 | `openspec/changes/project-image-builds/tasks.md:58` | 10.1 note omits clippy, machete, helm unittest, openspec validate results and container-backed tests not run | fix-now | open |

User decision: Fix P1, then finish.

## Round 4 (2026-12-15)

- Implementer: 7347cd50, tasks 23/23; nextest df-orchestrator 317 pass; openspec validate --strict, clippy, fmt, xtask test-names ok
- Reviewed range: c5b40e6f...7347cd50 (41 lines, test and tasks.md only)
- Security: not run (test and docs only)
- Spec: 0 findings. Standards: 1 judgement finding. Ledger: P15, P16 fixed (7347cd50).

| ID | Axis | Class | Where | Finding | Decision | Status |
|----|------|-------|-------|---------|----------|--------|
| S25 | Standards | P3 | `crates/df-orchestrator/src/scheduler/image_tests.rs:114` | New test repeats the build setup of `built_project` | cosmetic | cosmetic |

## Finish (2026-12-15)

- No blocking finding open. Container-backed tests ran in every round (`/var/run/docker.sock`); e2e-local 130 ok in round 2, 2 internet tests skipped by the egress probe (run in CI).
- Bazel build `--lockfile_mode=error` ok (round 2; no Cargo files changed since). `just docs-build` ok.
- Docs pages changed: `docs/content/architecture/_index.md`, `operations/_index.md`, `operations/image-builds.md`, `operations/upgrades.md`, `security/git-proxy.md`, `security/sandbox.md`, `using/setup.md`.
- Tech debt created: none (S9, S10 fixed on request). TD-117, TD-99 fixed; TD-137 extended.
- Backlog: no new follow-ups; the design's Git LFS non-goal is proposed at archive.

## Rebase onto main (2026-12-15)

- Migrations renamed to `20261215000001_image_builds` and `20261215000002_project_image_usable`: `main` added `20261214000001_question_addressee`.
- `main` already split `crates/df-db/src/tasks/tests/` (TD-117); its layout kept, this change's split dropped.
- `main` fixed TD-137 (excluded tests); the remaining `internet_tests` list is now TD-146 (written as TD-145; `main` took that ID with iter3-routines, renumbered in the second rebase).
- Adapted to `main`: `sandbox.runtimeImage`/`issuerName` required in the image build config tests; `start_queued_runs` takes `ImageSources` in `main`'s new addressee test.
- Tests after the rebase: nextest df-core 591, df-db + df-orchestrator + dark-factory 1271, df-web + df-agent-channel + df-k8s + df-gateway + df-e2e 2727, all pass; helm unittest 267; `openspec validate --all --strict` 91 ok. E2E not re-run.

## Second rebase onto main (2026-12-15)

- `main` added iter3-routines: `RoutineId`, the `CalendarClock` icon, `routine_tests` and the routines rows of `docs/architecture.md` kept next to this change's; migration `20261214000002_routines` does not collide.
- TD-145 taken by `main`: this change's entry is TD-146, `NEXT_ID` 147.
- Tests after the rebase, in three batches with the test container removed in between (one run of all crates filled its disk): df-db + df-core + df-k8s 1665, df-orchestrator + dark-factory + df-agent-channel 839, df-web 1585, all pass; helm unittest 269, `helm lint` with `deploy/values-dev.yaml`, `openspec validate --all --strict` 91, workspace clippy clean.
