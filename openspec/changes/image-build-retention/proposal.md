# Proposal

## Why

Image builds (`project-image-builds`) keep every build's log (up to 10 MiB) in the database and every built image in the operator's registry forever. Both grow with each build, and nothing removes them. Backlog DF-94.

## What Changes

- **Retention rule:** per project, the latest successful build (the project image, also when newer builds were cancelled) and the latest finished build are kept. Every other finished build (`succeeded`, `failed`, `cancelled`) loses its log, and its image if it has a recorded digest, `imageBuild.retentionSeconds` after it finished (default 604800, 7 days). The build itself stays in the build list.
- **Images in use stay:** a digest that a run which has not ended has pinned (through any build) is not deleted, and neither is a digest that a kept build also has.
- **Log deletion:** the stored chunks of the build are deleted; the build page shows "Log deleted on <time>." instead of the log.
- **Image deletion:** the control plane reads the push Secret and deletes the manifest by digest with the OCI distribution API (`DELETE /v2/<name>/manifests/<digest>`), through its own small client on `reqwest`. Host and repository come from the build's recorded image name. The build page's Image row shows "Deleted on <time>". A registry that doesn't support the delete (405, `UNSUPPORTED`) is not asked again for that build: the page shows "Not deleted: <registry error>". Whether GHCR and Docker Hub answer so is unverified. Configuration faults (no credential for the host, credential rejected), network errors and 5xx answers record nothing and are tried again in the next scan.
- **When:** hourly, in a loop of its own on the leader (`BuildRetention` in `df-orchestrator`, next to `Retention` and `TaskRetention`), started only when image builds are enabled.
- **Configuration:** `imageBuild.retentionSeconds` in the instance configuration and as a Helm value.
- **Helm RBAC:** the control plane may `get` the push Secret (by name, `resourceNames`) in the build namespace; startup verification checks it. This reverses ADR-0060's "the control plane never reads it".
- **ADR-0076** (new): the control plane deletes replaced project images with the push Secret. Amends ADR-0060.

Out of scope:
- **Deleting images on GHCR and Docker Hub** through their own APIs: backlog DF-219.
- **Deleting the builds themselves** (rows in `image_builds`): rejected. A row is small and keeps the history of who built what.
- **A retention value per project:** rejected. One instance value is enough until a project asks for another.
- **Images of builds without a recorded digest** (cancelled while pushing, or failed after the push): they stay in the registry. Backlog (proposed at archive).
- **Registries served only over plain `http`:** not supported, documented. Backlog (proposed at archive).
- **Images of deleted projects:** the builds of a deleted project are deleted with it (`ON DELETE CASCADE`), and their images stay in the registry. Backlog (proposed at archive).
- **Images that registries keep after a manifest delete** (blobs until the registry's garbage collection): the operator's registry settings.
- **TD-20, TD-34, TD-127** (`deploy/helm/dark-factory/values.yaml`): this change adds one key there and changes none of the values those entries are about.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `image-builds`: new requirements for the retention of logs and images and for deleting images from the registry; the build page shows deleted logs and images; startup verification checks access to the push Secret; "Builder without credentials" says that of the build pod only the pusher gets the push Secret.
- `helm-deployment`: the build RBAC grants `get` on the push Secret; new value `imageBuild.retentionSeconds`.

## Impact

- **Code:** `df-core` (`ImageBuildConfig::retention_seconds`, a seam for reading the push credentials and deleting a manifest), `df-db` (migration with `log_deleted_at`, `image_deleted_at`, `image_delete_error` on `image_builds`; queries for builds due for retention), `df-k8s` (read the push Secret, startup check), `df-orchestrator` (`BuildRetention` loop, OCI delete client), `dark-factory` (`main.rs` starts the loop, `sandbox.rs` passes the push Secret name to the startup check), `df-web` (build page), Helm chart (`build-namespace.yaml` Role, `_helpers.tpl`, values, schema), docs (`docs/content/operations/image-builds.md`), and the `task-retention` change (`image_build_logs` in its storage gauge).
- **Dependencies:** `base64` becomes a dependency of `df-orchestrator` (already a workspace dependency); nothing new in the workspace.
- **Domain model:** glossary term **Build retention** added. ADR-0076 added; ADR-0060 amended (the control plane reads the push Secret).
- **Security:** the control plane gets the push credential. It can push and delete under the registry prefix; it uses it only for deletes of digests it recorded.
