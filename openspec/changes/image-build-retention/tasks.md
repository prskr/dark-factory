# Tasks

## 1. Verify first

- [ ] 1.1 Verify the unverified points of design D4 and D5 against `registry:2` (`REGISTRY_STORAGE_DELETE_ENABLED=true`, and once with delete disabled) and Zot, started locally with Podman or Docker if a socket is available, otherwise in a scratch cluster:
  - the `auths` key form `kubectl create secret docker-registry` writes (host with or without `https://`);
  - whether these registries issue `identitytoken` and how the refresh-token flow works (`POST <realm>` with `grant_type=refresh_token`); decide whether the client supports it (D4);
  - the answers to a manifest delete: 202, 404, delete disabled (405 or `UNSUPPORTED`), and a valid credential without delete rights (403 `DENIED` or other);
  - the Bearer challenge's `scope` for a delete.
  Record the results in design D4/D5 and drop "(unverified)" or change the design before task 3. GHCR and Docker Hub stay unverified (DF-219).

## 2. Configuration and data model

- [ ] 2.1 Write failing tests, then add `retention_seconds` (default 604800, below 3600 rejected naming `imageBuild.retentionSeconds`) to `df-core/src/config/image_build.rs` (design D7). Verify with `cargo nextest run -p df-core` for the default, an override and 60.
- [ ] 2.2 Write the migration of design D2 (`log_deleted_at`, `image_deleted_at`, `image_delete_error`), extend `ImageBuild` and its queries, add the due-builds query (D1), `delete_log`, `record_image_deleted`, `record_image_refused` and the in-use check by repository and digest (D3), and regenerate `.sqlx/`. Verify with `df-db` tests against PostgreSQL for each case of the scenarios "Old failed build", "Latest failure kept", "Latest cancelled build kept", "Within the retention time", "Project switched to an image", "Active builds untouched", "Build without a digest", "Pinned by a running run", "Same digest as a kept build" and "Same digest pinned through another due build" at the query level.

## 3. Push credentials and OCI client

