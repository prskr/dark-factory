# ADR-0076: The control plane deletes replaced project images with the push Secret

- **Status:** Proposed (change `image-build-retention`)
- **Date:** 2026-12-15
- **Related:** [ADR-0060](0060-project-image-builds.md)

## Context

Every image build pushes a new image to the operator's registry (ADR-0060), and nothing deletes the images of replaced builds. Deleting one needs a registry credential with delete rights. ADR-0060 gives that credential only to the pusher container of a build pod; "the control plane never reads" the push Secret.

## Decision

- The control plane reads the push Secret (`get`, limited by `resourceNames` to that Secret) once per retention scan and deletes the manifests of replaced builds by digest with the OCI distribution API (`DELETE /v2/<name>/manifests/<digest>`), through its own small client.
- It deletes only digests that builds recorded, never one that a kept build or a run that has not ended uses.
- Registries that don't support the OCI delete keep the image; the refusal is recorded once and shown on the build page. GHCR and Docker Hub are expected to be such registries (unverified).

This amends ADR-0060: the control plane reads the push Secret.

## Consequences

- The control plane holds a credential that can push to and delete under the registry prefix, in memory, for the length of a scan.
- No extra pod per delete; the result of each delete is a plain HTTP answer the control plane records directly.
- Registry-specific APIs (GitHub Packages, Docker Hub) need a further credential and are a separate change (backlog DF-219).

## Alternatives considered

- **A delete pod in the build namespace** (pusher image, `crane delete`, the push Secret mounted): keeps ADR-0060's rule that only build pods see the credential, but needs one pod per delete (or per batch) and returns results only through logs or the termination message. Rejected by the board.
- **An OCI client crate:** rejected. Only the manifest delete and the token handshake are needed.
- **Leaving image cleanup to the registry's retention rules:** rejected as the only answer, because the registry doesn't know which image a project or a run still uses. It stays the answer for registries that refuse the OCI delete.
