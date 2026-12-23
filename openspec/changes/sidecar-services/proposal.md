# Proposal

## Why

Agents can only test what runs inside their own container. They can't start a database or drive a browser: the sandbox has no nested containers (ADR-0023). Peter's leading use case is a **Playwright MCP server as a sidecar**: the agent starts the app in its container and drives a browser against `localhost` to check what it built. Local services such as PostgreSQL or Redis to develop against, and helpers like the Dex of this repository's `compose.yml`, are the second kind (`design/agent-run.md` §15). Most of them need configuration or init scripts from the repository. This change is Kaneo DF-34 ("Sidecar services").

## What Changes

- **Sidecars per project (UI, admins only):** a new "Sidecars" tab of the project settings page, shown only to `admin` like Integrations. Fields: name, image, optional command and args, ports, env (plain values), optional resources, start probe and timeout, scratch path, purpose text, MCP endpoint, shared directory and repository files. Agents can't add or change sidecars.
- **Native Kubernetes sidecars:** every **task run** of the project gets each sidecar as an init container with `restartPolicy: Always`. The agent container starts only after every sidecar's start probe passed. Sidecars stop with the pod. Chat runs get no sidecars.
- **Snapshot per run:** the run stores the project's sidecar set when the run is created (same transaction). The pod, the run instructions and `Assign` all use it.
- **Stateless:** sidecars keep no state across runs. An optional scratch path is an empty `emptyDir` each run.
- **Files from the repository:** a sidecar's file entries (`path` in the repository, `mount` in the sidecar; a file or a directory) are read from one commit of the project's **base branch**, never from a task branch or the working copy, which the agent can change. Files under the project's hidden paths are refused. The commit is resolved at the run's first provisioning attempt and stored on the run. The files go into one `ConfigMap` per run, owned by the pod, and are mounted read-only (Dex's `dev/dex.yaml`, PostgreSQL init scripts). Reading reuses the forge file access and the limits of image builds (200 files, 900 KiB per run). A missing path or an unreachable forge ends the run `provisioning_failed` with the sidecar's name.
- **Reachability at `localhost`:** containers share the pod's network. The agent's `NO_PROXY` gets `localhost,127.0.0.1,::1`, so HTTP clients that honour the proxy variables don't send loopback traffic to the gateway (this applies to every run).
- **Start failures fail fast:** an image pull failure, a container that can't be created, or the first termination of a sidecar before the agent started (a kill by the start probe included) ends the run `sandbox_lost` with a reason that names the sidecar. A run with sidecars gets the connect timeout plus the sum of its sidecars' start timeouts plus 30 s as its connect deadline, so image pulls keep the whole connect timeout and a failing probe always ends the run with the sidecar's reason.
- **MCP sidecars:** a sidecar with an MCP endpoint (port and path, Streamable HTTP) is registered by the runtime in ACP `session/new` and `session/load` as a stdio server named after the sidecar, after `factory` and `ext`. Like `ext`, it runs `factory-agent mcp-relay`, so every harness supports it. The relay accepts plain `http://` for loopback hosts only.
- **Egress:** every sidecar gets the agent's proxy settings. The network policy already lets every container of the pod reach the gateway, so a switch would not be a boundary. Traffic through the proxy follows the task's allowlist, shows in the egress log and raises network-access requests, as for the agent.
- **Shared directory at `/var/factory/shared`:** an `emptyDir` (size limit `sandbox.sharedDirSizeLimit`, chart default `1Gi`) in the agent container and in every sidecar with `shared_dir`. The harness gets full access to `/var/factory/shared` under Landlock, and `write_artifact` accepts files below `/var/factory/shared`, so screenshots become artifacts.
- **Resources with instance defaults:** resources per sidecar are optional, with no ceiling. Missing values come from the new chart value `sandbox.sidecarDefaultResources` (requests `100m`/`128Mi`, limits `1`/`1Gi`, merged per resource), so sidecars pass the namespace quota without own values. A pod that the namespace `ResourceQuota` can never admit (a container without CPU or memory values under a quota that tracks them, after the defaults of an operator's own `LimitRange` are applied, or a total above a hard value) is not created; the run ends `provisioning_failed` with a clear reason instead of being requeued forever as `capacity`.
- **Pod security:** sidecars get the agent's container security context (user 1000, no privilege escalation, all capabilities dropped, RuntimeDefault seccomp) and no factory volume: no runtime image, no certificate, no `/run/factory`, no task volume, no Landlock.
- **Per-run network policy before the pod:** the control plane creates the per-run policy first and sets the pod as owner afterwards, so the policy exists before any container starts; when the network plugin enforces it is the plugin's property, stated in the security docs. This applies to every run.
- **Run instructions:** the "Sandbox" section of the system prompt lists the run's sidecars with name, ports, purpose, MCP server name and shared directory, and names `/var/factory/shared` as writable when mounted.
- **Sidecar logs for humans:** while the run's pod exists, the task page lists the sidecars and opens a sidecar's last log lines in a modal, rendered like the build log (Kubernetes API, desktop only).
- **BREAKING (operators):** the control plane's sandbox Role gets `get` on `pods/log`, `list` on `resourcequotas` and `limitranges` and `create`/`get`/`delete` on `configmaps`. A custom Role without them fails the startup check.

Out of scope:
- **Sidecars in the repository file and the image allowlist** (`.dark-factory/config.toml`, ADR-0039): Kaneo DF-32. A repository sidecar will carry its whole definition, resources included (ADR-0039 amended by this change).
- **Per-project image pull secrets:** Kaneo DF-36. Until then sidecar images use the instance-wide `sandbox.imagePullSecrets`.
- **Sidecar resources per sandbox profile:** Kaneo DF-146.
- **Seed data through lifecycle hooks:** Kaneo DF-33.
- **Sidecar files from a task branch or the working copy, or files that change during a run:** rejected; only reviewed files from the base branch, read once per run (design D17).
- **Reading the repository's `.mcp.json` for sidecars:** rejected; the `mcp` field works for every harness, and Claude Code already loads `.mcp.json` on its own (design D5).
- **A factory tool that reads sidecar logs for the agent:** backlog (proposed at archive).
- **Agent environment from a sidecar** (for example `DATABASE_URL`): backlog (proposed at archive). Until then the purpose text carries connection details.
- **Sidecars on VM sandboxes:** Kaneo DF-69. The VM design of PR #90 runs the same Pod with `podman kube play`, so sidecars can come along; that change translates them, and refuses runs with sidecars until it does (design D16).
- **Live `df-k8s` tests in CI:** Kaneo DF-70 (TD-138); this change relies on fixture and e2e tests (design, open question 1).
- **Sidecar state across runs** (data mode `task`): rejected, sidecars are stateless.
- **Presets** (for example Playwright MCP): rejected; the how-to gives examples.
- **Sidecar logs after the pod is gone:** rejected.
- **SSE MCP transport:** rejected. Streamable HTTP replaces it.
- **Shared process namespace, privileged sidecars, Docker daemons:** rejected (ADR-0023, design §15).

## Capabilities

### New Capabilities
- `sidecar-services`: sidecar definition per project, start gate and start failures, localhost reachability, statelessness, files from the base branch, egress, shared directory, isolation, run instructions and sidecar logs.

### Modified Capabilities
- `configuration-management`: the admin-only "Sidecars" tab of the project settings page (`tab=sidecars`).
- `sandbox-provisioning`: the run's pod carries the sidecars as native sidecar init containers with the restricted security context, proxy variables and volumes; loopback in `NO_PROXY`; sidecar start and pull events; the quota check before the pod; the files `ConfigMap` of a run; the startup check needs `pods/log`, `resourcequotas`, `limitranges` and `configmaps`.
- `run-network-policy`: the per-run policy exists before the pod.
- `run-orchestration`: the sidecar snapshot is taken when the run is created; the commit of the sidecar files is stored at the first provisioning attempt; `AcpHarness.sidecar_mcp_servers` carries the MCP endpoints.
- `acp-harness`: the runtime registers sidecar MCP servers in every session.
- `sandbox-filesystem-isolation`: full access to `/var/factory/shared`; the system prompt names it as writable when mounted.
- `factory-mcp-server`: `write_artifact` with `path` accepts files below `/var/factory/shared`.

## Impact

- `contract/proto` (`agent.proto`): new message `SidecarMcpServer` (name, url) and `AcpHarness.sidecar_mcp_servers = 12`.
- `crates/df-core`: `SidecarSpec` (definition and validation), `RunSandboxSpec.sidecars`, `sandbox.sharedDirSizeLimit` and `sandbox.sidecarDefaultResources` (both required, no crate default), `SandboxProvider::sidecar_logs`.
- `crates/df-sandbox-contract`: `SANDBOX_SHARED_DIR` (`/var/factory/shared`).
- `crates/df-db`: migration (`project_sidecars` table, `runs.sidecars` snapshot, `runs.sidecar_files_commit`), queries, `.sqlx/`.
- `crates/df-k8s`: `render_pod` renders the sidecars with their resources merged over `sandbox.sidecarDefaultResources`, the shared volume and loopback in `NO_PROXY`; `provision` creates the policy before the pod and runs the quota check (with the defaults of the namespace's `LimitRange` objects); `map_pod_event` and `pull_events` map sidecar failures; `sidecar_logs` reads `pods/log`; `RequiredPermission` gets a subresource; startup checks for `pods/log`, `resourcequotas`, `limitranges` and `configmaps`; the files `ConfigMap` and its volumes (rendering like `build_pod.rs`).
- `crates/df-orchestrator`, `crates/df-db`: the sidecar snapshot when the run is created; reading the sidecar files at the stored commit through a `repo_files` module shared with image builds (`image_builds/prepare.rs`), refusing hidden paths.
- `crates/df-agent-channel`: `AcpHarness.sidecar_mcp_servers`, the sidecar part of the system prompt, `/var/factory/shared` in the writable list.
- `crates/factory-agent`: stdio relay servers for sidecars in `session/new` and `session/load`; `mcp-relay` accepts loopback `http://` URLs (optional `--ca`), reads SSE answers and renews a lost session; Landlock grant and artifact root for `/var/factory/shared`.
- `crates/df-web`: admin-only "Sidecars" tab (list, form modal), sidecar list and log modal on the task page; the build log renderer (`image_builds/log.rs`) becomes a shared log component.
- `deploy/helm/dark-factory`: `sandbox.sharedDirSizeLimit`, `sandbox.sidecarDefaultResources` (with the quota render check), `pods/log`, `resourcequotas`, `limitranges` and `configmaps` in the Role; `deploy/values-e2e.yaml` with small sidecar defaults.
- `crates/df-e2e`: a small test sidecar image (HTTP MCP and a plain TCP port) in the e2e cluster, seeded projects per sidecar shape and a fixture repository for the file tests.
- Docs: new how-to `docs/content/using/sidecars.md`; `using/setup.md`, `using/tasks.md`, `using/artifacts.md`, `using/opencode.md`, `security/sandbox.md`, `architecture/agent-runs.md`, `operations/sandbox-nodes-and-resources.md`, `operations/troubleshooting.md`, `operations/upgrades.md`, the Helm README and the `crates/df-k8s/README.md` key table.
- Domain model: glossary terms **Sidecar** and **Shared directory** added (`product/GLOSSARY.md`). ADR-0039 amended now (a sidecar's resources may come from the repository). ADR-0032 gets a note at implementation (in-pod servers without credentials are outside its scope); `design/agent-run.md` §15 points to this change.
- Tech debt: no entry is fixed here. The defaults of `sandbox.sharedDirSizeLimit` and `sandbox.sidecarDefaultResources` live only in the chart, the rule the fix of TD-34 set. Checked with `cargo xtask tech-debt for` over the touched files: TD-142 (a teardown aborted at shutdown leaves the sandbox) now also covers an ownerless per-run policy; its entry gets that note, the fix stays separate. TD-138 (Kaneo DF-70) stays separate. TD-146 (the e2e runner keeps its internet tests by hand) gets one more test in that list and stays separate. TD-15, TD-20, TD-122 and TD-127 touch the same files but not this change's behavior. TD-4, TD-7, TD-10, TD-49, TD-68, TD-76, TD-89, TD-92, TD-97, TD-98, TD-115, TD-120, TD-121, TD-128, TD-131, TD-132, TD-134, TD-139, TD-145, TD-147, TD-148, TD-149, TD-150, TD-151 and TD-152 name whole crates this change touches (`df-agent-channel`, `df-db`, `df-e2e`, `df-k8s`, `df-web`, `factory-agent`), not its behavior; they stay separate. TD-121 concerns reconciling the targets of an existing run policy, not when the policy is created; TD-147 concerns a task's effective base branch, while sidecar files come from the project's base branch.
- No new dependency.
