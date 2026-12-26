# Tasks

Each test is written first and fails before the code changes.

## 1. Definition and configuration (df-core)

- [x] 1.1 In `crates/df-core/src/sidecar/tests.rs`, write tests for "Size limit without a scratch path", "Invalid size limit" (`0`, `lots`) and "Ephemeral storage request above the scratch size limit", and one that a sidecar with `ephemeral-storage` in `resources.limits` is refused; then add `scratch_size_limit` and `SidecarField::ScratchSizeLimit` to `crates/df-core/src/sidecar.rs` and change `check_resources` (design D1, D4). Verify: `cargo nextest run -p df-core`
- [x] 1.2 In `crates/df-core/src/config/tests.rs`, write a test for "Limit in the instance defaults" and one that a default ephemeral storage request is accepted; then add the check to `SandboxProvisioningConfig::validate` in `crates/df-core/src/config.rs` (design D2). Verify: `cargo nextest run -p df-core`
- [ ] 1.3 Name the refused entry in the rows of `sandbox.sidecarDefaultResources` in `crates/df-agent-channel/docs/configuration.md`, `crates/df-k8s/README.md` and `deploy/helm/dark-factory/README.md`, and in the comment in `deploy/helm/dark-factory/values.yaml`. Verify: `just docs-build`

## 2. Stored sidecars (df-db)

- [ ] 2.1 Write a migration test in `df-db` (pattern: `crates/df-db/src/tasks/tests/retention_migration.rs`) with the three rows of the table in design D5: each stored definition reads back as the expected `SidecarSpec`; then add the migration under `crates/df-db/migrations/`. Verify: `cargo nextest run -p df-db` (needs a container socket)
- [ ] 2.2 Add the two breaking changes and the migration to `docs/content/operations/upgrades.md`, "Sidecar settings". Verify: `just docs-build`

## 3. Pod (df-k8s)

- [ ] 3.1 In `crates/df-k8s/src/render/tests/sidecars.rs`, write one test per scenario: "Data directory with a size limit" (replaces `a_scratch_path_is_an_empty_dir_with_the_ephemeral_storage_limit`), "Data directory without a size limit", "Scratch size limit stays off the container", "Request without a limit" and "Limit of the operator on the agent container"; then use `scratch_size_limit` in `crates/df-k8s/src/render/sidecars.rs`. Verify: `cargo nextest run -p df-k8s`
- [ ] 3.2 Update `docs/content/operations/sandbox-nodes-and-resources.md`: in "Sidecars", what counts for the pod's disk use, the scratch size limit, and that a sidecar has no ephemeral storage limit and why; in "Your own LimitRange", the effect of a default ephemeral storage limit; in "Ephemeral storage for read-only workspaces", that a limit in `sandbox.resources` applies to the whole pod and how to size it with sidecars (design D3). Verify: `just docs-build`
- [ ] 3.3 Update the row `sandbox is gone: Evicted` in `docs/content/operations/troubleshooting.md`: `Usage of EmptyDir volume "scratch-<sidecar>" exceeds the limit` means the sidecar's scratch size limit; `Pod ephemeral local storage usage exceeds the total limit of containers` means `sandbox.resources.limits.ephemeral-storage` or a `LimitRange`. Remove advice to clear a limit on a sidecar, if the row has it by then. Verify: `just docs-build`

## 4. Form (df-web)

- [ ] 4.1 Update the sidecar page boards of "Config - Project sidecars" in PenPot (skill `penpot`): no ephemeral storage limit, "Scratch size limit" next to "Scratch path"; adjust their rows in `docs/design-workflow.md` if the seed changes. Verify: the boards are approved before 4.2
- [ ] 4.2 In `crates/df-web/src/config_pages/tests/sidecars.rs`, write router tests for "Scratch directory with a size limit", for the errors of "Size limit without a scratch path" and "Invalid size limit" at the field with nothing stored, and one that the page has the ephemeral storage request but no limit field; then change `crates/df-web/src/config_pages/sidecars/form.rs` (design D1). Verify: `cargo nextest run -p df-web` (needs a container socket)
- [ ] 4.3 Update the field table of `docs/content/using/sidecars.md` (rows "Resources" and "Start") and say in "How sidecars run" that a run ends when a scratch directory grows above its limit. Verify: `just docs-build`

## 5. Checks

- [ ] 5.1 Run `cargo clippy --all-targets --all-features -- -D warnings`, `cargo nextest run --workspace` and `openspec validate sidecar-scratch-size-limit --strict`; name the container-backed tests that could not run
