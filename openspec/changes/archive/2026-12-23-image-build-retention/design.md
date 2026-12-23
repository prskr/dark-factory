# Design

## Context

`project-image-builds` stores each build's log in `image_build_logs` (lz4 chunks, the last 10 MiB per build) and pushes `<registryPrefix>/<project key>:<context hash>-<build number>` to the operator's registry. Runs pin the digest reference `<image>@sha256:<digest>` in `runs.image` (`run-orchestration`, "Image of a run"). Only the pusher container mounts the push Secret; the chart grants the control plane no Secret access in the build namespace (ADR-0060).

The leader already runs an hourly retention scan for task volumes (`df-orchestrator/src/retention.rs`, `Retention::run`, started in `dark-factory/src/main.rs`). The build pods and the push Secret are reached through `BuildProvider` (`df-core/src/seams.rs`, implemented by `K8sBuildProvider` in `df-k8s/src/builds.rs`); startup checks are in `df-k8s/src/startup.rs` (`verify_build_namespace`, one `SelfSubjectAccessReview` per permission).

## Goals / Non-Goals

**Goals:**
- Bound the database size of build logs and the registry size of built images per project.
- Never delete what a project or a run still needs.
- Keep the push credential out of every pod except the pusher; the control plane uses it only for manifest deletes.

**Non-Goals:**
- GHCR and Docker Hub image deletion through their own APIs: backlog DF-219.
- Deleting build rows: rejected (small, keep the history).
- Per-project retention: rejected.
- Images of deleted projects: backlog DF-236.
- Images of builds without a recorded digest (cancelled or failed after the push, D1): backlog DF-234.
- Registries served only over plain `http` (D5): backlog DF-235.
- Registry garbage collection of unreferenced blobs: the operator's registry setting.

## Decisions

### D1: Which builds are due

A build is **due** when it is finished (`succeeded`, `failed`, `cancelled`), `finished_at < now - retentionSeconds`, and it is neither the project's latest `succeeded` build nor its latest finished build (by `number`). The rule lives in one SQL function, `build_retention_due`, which both the due-builds query and the in-use check of D3 use. One `df-db` query returns the due builds with `log_deleted_at IS NULL` or (`digest IS NOT NULL AND image_deleted_at IS NULL AND image_delete_error IS NULL`).

The latest successful build is kept whatever the project's image source is. When newer builds were cancelled it is the project image (`decisive_build_id` ignores cancelled builds, `image-builds` "Project image state"), and runs started from it may still be running.

Only a build with a recorded `digest` loses its image. A build that was cancelled while its pusher pushed, or that failed after the push (termination message lost), has an image under `image_ref` but no digest; that image stays in the registry (non-goal; a later fix can resolve the tag with `HEAD /v2/<repository>/manifests/<tag>`).

Alternatives: keep only the decisive build (`decisive_build_id`). Rejected: after a failed build the decisive build is the failure; the latest successful build would be deleted while runs started from it may still run, and a cancelled newer build would make it the project image again.

### D2: Data model

Migration on `image_builds`:

```sql
ALTER TABLE image_builds
    ADD COLUMN log_deleted_at     TIMESTAMPTZ,
    ADD COLUMN image_deleted_at   TIMESTAMPTZ,
    -- The registry's refusal (D5 `Refused`); set once, never retried.
    ADD COLUMN image_delete_error TEXT;
```

