# Proposal

## Why

Every project must name a ready-made sandbox image today, built and published outside Dark Factory. Teams want the image to follow the repository: a Containerfile next to the code, rebuilt when it changes. A new project also can't start without an image, so there is no way to let an agent explore a repository first and suggest its image. ADR-0060 decides how Dark Factory builds project images.

## What Changes

- **Project image source:** a project uses an explicit image, an **image build** from its repository, or the instance's **default image**. **BREAKING:** `projects.image` becomes optional; existing projects keep their image.
- **Default image:** a new instance setting `sandbox.defaultImage`. A project without image and build uses it. A project left without any image (default removed) logs a startup warning, shows the problem on its settings page, and its runs don't start.
- **Image builds:**
  - started by a board member: switching the project to "Build from repository", or "Build image" (also to rebuild an unchanged context); "Cancel build" deletes the build pod;
  - build context: `.dark-factory/` at the current commit of the base branch, read through `contents` (`forge-repo-contents`), at most 200 entries and 900 KiB, no symlinks, with `.dark-factory/Containerfile`;
  - image `<registry prefix>/<project key>:<context hash>-<build number>`; the context hash is SHA-256 over the sorted paths and Git blob SHAs;
  - one pod per build in the build namespace: builder init container without credentials writes an image tarball, `crane` pushes it with the push Secret and reports the digest;
  - deadline (default 30 minutes), optional instance-wide concurrency limit; a new build of a project cancels its running build;
  - logs of builder and pusher stored in the database (last 10 MiB per build), live on a build page.
- **Runs:** a project that builds its image starts runs only while its latest build that wasn't cancelled has succeeded; queued tasks show why they wait. Sandboxes use the built image by digest, pinned at provisioning.
- **Instance configuration:** section `imageBuild` (namespace, registry prefix, push Secret, builder and pusher image and arguments, deadline, resources, concurrency). The feature is offered only when the section is complete.
- **Helm:** `buildNamespace` (create or reference, Pod Security `baseline`, static NetworkPolicy with internet egress and cluster targets), RBAC for pods, pod logs and ConfigMaps there, `imageBuild` values.
- **Protected `.dark-factory/`:** **BREAKING:** `.dark-factory/**` is no longer always rejected by the push checks. It becomes the first default protected glob of every project (with the project's protected path mode, default `approval`); the migration adds it to every stored push policy. Projects can change the mode or remove the glob. An agent can then prepare or update `.dark-factory/Containerfile` through an approved push; a human reviews the PR and starts a build after the merge.
- **E2E:** one fake script stands in for builder and pusher.
- **Tech debt:** TD-117 (split `crates/df-db/src/tasks/tests.rs` into `tasks/tests/`) and TD-99 (drop the unused chart value `image.testProject`) are fixed.

Out of scope:
- **The onboarding guide** (an agent exploring a new repository and suggesting its image): backlog DF-92.
- **Builds triggered by a push to the base branch:** backlog DF-93.
- **Build log retention:** backlog DF-94.
- **Registry-backed layer cache:** backlog DF-95.
- **BuildKit or Buildah as builder:** backlog DF-96.
- **Image builds through `.dark-factory/config.toml` and the `project-config` approval:** backlog DF-32.
- **Image allowlist (ADR-0039):** backlog DF-32. Not needed for builds, whose images live under the operator's registry prefix.
- **Pull secrets for built images:** covered by `sandbox-image-pull-secrets` (dependency).
- **File modes in the build context:** rejected. The forge reads don't expose them; Containerfiles use `COPY --chmod`.
- **TD-34** (`df-core` config defaults don't match the chart): covers runtime image, issuer, `dataKey` and secret-store defaults; this change adds none of them.
- **TD-9, TD-10, TD-15, TD-16, TD-17, TD-20, TD-22, TD-49, TD-66, TD-68, TD-71, TD-76, TD-84, TD-85, TD-89, TD-92, TD-93, TD-97, TD-98, TD-107, TD-115, TD-116, TD-119, TD-120, TD-121, TD-122, TD-127, TD-128, TD-131, TD-132, TD-134, TD-137, TD-138, TD-139:** in crates this change touches, but not in code it changes.
- **TD-51, TD-61, TD-86, TD-90, TD-125** (`crates/df-gateway`): this change only drops the always-protected `.dark-factory/**` rule; none of them is in that code.

## Capabilities

### New Capabilities
- `image-builds`: starting, running, cancelling and logging image builds, the build context and image naming, the feature's configuration, and the project image state that gates runs.

### Modified Capabilities
- `configuration-management` ("Projects"): the project image source, an optional image, the default image.
- `run-orchestration`: runs wait for the project image; the image of a run is resolved at provisioning.
- `helm-deployment`: build namespace, its network policy, RBAC and values.
- `push-checks` ("Protected paths", "Per-project push policy"): `.dark-factory/**` is a default protected glob instead of an always-rejected path.

## Impact

- `crates/df-db`: migration (`projects.image_source`, nullable `image`, `image_builds`, `image_build_logs`, `.dark-factory/**` prepended to `project_push_policies.protected_globs`), `DEFAULT_PROTECTED_GLOBS` in `src/push_checks.rs`, sqlx metadata.
- `crates/df-gateway`: `src/git/checks.rs` drops the always-protected `.dark-factory/**` rule.
- `crates/df-core`: config sections `imageBuild` and `sandbox.defaultImage`, domain types; skill `skills/dark-factory-basics/SKILL.md` (`.dark-factory/**` findings become approvable).
- `crates/df-k8s`: build pod rendering, ConfigMap, watcher and log streaming in the build namespace, startup verification.
- `crates/df-agent-channel`: scheduler gate, image resolution.
- `crates/df-web`: project form, build list and build page with live logs; push policy notice (`src/config_pages/push_policy.rs`).
- ADR-0039 ("Self-protection") and ADR-0060 (Consequences) amended; `design/agent-run.md` §11 and §16, `docs/content/security/git-proxy.md`.
- `deploy/helm/dark-factory`, `design/deployment.md` §3, `crates/df-e2e`, `deploy/e2e`, `deploy/values-dev.yaml`, `deploy/values-e2e.yaml`, `deploy/dev.sh`, `deploy/README.md`.
- Docs: operator setup of image builds, project image how-to, configuration reference.
- Depends on `forge-repo-contents` and `sandbox-image-pull-secrets`.