- [ ] 3.1 Write failing tests, then add `push_credentials()` to `BuildProvider` (`df-core/src/seams.rs`), implement it in `K8sBuildProvider` (`df-k8s/src/builds.rs`) and the fake in `df-core/src/testing/build_provider.rs` (design D4). Verify with a `df-k8s` test of a present and a missing Secret.
- [ ] 3.2 Write failing tests, then give `RequiredPermission` (`df-k8s/src/startup.rs`) an optional resource name, pass the push Secret name to `verify_build_namespace` (caller `dark-factory/src/sandbox.rs`), and check `get secrets/<pushSecret>`. Verify with a test for "Missing push Secret permission".
- [ ] 3.3 Write failing tests, then implement the `.dockerconfigjson` lookup for the host of the build's `image_ref` (`auth`, `username`/`password`, `identitytoken` per task 1.1, no entry) in `df-orchestrator/src/image_builds/registry.rs` (design D4). Verify with unit tests for each form and for "Registry prefix changed"; no test output or log contains the password.
- [ ] 3.4 Write failing tests, then implement the OCI delete client (design D5) behind a registry seam the retention scan calls, with the outcomes `Deleted`, `Refused`, `ConfigFault` and `Unavailable`. Verify against an in-process HTTP stub for "Registry deletes the image" (Basic and Bearer handshake, path from `image_ref`), "Registry without delete support" (405 with the registry's error message, and `UNSUPPORTED`), "Image already gone" (404), "Registry not reachable" (transport error and 500), "Credential rejected" (401 after credentials, token endpoint 403), an `http` token realm, a redirect not followed, and the 30 s timeout.

## 4. Retention scan

- [ ] 4.1 Write failing tests, then implement the `BuildRetention` loop and `BuildRetention::scan(now)` (design D6) next to `Retention`, with `every_period_while_leader`; start it in `dark-factory/src/main.rs` on the leader when image builds are enabled. Verify in `df-orchestrator` tests against PostgreSQL, with the fake `BuildProvider` and a fake registry seam, for every scenario of "Build retention" and "Images in use are kept" ("Pinned by a running run": the image is deleted by the first scan after run 3 ended), and for the scan's handling of each registry outcome: "Registry deletes the image" and "Image already gone" record the delete, "Registry not reachable" records nothing and sends no further delete in that scan, "Credential rejected" and "No credential for the registry host" record nothing and log the Secret and host, "Push Secret missing", and the cap of 50 image deletes per scan.
- [ ] 4.2 Write a failing test, then make sure a refused delete (`image_delete_error` set) is not sent again by a later scan. Verify with the fake registry counting calls ("Registry without delete support").
- [ ] 4.3 If `task-retention`'s `df.storage.table_size` gauge (`StorageMetrics`) exists when this task is done, add `image_build_logs` to its table list and extend its test (its design D12 lists the table already). Otherwise nothing to do here.

## 5. Build page

- [ ] 5.1 Write failing tests, then show "Log deleted on <time>." and the Image row notes "Deleted on <time>" and "Not deleted: <error>" (escaped) in `df-web/src/image_builds/page.rs` (design D8). Verify with `df-web` router tests for "Deleted log and image", "Refused delete" and "Build without a digest" (no note), and that a registry error with HTML renders as text.
- [ ] 5.2 Add one e2e test `build_page_shows_deleted_log_and_image` in `crates/df-e2e/tests/image_build.rs` that seeds a finished build with `log_deleted_at` and `image_deleted_at` through the `df-e2e` database helpers and checks the page in the browser (skill `e2e`).

## 6. Helm chart

- [ ] 6.1 Write failing Helm unit tests in `deploy/helm/dark-factory/tests/image_build_test.yaml`, then add `secrets: [get]` with `resourceNames: [<pushSecret>]` to the Role in `deploy/helm/dark-factory/templates/build-namespace.yaml`, and `imageBuild.retentionSeconds` to `deploy/helm/dark-factory/values.yaml`, `deploy/helm/dark-factory/values.schema.json` (`integer`, `minimum: 3600`) and the rendered configuration (`dark-factory.imageBuildConfig` in `deploy/helm/dark-factory/templates/_helpers.tpl`). Verify with tests for "Default retention" and "Too short retention".
- [ ] 6.2 Add one e2e test `control_plane_reads_only_the_push_secret` in `crates/df-e2e/tests/image_build.rs` that runs a `SubjectAccessReview` for the control plane's ServiceAccount in the e2e build namespace, for "No Secret access" and "Push Secret readable" (`get` on the push Secret allowed; `list secrets` and `get` on another Secret denied) (skill `e2e`).

## 7. Docs and records

- [ ] 7.1 Update the published docs: `docs/content/operations/image-builds.md` (retention rule; only builds with a recorded digest lose their image; `imageBuild.retentionSeconds`; the control plane reads the push Secret and needs delete rights; registries that support the OCI delete and that GHCR and Docker Hub are unverified (DF-219); plain-`http` registries unsupported; the Basic credential goes to the `https` token realm the registry names; blobs stay until the registry's garbage collection; the registry prefix belongs to Dark Factory; a project with source "Image" naming a built digest is not protected), `docs/content/operations/upgrades.md` (new Role rule; the first scan deletes everything already due), `docs/content/security/sandbox.md` if it says the control plane has no access to the push Secret, and the chart's `deploy/helm/dark-factory/README.md`. Verify with `just docs-build`.
- [ ] 7.2 Update `docs/architecture.md` (`df-orchestrator`: `BuildRetention` and the OCI delete client; `df-k8s`: the push Secret read) and `design/deployment.md` (section 2.1 "The control plane cannot read Secrets there" and the RBAC table in section 3).
- [ ] 7.3 Set ADR-0076 to Accepted and add "Amended by ADR-0076" to ADR-0060's status line when the change is archived.