Deleting a log is one transaction: `DELETE FROM image_build_logs WHERE build_id = $1` and `SET log_deleted_at = now()`. `log_dropped_bytes` stays as it is (the page doesn't show it once the log is gone).

### D3: Images in use

A manifest delete removes the digest for every tag of the repository (verified against registry:2 and Zot, task 1.1), so the guard compares repository and digest, not the full reference. `runs.image` holds `<image_ref>@<digest>` (`ImageBuild::digest_reference`), whose tag differs per build. An image is in use when:
- a run with `ended_at IS NULL` has a `runs.image` with the same repository (the build's `image_ref` without its tag) that ends in `@<digest>`, also when it was pinned through another build with the same digest;
- a build of the project that is not due at `now` (D1) — the kept builds and any build still within its retention time — has the same `digest`.

Order per image: check (one short query), then the HTTP call outside any transaction, then record the result in its own transaction. No row lock is held across the call. A run that pins the image between check and call is possible only through the project's latest successful build, which is never due (D1) and whose digest the check already protects; so the window does not matter.

A project with the source "Image" whose reference names a digest that Dark Factory built is not protected; the docs say so.

### D4: Push credentials

`BuildProvider` gets `push_credentials() -> Result<Option<Vec<u8>>, ProviderError>`: the `.dockerconfigjson` key of `imageBuild.pushSecret` in the build namespace, read on every scan (a rotated Secret takes effect at the next scan), `None` when the Secret doesn't exist. `K8sBuildProvider` reads it with `Api<Secret>::get_opt`.

The chart's Role gets `secrets: [get]` with `resourceNames: [<pushSecret>]`; `verify_build_namespace` adds one `SelfSubjectAccessReview` for `get secrets/<pushSecret>`.

Host and repository of a delete come from the build's recorded `image_ref` (`registry.example.org` and `df/df` of `registry.example.org/df/df:ab12…-5`), not from the current `registryPrefix`, so images pushed before the operator changed the prefix are deleted on the registry that holds them. The credential is the `auths` entry whose key equals that host, also when the key is written with a scheme (`https://registry.example.org`): `kubectl create secret docker-registry` writes the key verbatim as `--docker-server` was passed, with or without the scheme, next to `username`, `password` and `auth` (verified, task 1.1). `auth` (base64 `user:password`) and `username`/`password` are read. `identitytoken` is an OAuth2 refresh token in Docker's config (`POST <realm>` with `grant_type=refresh_token`): neither tested registry issues refresh tokens — registry:2 delegates token issuing to its external realm, and Zot's own token endpoint returns `token`/`access_token` only (verified, task 1.1) — so the client does not support `identitytoken`, and an entry with only `identitytoken` counts as no credential. Realms that do issue refresh tokens (Docker Hub, GHCR) stay unverified (DF-219).

A configuration fault is never recorded on a build, because the operator can fix it: no `auths` entry for the host, a 401 or 403 from the token endpoint, or a 401 after credentials were sent. The scan logs an error naming the Secret and the host, skips the remaining images of that host for this scan, and tries again at the next scan.

The credential is held in memory for one scan, never logged, and wrapped in `secrecy::SecretString` (workspace dependency).

### D5: OCI delete client

`df-orchestrator/src/image_builds/registry.rs`, on `reqwest` (already a dependency of `df-orchestrator`):

1. `DELETE https://<host>/v2/<repository>/manifests/<digest>` with `Accept` for OCI and Docker manifests, without credentials.
2. On 401 with `WWW-Authenticate: Basic`: repeat with Basic auth (verified: registry:2 and Zot with htpasswd answer `Basic realm="…"`, task 1.1).
3. On 401 with `WWW-Authenticate: Bearer realm=…,service=…,scope=…`: `GET <realm>?service=…&scope=repository:<repository>:delete` with Basic auth, then repeat with `Authorization: Bearer <token>` (`token` or `access_token` of the answer). The realm must be `https`; an `http` realm is a configuration fault (D4), so the credential never leaves TLS. The Basic credential goes to the `https` realm host the registry names; the docs say so. Verified against registry:2 with token auth (task 1.1): the challenge of a manifest delete carries `scope="repository:<repository>:delete"`, so the constructed scope matches the challenge, and a token without the delete action is answered 401 `insufficient_scope` with that scope in the challenge.
4. Outcomes, each a variant of the client's result (verified against registry:2 2.8.3 and Zot 2.1.24, task 1.1):
   - 202 and 200: `Deleted` (both registries answer 202 with an empty body). 404: `Deleted` (already gone) — registry:2 answers `MANIFEST_UNKNOWN`, Zot `MANIFEST_UNKNOWN` or, once the delete emptied the repository, `NAME_UNKNOWN`.
   - 405, or an error code `UNSUPPORTED` on a 4xx answer: `Refused`, recorded with the status line and the registry's first error message (`errors[0].message`), truncated to 200 characters, never retried. Verified: registry:2 with delete disabled answers 405 with code `UNSUPPORTED` and message "The operation is unsupported."
   - token endpoint 401/403, 401 after credentials were sent (including a repeated `insufficient_scope`), a 403 from the registry (error code `DENIED`: the credential lacks the delete right), an `http` realm: `ConfigFault` (D4), nothing recorded. Verified on Zot: a valid credential without the delete action gets 403 `DENIED`, "requested access to the resource is denied" — the operator can grant the right, so nothing is recorded and the next scan tries again; registry:2 with token auth answers 401 `insufficient_scope` for the same situation; registry:2 with htpasswd has no per-user rights.
   - other 4xx: `ConfigFault` as well (unknown answers are not made permanent).
   - 5xx and transport errors (timeouts, TLS errors, connection refused): `Unavailable`, nothing recorded. An `UNSUPPORTED` code counts only on a 4xx answer; on a 5xx answer it stays `Unavailable`.

Redirects are not followed (`reqwest::redirect::Policy::none()`) for the delete and token requests. Timeout 30 s per request. The image phase of a scan stops at the first `Unavailable` answer, so a registry that doesn't answer costs one timeout per scan, not one per image; at most 50 image deletes per scan, so a large backlog after an upgrade spreads over hours (the remaining builds are due again next hour).

Registries served only over plain `http` (pushed with `crane --insecure` through `pusher.args`) are not supported: their deletes end as `Unavailable` (TLS error) at every scan, which the control plane logs. Non-goal; the docs say so.

Alternatives: an OCI client crate (`oci-client`). Rejected: we need one call and the token handshake; a crate brings pull/push code and its own TLS stack choices. A delete pod running `crane delete` with the push Secret: rejected by the board (decision recorded in ADR-0076): one pod per delete, and the result comes back only through logs or the termination message.

### D6: Where it runs

A loop of its own in `df-orchestrator`, `BuildRetention`, next to `Retention` (task volumes) and `TaskRetention` (change `task-retention`), with the same `every_period_while_leader` helper and stop signal, hourly. `dark-factory/src/main.rs` starts it on the leader only when `imageBuild` is enabled, with the `BuildProvider` and the registry client. Each scan, `BuildRetention::scan(now)`:

1. due builds (D1); delete each due log (D2);
2. read the push credentials once (D4); `None` or an error: log an error naming the Secret, skip images;
3. for each due image (up to 50): check D3, delete (D5), record `Deleted` or `Refused`. `ConfigFault` skips the remaining images of that host; `Unavailable` ends the image phase of this scan.

Each build is its own transaction; a database failure is logged and the scan goes on, like volumes. The stop signal is observed between builds.

Alternative: a step inside `Retention`'s scan after the volumes. Rejected to match `task-retention`, which also adds its own loop: each retention job is started, stopped and tested on its own, and a slow registry doesn't delay the volume scan.

**Relation to `task-retention`:** the two jobs delete different data and don't depend on each other. Task retention deletes only trees without a run that has not ended, and keeps the `runs` rows, so it never removes a run that keeps an image (D3). Its gauge `df.storage.table_size` (D12 there) lists the content tables; this branch adds `image_build_logs` to that list in `task-retention`'s design and task, so operators see the effect of build retention. Unlike task retention, build retention is on by default and has no grace period after a change: build logs and replaced images are operational data, not user content (board decision).

### D7: Configuration

`ImageBuildConfig::retention_seconds: u64`, default 604800; config validation rejects values below 3600 (one scan interval) with an error naming `imageBuild.retentionSeconds`. Helm value `imageBuild.retentionSeconds`, schema `integer`, `minimum: 3600`.

### D8: Build page

`df-web/src/image_builds/page.rs`: the log section shows "Log deleted on <time>." (`short_time`, formatted like the other times of the page, `df-web/src/components/time.rs`) when `log_deleted_at` is set, without the "Wrap lines" switch. The Image row appends "Deleted on <time>" (`image_deleted_at`) or "Not deleted: <error>" (`image_delete_error`), escaped. The Digest row stays.

### D9: Tests without a registry in e2e

The e2e environment uses a fake build script and no registry (`deploy/e2e/fake-build.sh`), and it has no way to trigger the hourly scan. So:
- The retention rule (D1, D3, D6) is tested in `df-orchestrator` against PostgreSQL, calling `BuildRetention::scan(now)` with a `now` after the retention time, with a fake `BuildProvider` and a fake registry seam (like `lifecycle_event_tests.rs` does for volumes).
- The OCI client (D4, D5) is tested against an in-process HTTP stub: Basic, Bearer handshake, `http` realm, redirects not followed, 202, 404, 405, `UNSUPPORTED`, 401 after credentials, token endpoint 403, 500, transport error.
- The build page (D8) is tested by `df-web` router tests, and the browser view by one e2e test that seeds a build with `log_deleted_at` and `image_deleted_at` set through the `df-e2e` database helpers.
- The RBAC rule is tested by an e2e test that runs a `SubjectAccessReview` for the control plane's ServiceAccount in the e2e cluster, which has image builds enabled.
- Task 1.1 verified the points of D4 and D5 with the OCI requests against `registry:2` (2.8.3, with `REGISTRY_STORAGE_DELETE_ENABLED=true` and once with delete disabled, with htpasswd and with token auth) and Zot (2.1.24, without auth and with htpasswd and access control); the results are recorded in D4 and D5. How GHCR and Docker Hub answer the OCI delete is unverified; DF-219 covers those registries.

## Risks / Trade-offs

- **The control plane holds the push credential** → it can push to and delete under the registry prefix. Mitigation: read per scan and dropped after it, `resourceNames` limits RBAC to one Secret, deletes only digests recorded by builds (ADR-0076).
- **A registry that accepts the delete but keeps the blobs** → space comes back only after the registry's garbage collection; the docs say so.
- **Same image pushed under another project or tag outside Dark Factory** → a manifest delete by digest removes all tags of that digest in the repository. The repository is `<registryPrefix>/<project key>`, which only Dark Factory pushes to; the docs say the prefix is Dark Factory's.
- **Clock skew between replicas** → irrelevant at hour/day granularity.

## Migration Plan

- One additive migration (D2); existing builds start with `NULL` columns, so the first scan after the upgrade deletes all logs and up to 50 images per hour that are already due.
- The chart's Role change takes effect with the upgrade; a control plane started against an old Role fails startup verification naming `get secrets/<pushSecret>`. The upgrade notes (`docs/content/operations/upgrades.md`) say so.
- Rollback: the columns are ignored by the old version; deleted logs and images stay deleted.

## Open Questions

None.
