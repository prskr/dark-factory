# Design

## Context

`design/agent-run.md` §15 already decides the shape: Kubernetes native sidecars in `render_pod`, a start gate before the runtime, `localhost` reachability, a project-scoped definition by humans, plain throwaway credentials, the sidecar as untrusted as the sandbox, no shared process namespace, logs for humans. This design follows it. The table at the end lists where it deviates.

Current state that shapes the approach:

- **Pod** (`crates/df-k8s/src/render.rs`): one container `agent`, pod security context `runAsUser/Group 1000`, `fsGroup 1000`, `runAsNonRoot`, seccomp `RuntimeDefault`; container context `allowPrivilegeEscalation: false`, capabilities `drop: [ALL]`, no `readOnlyRootFilesystem`. The chart labels the sandbox namespace `pod-security.kubernetes.io/enforce: restricted`. The per-run `NetworkPolicy` denies all ingress and allows egress only to the control plane, the gateway and the cluster targets. `provision()` creates the pod first and then the policy, because the policy's owner reference needs the pod UID (`provider.rs`).
- **Resources** (`sandbox-scheduling-resources`, archived): `sandbox.resources` is set on the agent container; the sandbox `LimitRange` is gone, so a container without resources gets no defaults. When the chart renders the `ResourceQuota`, quota admission rejects a pod with a container that lacks a CPU or memory request or limit.
- **Gateway identity:** the egress proxy, the Git proxy, the inference endpoint and the MCP endpoint (`iter4-mcp-gateway`) identify a run by the **source pod IP**. Every container of the pod has that IP.
- **Runtime listeners:** none on TCP. The runtime dials the control plane (outbound mTLS gRPC), serves the harness through the Unix socket `/run/factory/runtime.sock`, and the factory MCP server is a stdio child of the harness. Only the agent container mounts `/run/factory` and the certificate.
- **ACP session:** `session/new` and `session/load` get the stdio server `factory` and, when `AcpHarness.mcp_endpoint` is set, the stdio server `ext`: `factory-agent mcp-relay`, which forwards MCP messages to the gateway's Streamable HTTP endpoint (`iter4-mcp-gateway`, archived; `acp-harness`, "Third-party tools through the runtime relay"). The relay accepts only HTTPS with the instance CA and opens no listener.
- **Artifacts from files:** `write_artifact` with `path` reads files below the workspace or `/tmp`, at most 8 MiB. Landlock gives the harness full access to `/tmp` and read and execute on other top-level directories.
- **Roles:** `admin` exists (`df-web/src/auth`, `require_admin`) and guards the Integrations tab.

## Goals / Non-Goals

**Goals:**
- An admin can add a Playwright MCP sidecar to a project. The agent of the next task run can drive a headless browser against an app it runs on `localhost`, and can store screenshots as artifacts.
- The same mechanism serves a PostgreSQL (no MCP, no shared directory; `PGDATA` in a subdirectory of the scratch path, because the `emptyDir` root belongs to root with group 1000 and `initdb` can't `chmod` it).
- A broken sidecar ends the run fast with a reason that names it.
- No new trust given to sidecars: no factory credential, no factory volume, no state.

**Non-Goals** (follow-ups name their Kaneo task; this change is Kaneo DF-34):
- Sidecars from `.dark-factory/config.toml` and the image allowlist: Kaneo DF-32 (repository configuration file, ADR-0039; D9, D14).
- Sidecar log tool for the agent: backlog (proposed at archive).
- Sidecar values in the agent environment: backlog (proposed at archive).
- Sidecars on VM sandboxes: Kaneo DF-69 (VM sandboxes; the `podman kube play` design of PR #90, D16).
- Sidecar resources per sandbox profile: Kaneo DF-146 (sandbox profiles).
- Seed data for sidecars: Kaneo DF-33 (workspace lifecycle hooks).
- Sidecar files from another revision than the base branch (task branch, working copy): rejected; only reviewed files reach a sidecar (D17).
- Writable or updated sidecar files during a run: rejected; files are read once per run and mounted read-only (D17).
- Sidecar state across runs (data mode `task`): rejected; sidecars are stateless (D11).
- Presets: rejected; the docs give an example (D9).
- Sidecar logs kept after the pod is gone: rejected (D13).
- Tool permissions as a boundary for sidecar MCP servers: rejected (D5).
- SSE transport, shared process namespace, privileged sidecars: rejected.

## Decisions

### D1. Definition and storage

A sidecar belongs to a project. Fields:

| Field | Required | Rule |
|---|---|---|
| `name` | yes | DNS label, 1–40 characters, unique in the project, not `agent`, `factory` or `ext` (the container name and the MCP server name; `ext` is the gateway server of `iter4-mcp-gateway`) |
| `image` | yes | non-empty image reference |
| `command`, `args` | no | lists of strings, passed to the container as is (Kubernetes `$(VAR)` expansion works) |
| `ports` | no | TCP ports 1–65535, unique across the project's sidecars, at most 8 per sidecar |
| `env` | no | name/value pairs; names are C identifiers; `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` and their lower-case forms are reserved (D6) |
| `resources` | no | CPU, memory and ephemeral storage requests and limits, each optional; missing values come from `sandbox.sidecarDefaultResources`; Kubernetes quantities, request ≤ limit (D8) |
| `start_probe` | no | `tcp` (port), `http` (port, path) or `none`; default `tcp` on the MCP port, else on the first port, else `none` |
| `start_timeout_seconds` | no | 10–300, default 120; the run's connect deadline grows by the sum (D4) |
| `scratch_path` | no | absolute path, not overlapping another mount of the sidecar (below); an empty `emptyDir` is mounted there each run |
| `purpose` | no | plain text, at most 500 characters, shown to the agent |
| `mcp` | no | `port` (one of `ports`), `path` (default `/mcp`); transport Streamable HTTP |
| `shared_dir` | no | default `false`; mounts the shared directory at `/var/factory/shared` (D7) |
| `files` | no | at most 10 entries `{ path, mount, executable }`: `path` a file or directory in the repository (relative, no `.`, `..` or empty segment), `mount` an absolute path in the sidecar; `executable` (default `false`) mounts the entry's files with mode `0555` instead of `0444` (D17) |

**Mount paths don't overlap.** The kubelet fails a container whose mounts collide, which the admin would only see as a lost run. So validation at save rejects any prefix overlap, the path itself included, between the sidecar's file mounts, its scratch path and `/var/factory/shared` (when `shared_dir` is set): `/etc/dex` and `/etc/dex/config.yaml` together are rejected, as is a file mount at or below the scratch path.

At most 5 sidecars per project. Values are stored as plain text: the form says that sidecar env values are development values and never secrets.

Storage: table `project_sidecars` (`project_id`, `name`, `position`, `definition JSONB`), primary key `(project_id, name)`, deleted with the project. One JSONB column keeps the migration small. `df-core` owns the typed `SidecarSpec` and its validation; the database never checks the content. Create, change and delete write an audit entry (`configuration-management`, "Configuration changes are audited").

### D2. Native sidecars in the pod

`render_pod` adds one init container per sidecar, in the project's order, with `restartPolicy: Always`:

- `name`, `image`, `command`, `args`, `env` plus the agent's proxy variables (D6), `ports` (`containerPort`, TCP) from the snapshot (D3).
- `startupProbe` from `start_probe`: `periodSeconds: 2`, `failureThreshold: ceil(start_timeout_seconds / 2)`. No readiness probe and no liveness probe. Kubernetes starts the next init container and then the agent container only after a sidecar's startup probe passed; a readiness probe would not gate anything. Without a probe, the gate is "container started". The kubelet's TCP and HTTP probes connect to the **pod IP**, not to loopback, so a sidecar must listen on all interfaces (`0.0.0.0`); a service that binds only `127.0.0.1` fails its probe. That is safe here: the per-run policy denies all ingress, so the pod IP is reachable only from inside the pod. The Playwright example passes `--host 0.0.0.0` (spike 1.2 checks the MCP server's host check with requests to `localhost`); the form and the how-to say so.
- `resources` from the definition (D8).
- The security context of D10.
- Volume mounts: the scratch `emptyDir` at `scratch_path`, the shared `emptyDir` at `/var/factory/shared` when `shared_dir` is set, and the sidecar's `files` from the run's files `ConfigMap`, read-only (D17). Nothing else.

The pod keeps `restartPolicy: Never`. A sidecar that exits after the start is restarted by the kubelet. The agent container ending ends the pod; Kubernetes then stops the sidecars. This needs Kubernetes 1.33 or newer (native sidecars GA); the chart already requires 1.36 for image volumes (ADR-0022).

Alternative: plain extra containers in `containers`. Rejected: no start order, so the runtime and the harness could start before the database or browser listens, and the pod would not end when the agent ends.

### D3. The run's snapshot

The orchestrator reads the project's sidecars and stores them on the run in the same transaction that creates the run row (`runs.sidecars JSONB NOT NULL`, empty array for none and for chat runs). Taking it at provisioning instead would make "not taken yet" and "no sidecars" look the same after an interrupted provisioning. `RunSandboxSpec.sidecars`, the system prompt and `AcpHarness.sidecar_mcp_servers` all come from this snapshot, so a settings change during a run can't give the agent instructions for sidecars its pod doesn't have.

### D4. Start failures end the run early

Today a pod that never gets its agent container running ends with `connect_timeout` after 600 s (counted from run creation). With sidecars, the provider's pod watch also reads `status.initContainerStatuses` while the agent container has not started:

| Sidecar state | `Gone` reason |
|---|---|
| waiting `ErrImagePull`, `ImagePullBackOff`, `InvalidImageName` | `sidecar <name>: image pull failed: <image>` |
| waiting `CreateContainerConfigError`, `CreateContainerError` | `sidecar <name> failed to start: <reason>: <message>` |
| `restartCount` ≥ 1 | `sidecar <name> failed to start: <lastState.terminated.reason> (exit code <n>)` |

**One rule, first termination.** The kubelet shows a restartable init container as `CrashLoopBackOff` right after its first failure, so a tolerance of several restarts would have no effect. A sidecar that terminates once before the agent started ends the run. A database that crashes once during start is rare; the automatic resume covers it.

**Probe cause from events.** A kill by the startup probe shows in the container status only as `Error` with exit code 137 or 143. The kubelet events (`Unhealthy` "Startup probe failed", `Killing` "failed startup probe") name the probe. The provider already watches events for image pulls (`provider/pull_events.rs`); it also maps the `Killing` event "failed startup probe" of an init container (`involvedObject.fieldPath` `spec.initContainers{<name>}`).

**The probe event ends the run at once.** The kubelet sends `Killing` when it starts to stop the container, before the termination grace period (30 s by default) runs out; a sidecar that ignores `SIGTERM` terminates only after it. Waiting for the termination could therefore miss the connect deadline. The provider emits `Gone` with `sidecar <name> failed to start: start probe failed` as soon as the `Killing` event of a sidecar arrives while the agent container has not started. The mapper keeps only the first `Gone` per run, so the later termination changes nothing. A termination that arrives first with exit code 137 or 143 waits up to 5 s for that event and is then reported with its exit code; any other termination is reported at once (`… Error (exit code 1)`). The three cases are tested (task 4.4).

**Pull events name the sidecar.** `map_image_pull_event` maps a kubelet pull failure event to `Gone`, and the mapper keeps only the first `Gone` per run. For a sidecar it takes the container name from the event's `involvedObject.fieldPath` (`spec.initContainers{<name>}`), not from the image, because two sidecars can use the same image. It then uses the sidecar reason, so the name reaches the run whichever watch delivers first.

**Connect deadline with sidecars.** Sidecars start one after another, so the worst case before the agent starts is the image pulls plus the sum of the start timeouts. A run with sidecars therefore gets `runs.connectTimeoutSeconds` plus the sum of its sidecars' start timeouts plus 30 s as its connect deadline; the 30 s cover the delivery of the probe event to the control plane. Pulls keep the whole connect timeout, as for a run without sidecars, and a failing probe ends the run with the sidecar's reason before the deadline, because the reason comes from the probe event, not from the termination. A slow pull that uses up the connect timeout ends the run `connect_timeout`, as today. Each start timeout is 10–300 s, so the extension is at most 25 minutes for 5 sidecars. Alternative: a fixed share of the connect timeout for the probes (the first version of this design). Rejected: a slow pull could still use up the share, and the probe failure would then end as `connect_timeout` without the sidecar's name.

**Outcome `sandbox_lost`** (confirmed by Peter Kurfer). The run ends `sandbox_lost` with the reason, like a project or harness image that can't be pulled today (`sandbox-provisioning`, "Sandbox events"; `run-orchestration`, "Timeouts and lost sandboxes"). No new outcome and no typed event: the orchestrator stores the reason and does not parse it. Automatic resume applies, so a broken definition fails the task after `runs.maxAutoResumes`.

After the agent container started, sidecar restarts don't end the run; the task page shows the restart count (D13).

### D5. MCP sidecars

**Field:** `mcp: { port, path }`. Transport is always Streamable HTTP; there is no transport field until a second transport exists.

**Contract:** next to `AcpHarness.mcp_endpoint` of `iter4-mcp-gateway`, because registering MCP servers is an ACP session concern:

```proto
message SidecarMcpServer {
  string name = 1;  // sidecar name, also the MCP server name
  string url = 2;   // http://localhost:<port><path>
}

message AcpHarness {
  // ...
  repeated SidecarMcpServer sidecar_mcp_servers = 12;
}
```

The control plane builds it from the snapshot, so the runtime needs no sidecar knowledge.

**Runtime: the stdio relay, as for `ext`.** `iter4-mcp-gateway` (archived 2026-11-28) registers the gateway as a stdio server `ext` that runs `factory-agent mcp-relay`, because stdio is the only MCP transport every ACP harness must support (ADR-0032 amendment). Sidecar servers use the same relay: for each entry the runtime registers a stdio server named after the sidecar, command `/opt/factory/factory-agent mcp-relay --url http://localhost:<port><path>`, after `factory` and `ext`, in `session/new` and `session/load`. So no harness capability check, no fallback and no notice are needed. The relay gets three extensions; the last two also make it a complete Streamable HTTP client for the gateway:

- **Loopback over plain HTTP:** a plain `http://` URL is allowed only for a loopback host (`localhost`, `127.0.0.1`, `::1`), and then needs no CA; every other URL keeps the rule "HTTPS, instance CA only". The CLI's `--ca` (required today, `cli.rs`) becomes optional: required for `https://`, refused for a loopback `http://` URL. Error texts name the endpoint instead of "gateway" (`endpoint http://localhost:8931/mcp unreachable: …`). The relay connects directly (it ignores `HTTPS_PROXY`), so `NO_PROXY` doesn't matter for it.
- **SSE answers:** a Streamable HTTP server may answer a POST with `text/event-stream` instead of one JSON body; Playwright MCP does. Today the relay collects the body and parses it as JSON (`mcp_relay.rs`), which fails. The relay reads the stream event by event and writes every JSON-RPC message of it to stdout in order (server notifications and requests before the response included) until the response to the request arrives; a stream that ends without it becomes a JSON-RPC error for that request.
- **New session after a restart:** a sidecar that restarts loses its MCP session and answers `404` to the old `Mcp-Session-Id`. The relay keeps the harness's `initialize` request and its `notifications/initialized`; on a `404` for a request with a session id it drops the id, sends both again (the `initialize` answer is not passed to the harness), takes the new session id and sends the failed request once more. A second failure becomes a JSON-RPC error. The relay sends requests concurrently, so several can get the `404` at once: it renews once per stale session id, and the other requests wait for that renewal and retry with the new id. The harness keeps its MCP session and needs no reconnect.

**Why no gateway (ADR-0032):** ADR-0032 routes third-party MCP servers through the gateway because of credentials and upstream servers outside the cluster: the gateway injects credentials and enforces tool sets. A sidecar MCP server runs in the pod, holds no factory credential and is defined by an admin, like a project-scoped server in the sandbox. Sidecars defined in the UI need no approval. When sidecars come from the repository file (Kaneo DF-32), the `project-config` approval of ADR-0039 covers them. ADR-0032 ("harnesses see two MCP servers") gets a note that in-pod servers without credentials are outside its scope (task 10.2).

**Tool permissions (later):** `iter4-mcp-gateway` enforces tool sets in the gateway (pinned tools per server, project opt-in); persona grants follow with `iter4-mcp-catalog`. The gateway can't front a sidecar server: it can't reach the pod (ingress is denied), and the server holds no credential worth protecting. Sidecar servers stay outside the gateway's tool sets. If persona grants should also apply to them, `iter4-mcp-catalog` can let the runtime filter `tools/list` of in-pod servers (sidecars and `.mcp.json`). That only shapes what the harness is offered: the agent can always reach `localhost:<port>` from its shell, because the pod shares one network namespace. Tool permissions on sidecar servers are therefore guidance, not a boundary. The boundary is what the sidecar can do: no credentials, the task's egress allowlist (D6). The docs say so.

**The repository's own `.mcp.json`:** this change doesn't read it. A sidecar listens on the same `localhost` port a compose service with host networking uses, so an entry such as this repository's `playwright` → `http://localhost:8931/mcp` reaches the sidecar unchanged when the harness loads the file. Claude Code does (observed in this repository's runs); OpenCode reads its own configuration instead, and whether Claude Code starts entries nobody approved is unverified (`iter4-mcp-gateway`, design). So the `mcp` field is the harness-independent path, and `.mcp.json` a documented alternative for Claude Code projects. Using both for one sidecar gives the harness two servers of the same name; the how-to says to use one of them.

### D6. Egress: proxy settings for every sidecar

The pod's network policy allows the gateway for every container of the pod, and the gateway identifies by pod IP. A sidecar that knows the proxy address therefore already has the task's allowlist, with or without injected settings. Injecting them is a convenience, not a permission, so there is no per-sidecar switch (decided with Peter Kurfer): **every sidecar gets the agent's `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` and their lower-case forms** (`agent_env` in `render.rs`, extracted for reuse).

- Connections through the proxy follow the task's allowlist, show in the task's egress log and raise `network-access` requests for denied hosts, exactly as for the agent. The egress log can't tell the sidecar from the agent; the docs say so.
- Direct connections are limited by the run's network policy, like the agent's: the control plane, the gateway and the project's cluster targets stay reachable (for example a shared database), the internet does not.
- A PostgreSQL ignores the variables; nothing changes for it.
- Chromium does not read the proxy variables reliably. The Playwright example passes `--proxy-server=$(HTTPS_PROXY)` in `args`; spike 1.2 checks it.
- **Loopback bypass:** the agent's `NO_PROXY` today holds only the control plane IP, the Git host and the cluster targets. Clients that honour `HTTP_PROXY` and don't bypass loopback on their own would send the agent's `curl localhost:8931` or a test client's request to the app on `localhost:3000` to the gateway, which refuses loopback. (The MCP relay is not affected: it ignores the proxy variables.) `NO_PROXY` gets `localhost,127.0.0.1,::1`, for the agent and so for every sidecar.

Alternative: a separate allowlist per sidecar. Rejected: the gateway can't tell containers of one pod apart (one IP).

### D7. Shared directory at `/var/factory/shared`

One `emptyDir` (disk, `sizeLimit` from `sandbox.sharedDirSizeLimit`) mounted at `/var/factory/shared` in the agent container and in every sidecar with `shared_dir: true`. It exists only when at least one sidecar sets `shared_dir`. The default `1Gi` lives only in the chart's `values.yaml`, which always renders it; in `df-core` the key is required and has no default, the way `sandbox.runtimeImage` and `sandbox.issuerName` work (the rule the fix of TD-34 set for all chart-rendered keys).

- Same path in both containers: a file the Playwright MCP server writes to `/var/factory/shared` is at the same path for the agent. The server returns the path relative to its working directory (`../../var/factory/shared/<dir>/page-….png`), so the agent passes the absolute path `/var/factory/shared/<dir>/<file>` to `write_artifact`; the how-to says so.
- Both ways: the agent can also put files there for the browser (file uploads).
- `fsGroup: 1000` makes it writable for both.
- Landlock: `/var` is a top-level directory and gets only read and execute today. The runtime adds full access on `/var/factory/shared` only when it is the shared directory, that is, a mount point (read from `/proc/self/mountinfo` before the harness starts, so the agent can't influence it). Without the mount there is no such rule, matching the system prompt, which names `/var/factory/shared` as writable only for runs with the shared directory. The kubelet creates the mount point, so the project image needs no `/var/factory`. The constant lives in `df-sandbox-contract` (`SANDBOX_SHARED_DIR`), next to `/run/factory` and `/opt/factory`.
- Artifacts: `write_artifact` with `path` also accepts files below `/var/factory/shared` under the same condition (`factory-mcp-server` delta). Files up to 8 MiB: screenshots and PDFs fit; Playwright traces and videos often don't. The how-to says so. A sidecar can write to a file while the runtime reads it; the runtime already reads at most the limit plus one byte (`artifact_path.rs`) and rejects a file that grew past it, and the spec delta now states that.
- The path belongs to Dark Factory (like `/run/factory` and `/opt/factory`), so the mount hides nothing an image ships. It stays per sidecar (`shared_dir`), because only sidecars that exchange files need it.
- The "Sandbox" section of the system prompt names `/var/factory/shared` as writable when the run has it.

Alternatives: `/srv` (short, but some images use it, for example as Caddy's site root, and the mount would hide that); `/tmp/shared` (no Landlock or artifact change, but mixed with other temporary files, and a mount below `/tmp` is easy to miss); `/data/shared` (inside the task volume mount, suggests persistence, protected by Landlock). Peter Kurfer chose `/var/factory/shared`.

### D8. Resources: instance defaults per sidecar

Resources per sidecar are optional, with no ceiling. A sidecar's missing values come from the instance option `sandbox.sidecarDefaultResources` (`requests` and `limits`, the shape of `sandbox.resources`), decided with Peter Kurfer:

- **Merge per resource:** for every resource name and for requests and limits separately, the sidecar's own value wins; a missing one comes from the default. A sidecar that sets only `limits.memory: 2Gi` gets the default CPU values and the default memory request. A default never contradicts an own value: a default request above the sidecar's own limit is lowered to that limit, and a default limit below its own request is raised to that request, so every sidecar the form accepts gives a pod Kubernetes admits.
- **Default values:** in the chart's `values.yaml`, rendered always: requests `cpu: 100m`, `memory: 128Mi`; limits `cpu: "1"`, `memory: 1Gi`. Required in `df-core` without a default (as for every chart-rendered key since TD-34). An operator removes an entry with `null`, as for `sandbox.resources`; with `{requests: null, limits: null}` sidecars without own values run best effort.
- **Why not a `LimitRange`:** it was removed with `sandbox-scheduling-resources` to keep the sandbox size in one place that works with `sandboxNamespace.create: false` and with later sandbox profiles. A chart value has the same effect for sidecars, is visible in `values.yaml`, and the quota check below sees the values directly. An operator's own `LimitRange` (with `sandboxNamespace.create: false`) keeps working; the quota check reads its defaults.
- **Quota:** with the defaults set, every sidecar carries CPU and memory requests and limits, so the chart's `ResourceQuota` admits it. The chart's render check (`dark-factory.sandbox.checkQuota`, today for `sandbox.resources`) also fails a render that removes a CPU or memory entry of `sandbox.sidecarDefaultResources` while the quota is rendered.
- **Out of memory:** a sidecar that needs more than the default limit is killed for memory (`OOMKilled`); before the agent started this ends the run with the sidecar's reason (D4), later the kubelet restarts it. The remedy is the sidecar's own limit, and the how-to says so (a browser needs about 2Gi).
- **Kata:** the VM grows by the containers' limits, the defaults included.

**Quota pre-check.** A quota rejection ends a run `provisioning_failed` with detail `capacity` and requeues it without counting a resume, so a pod that can never be admitted would loop forever. Before creating the pod, the provider lists the `ResourceQuota` objects of the sandbox namespace (new permission `list resourcequotas`) and checks, for each `hard` value of `requests.cpu`, `requests.memory`, `limits.cpu`, `limits.memory`: every container sets that resource, and the pod's total does not exceed the value. Before the check it fills missing values in the order Kubernetes does: first a request that is missing while its limit is set counts as equal to the limit (API defaulting, before admission); then what is still missing comes from the `Container` defaults (`default`, `defaultRequest`) of the namespace's `LimitRange` objects (new permission `list limitranges`), which an operator may manage with `sandboxNamespace.create: false` (the "Your own LimitRange" setup of the operations docs). Without this step, that documented setup (no `sandbox.resources`, a LimitRange and a quota) would fail every run, sidecars or not. A quota with `scopes` or a `scopeSelector` is checked only if it applies to the pod, which the provider decides from the pod spec alone: `Terminating`/`NotTerminating` (the run pod has no `activeDeadlineSeconds`, so `NotTerminating` applies), `BestEffort`/`NotBestEffort` (from the containers' resources), `PriorityClass` with `In`, `NotIn`, `Exists` and `DoesNotExist` (against the pod's `priorityClassName`, unset today). A quota with another scope (for example `CrossNamespacePodAffinity`, `VolumeAttributesClass`) is left to admission. A permanent rejection by such a quota would requeue as `capacity`; the docs name these scopes as unsupported for sandbox namespaces. A pod that fails the check is not created; the run ends `provisioning_failed` with a reason naming the sidecar or resource and the quota, not `capacity`, so automatic resume ends the task after `runs.maxAutoResumes`. Node size is not checked: a pod larger than every node stays `Pending` and ends `connect_timeout`, as today.

What counts where: the pod's scheduling request is the agent's plus the sidecars' requests (sidecars run for the whole pod life). The UI shows the sums of the project's sidecar requests and limits. The kubelet counts writable layers, logs and every disk `emptyDir` (scratch, shared directory, the read-only workspace's `/data`) against ephemeral storage.

**Concurrency.** Sidecars with resources count against the same quota. With the chart defaults (`limits.memory` 64Gi, agent 4Gi) 16 sandboxes fit; with a Playwright sidecar of 2Gi only 10. The resources how-to says so.

### D9. Images

- **Allowlist (ADR-0039):** with the repository configuration file, Kaneo DF-32 (`.dark-factory/config.toml`, read from the base branch, activated by a `project-config` approval). The allowlist exists because repository-sourced images are agent-influenced. Sidecar images in this change come from admins in the UI, like the project image, which has no allowlist today. DF-32 adds the allowlist for project and sidecar images together, with the checks at save and at provisioning.
- **Repository file later (ADR-0039 amended):** a sidecar is defined in one place. When DF-32 reads sidecars from the repository, a repository sidecar carries its whole definition, resources included; ADR-0039 no longer keeps a sidecar's resources UI-only. The namespace quota and the quota check (D8) still bound every pod. How a repository sidecar and a UI sidecar of the same name combine is for DF-32 to decide (suggestion: the later layer replaces the whole sidecar, matching ADR-0039's "later layer wins" for single values).
- **Pull secrets:** sidecars use the pod's `imagePullSecrets` (`sandbox.imagePullSecrets`); per-project pull secrets (Kaneo DF-36) apply to sidecars without change here.
- **Digests:** the form shows a hint when an image has no `@sha256:` digest ("Pin a digest so every run uses the same image"). Not enforced.
- **Presets:** rejected. The how-to gives a complete Playwright MCP example (image, args, ports, probe, MCP endpoint, shared directory) and a PostgreSQL example.

### D10. Security

The sidecar is as untrusted as the sandbox: the agent controls it fully through its ports (Playwright's `browser_evaluate` runs any script in the browser).

- **Container security context:** the same as the agent: user and group 1000 and `fsGroup` from the pod, `runAsNonRoot`, `allowPrivilegeEscalation: false`, capabilities `drop: [ALL]`, seccomp `RuntimeDefault`. An image built for root or another user still starts as user 1000; if its entrypoint can't cope, it exits and the run ends with that sidecar's reason (D4). `readOnlyRootFilesystem` is not set, as for the agent container. Chromium needs `--no-sandbox` under these rules (no user namespaces, no setuid); the browser's own sandbox is replaced by the pod boundary.
- **No factory volumes:** no `/opt/factory`, no harness image, no certificate (`/run/factory/tls`), no `/run/factory`, no task volume, no service account token. No Landlock inside the sidecar.
- **What a sidecar can reach on `localhost`:** the runtime has no TCP listener (Context). The harness: Claude Code's ACP adapter has none; OpenCode's `opencode acp` may start an internal HTTP server on a loopback port. Spike 1.4 lists the listening sockets of a run pod for both harnesses. If OpenCode listens without authentication, a sidecar (or a page its browser loads) could drive the harness. That is documented as a risk on the security page and in the OpenCode guide; whether to use sidecars with OpenCode personas is the operator's and the project's decision (decided with Peter Kurfer). Dark Factory doesn't block the combination.
- **Gateway identity:** the sidecar has the pod's IP, so it has the same identity as the agent at the egress proxy, the Git proxy (it can push to the task branch), the inference endpoint (it can call the model) and the planned MCP endpoint. It gains nothing the agent doesn't have, but a malicious image gets the task's powers. Mitigation: admins choose images, digest pinning, the image allowlist of Kaneo DF-32. Stated on the security page.
- **Browser pages:** a page loaded through the proxy can send requests to `localhost` ports (the agent's dev server). Browser rules (CORS, Private Network Access) limit what it reads, not what it sends. The allowlist limits which sites load. Stated on the security page.
- **Network policy before the pod** (confirmed by Peter Kurfer; not the case today): `provision()` creates the pod first and then the policy. Until now only the factory runtime runs in that window. With sidecars, a third-party image runs from the first second, and the chart's `default-deny-all` exists only when the chart creates the namespace. The provider creates the per-run NetworkPolicy first, without owner, selecting the run-id label; then the pod; then it patches the owner reference in (the Role already has `patch`). Re-provisioning reuses the policy; teardown deletes it by name when it has no owner yet. Ingress stays denied, so sidecar ports are reachable only inside the pod.
  - **What this guarantees:** the policy object exists before the pod. Kubernetes gives no signal for when the network plugin enforces a policy, so enforcement before the first container starts depends on the CNI. A plugin that computes a new endpoint's rules when the pod's network is set up (Cilium, Calico) applies a policy that already exists; a plugin that reconciles asynchronously may leave a short window. The order removes the window that exists today by construction (policy created only after the pod), and the sandbox security page states the remaining CNI assumption. The e2e test 9.19 watches policies and pods with the run's label and checks that the policy is added before the pod; a connection test can't show the order there, because the chart's `default-deny-all` in the e2e namespace blocks the first connection either way. A per-CNI readiness check before the pod: rejected, no portable signal exists.

### D11. Stateless sidecars

Sidecars keep no state across runs (Peter Kurfer: sidecars shouldn't have any state at all). Every run starts every sidecar from its image; the optional scratch path is an empty `emptyDir` each run. Seed data comes from init scripts in the repository (`files`, D17), from the agent or, later, a lifecycle hook (Kaneo DF-33). This also settles read-only workspaces (`read-only-workspace-emptydir`): sidecars never touch `/data`, so chats and review tasks need no special case. The data mode `task` of §15 is rejected.

### D12. Run instructions

`system_prompt` (`df-agent-channel/src/assign.rs`) adds a "Sidecars" part to the "Sandbox" section when the run has sidecars, independent of Landlock:

```
Sidecar services run next to you in this pod. Reach them at localhost; their ports are taken.
- playwright: ports 8931. Headless browser for the app you run. MCP server "playwright".
  Shared directory: /var/factory/shared.
- postgres: ports 5432. postgres://localhost:5432/app, user and password dev
```

Line: name, ports, purpose, MCP server name if any, shared directory if any. With Landlock, the writable list of the "Sandbox" section also names `/var/factory/shared` when the run has the shared directory.
### D13. Sidecar logs for humans

`SandboxProvider::sidecar_logs(run_id, name)` reads `pods/log` with `container=<name>`, `tailLines=500` and `limitBytes=256 KiB`, and returns the lines and the container's state (running, waiting reason, restart count). The log is not followed. The control plane's Role gets `get` on `pods/log`, `list` on `resourcequotas` and `limitranges` (D8) and `create`/`get`/`delete` on `configmaps` (D17) (**breaking** for operator-managed Roles; the startup check names each). `RequiredPermission` in `df-k8s/src/startup.rs` has no subresource field yet; it gets `subresource: Option<&str>`, used in the SelfSubjectAccessReview, because `pods/log` as a resource name would never match the RBAC rule.

UI (decided with Peter Kurfer):

- The task page's Overview shows a "Sidecars" list while the task's current run has a pod with sidecars: name, state and restart count, and a "Log" action per sidecar that opens a modal.
- The modal renders the log with the same logic as the build log of image builds (`image-builds` spec, "Build log view"): monospace, escape codes removed, a line-number gutter, long lines scrolling sideways. The renderer of `df-web/src/image_builds/log.rs` moves into a shared log component that both use; numbering, escape-code removal and escaping are shared, the highlighting of Containerfile instructions stays with builds. maud escapes every line, so log content can't inject markup.
- The modal shows the last 500 lines (at most 256 KiB) and a refresh button; it doesn't follow the log. Following (as the build page does over SSE) is rejected for now: it would need a long-lived `pods/log` stream per open modal for little gain while debugging a sidecar.
- Board members may read it. Desktop only (ADR-0035). After the pod is gone the list says "Logs are gone with the sandbox"; keeping logs longer is rejected (unlike build logs, sidecar logs are not stored).

### D14. Definition in the UI, for admins

First step: the "Sidecars" tab of the project settings page (`tab=sidecars`), a list in the settings list row style, and a sidecar page per sidecar (`/projects/<key>/sidecars/<name>`, new ones at `/projects/<key>/sidecars/new`) instead of a form modal: the form has six groups and would make a modal scroll far, like the persona form that became the persona page. The tab is shown only to `admin`, like Integrations (decided with Peter Kurfer): sidecars choose images that run in every task's pod. The repository file (Kaneo DF-32) adds sidecars later with the same `SidecarSpec` and validation, resources included (D9). UI first, because the repository file needs its own machinery (parsing, approval, versions), which doesn't exist yet, and the UI stays a source after it: the database is the authoritative layer (ADR-0039).

### D15. Task runs only

Sidecars start with task runs, including read-only review tasks, not with chat runs (confirmed by Peter Kurfer). A chat run should start fast, and a 1–2 GB browser image would undo that.

### D16. Sidecars on VM sandboxes

Only the Kubernetes provider exists today, so this change adds no code for VMs. The VM sandbox design in PR #90 (`design/vm-sandboxes.md`, §7.2) runs the same Pod that `render_pod` renders inside the VM with `podman kube play`, translating volumes mechanically. Sidecars are part of that Pod, so the VM provider can run them the same way; what it must translate is listed for that change (Kaneo DF-69): native sidecars (init containers with `restartPolicy: Always`) and startup probes in `podman kube play`, the files `ConfigMap` (D17) as a read-only `hostPath` or a ConfigMap passed to `kube play`, the shared directory and scratch `emptyDir`s, and the sidecar logs read from Podman instead of `pods/log`. Until a VM provider supports this, it refuses a run with sidecars with a reason naming the provider, instead of starting it without them. A comment on Kaneo DF-69 says so (proposed at archive).

### D17. Files from the repository

Compose-style services need configuration from the repository: Dex reads `dev/dex.yaml`, PostgreSQL runs the scripts in `/docker-entrypoint-initdb.d`. A sidecar's `files` entries mount repository files read-only, independent of the working copy. Sidecars start before the runtime prepares the workspace, so a mount of `/data/repo` would hold nothing (first run) or the previous run's files.

Everything comes from image builds (`project-image-builds`, ADR-0060) and `forge-repo-contents`:

- **Revision: the base branch only.** At the first provisioning attempt of a run with `files`, the orchestrator resolves the tip of the project's base branch to a commit (`ForgeClient::list_repo_dir` at the branch returns the commit it read) and stores it on the run (`runs.sidecar_files_commit`, NULL until resolved). Every read and every later provisioning attempt of the run uses that commit. The base branch holds reviewed files only; a task branch or the working copy would let the agent change what a sidecar loads. A changed file reaches the next run.
- **Reading:** the walk of `image_builds/prepare.rs` moves to a shared module (`df-orchestrator`, `repo_files`) and serves both callers. A `path` that is a directory is read recursively and keeps its layout below `mount`; a file is mounted at `mount` itself. Symlinks and submodules are refused, as for the build context. Limits per run, over all sidecars: 200 files and 900 KiB (the build context's limits, below the 1 MiB `ConfigMap` limit).
- **Rendering:** one `ConfigMap` per run (`run-<key>-<number>-files`), one binary entry per file with an index key (`f<n>`, as `build_pod.rs` does, because paths contain `/`), labelled with the run id. Each `files` entry becomes a `configMap` volume with `items` that map its keys to relative paths, mounted read-only at `mount` (a single file through `subPath`). The mount hides what the image has at that path.
- **File mode:** the forge's `contents` capability returns bytes, not the Git file mode, so the executable bit is lost. It matters for init scripts: the PostgreSQL entrypoint executes an executable `*.sh` and sources a non-executable one, which behaves differently (`exit 0` in a sourced script ends the entrypoint). An entry's `executable` flag sets the volume's mode to `0555` for all its files, otherwise `0444`. Alternative: carry the Git mode through the `contents` WIT interface and both forge plugins. Rejected for now: the GitHub contents API doesn't return it (only the trees API does), and a per-entry flag covers the init-script case.
- **Order:** the provider creates the pod, then the `ConfigMap` with the pod as owner, as builds do (`builds.rs`). The kubelet retries the volume mount until the `ConfigMap` exists, so the sidecar starts once it is there; the `ConfigMap` goes with the pod. Re-provisioning creates a missing `ConfigMap` again. No orphan can stay behind, unlike a `ConfigMap` created before the pod.
- **Failures:** a missing path, a symlink, a limit exceeded or a forge that can't be reached ends the run `provisioning_failed` with a reason naming the sidecar and the path, before the pod is created. Automatic resume covers a short forge outage. A forge without the `contents` capability fails such a run with "not supported by this forge". The path is not checked at save: the base branch can change afterwards.
- **Hidden paths:** the agent controls a sidecar fully (D10), so a hidden file mounted into a sidecar would reach the agent (Playwright with a `file://` URL, `pg_read_file` in PostgreSQL). At provisioning, a file whose repository path matches one of the project's hidden-path globs (`hidden-paths`, ADR-0054) ends the run `provisioning_failed` with a reason naming the sidecar, the path and the glob; the glob check is the one the Git proxy and the runtime use (`df-sandbox-contract`, `hidden_glob`). The form also warns at save when an entry's path matches a hidden path, because hidden paths are set by board members and sidecars by admins.
- **RBAC:** `create`, `get` and `delete` on `configmaps` in the sandbox namespace, part of the startup check.
- **Security:** the files are read-only and hold no factory credential. They come from the base branch, which agents can't push to (the Git proxy allows only task and WIP branches). Dark Factory doesn't enforce how changes reach the base branch: a human merge, a bot or forge automation (auto-merge of a task's pull request) are all possible, and branch protection is a forge setting Dark Factory can't verify (ADR-0039). The trust assumption is the project's own: whatever the project lets onto its base branch is what its sidecars load, the same as for the code humans run from that branch. The docs state it. A secret checked into the repository reaches the sidecar like any other file; the how-to says that sidecar files are configuration, not secrets.

Alternatives: files from the task branch (the agent could change a sidecar's configuration and, through init scripts, what it runs; rejected), an inline `files` field with contents typed into the form (duplicates what the repository already versions; rejected), an init container that clones the repository (needs Git access and credentials in the sidecar's start path; rejected).

### Deviations from `design/agent-run.md` §15

| §15 | This change | Why |
|---|---|---|
| Readiness probe gates the runtime | Startup probe | Kubernetes gates the next container on the startup probe only |
| Data `ephemeral` or `task` | No state; optional scratch `emptyDir` | Sidecars are stateless (D11) |
| Proxy settings not injected; no outbound access unless configured | Proxy settings in every sidecar | The network policy already lets every container reach the gateway; the allowlist is the boundary (D6) |
| Defined by humans | Defined by `admin` | Sidecars choose images (D14) |
| Credentials also given to the agent's environment | Purpose text only | Keeps the harness env unchanged; backlog (proposed at archive) |
| Image allowlist applies (ADR-0039) | With the repository file, Kaneo DF-32 | Only needed for agent-influenced images (D9) |
| Resources UI-only (ADR-0039) | Resources travel with the sidecar | ADR-0039 amended: one place per sidecar (D9) |
| Resources per sidecar | Optional, instance defaults fill missing values | No ceiling, and sidecars still pass the quota (D8) |
| Shared files not mentioned | `/var/factory/shared` | Playwright output (D7) |
| Pod first, then the per-run policy (current code) | Policy first, owner patched in | A sidecar image runs before the agent (D10) |
| — | Quota pre-check before the pod | A pod that can't be admitted would requeue forever (D8) |
| MCP not mentioned | `mcp` field, `session/new` registration | Leading use case (D5) |
| Migrations and seed data as lifecycle hooks | Repository files mounted into the sidecar (init scripts, configuration) | Compose-style services need them at start (D17); lifecycle hooks stay Kaneo DF-33 |

§15 gets a short update pointing to this change (task 10.2).

## Risks / Trade-offs

- [Native sidecars under Kata are unverified] → Spike 1.1 on a Kata cluster before implementation; if they don't work, sidecars are refused at startup with `runtimeClassName` set to a Kata class, and the docs say so.
- [Playwright MCP image needs root or a different user] → Spike 1.2 runs the image as user 1000 with `--no-sandbox`; if it fails, the docs show a small derived image.
- [A sidecar that needs more than the default limit is `OOMKilled`] → The reason names the sidecar (D4); the how-to recommends own limits for heavy sidecars such as browsers. Accepted (Peter Kurfer).
- [An operator removes the defaults while the chart's quota is on] → The chart's render check fails; with an operator quota, the quota check names the sidecar and the missing resource.
- [The cold start grows by the sidecar image pull] → `IfNotPresent` pulls; image size in the docs; task runs only (D15).
- [Port clash between a sidecar and the agent's own server] → The prompt lists taken ports (D12).
- [A sidecar is a second identity holder at the gateway] → D10; admins choose images.
- [Egress log can't tell agent and sidecar apart] → Documented; a per-container identity is not possible with one pod IP.
- [Tool permissions can't bind a sidecar MCP server] → D5; documented.
- [`pods/log`, `resourcequotas`, `limitranges` and `configmaps` in the Role break custom Roles] → Startup check names them; upgrade notes.
- [A Playwright session raises many `network-access` requests for third-party and background hosts] → Spike 1.2 records the hosts of a typical session; the how-to shows the browser flags that turn off background traffic.
- [A teardown aborted at shutdown leaves the sandbox, now also an ownerless per-run policy] → Known gap TD-142 (no sweep tears down the sandboxes of ended runs); a policy created before its pod is owned by nothing until the owner patch, so the gap grows by that object. Not fixed here; the TD-142 sweep should also delete ownerless per-run policies, and the entry gets that note in this change (task 4.2).
- [A sidecar that crashes once during start ends the run] → D4; automatic resume retries; the reason names the sidecar.
- [A run with several slow sidecars waits up to 25 minutes longer for its connect deadline] → Only when probes keep failing; each start timeout is capped at 300 s, and the first termination already ends the run (D4).
- [The CNI enforces a new policy only after the pod started] → The policy object exists before the pod; the security page states the CNI assumption (D10).
- [A forge outage blocks runs of projects with sidecar files] → `provisioning_failed` with a clear reason and automatic resume; projects without `files` don't call the forge.
- [A file mount hides image content at its path] → Documented; choose `mount` paths the image leaves empty (for example `/docker-entrypoint-initdb.d`).

## Migration Plan

- One migration: table `project_sidecars`, columns `runs.sidecars JSONB NOT NULL DEFAULT '[]'` and `runs.sidecar_files_commit TEXT` (NULL). Existing projects have no sidecars, so pods don't change except for loopback in `NO_PROXY`.
- Helm: `get pods/log`, `list resourcequotas`, `list limitranges` and `create`/`get`/`delete` `configmaps` in the Role, `sandbox.sharedDirSizeLimit` (default `1Gi`) and `sandbox.sidecarDefaultResources`. Control plane rolls once.
- Policy-first provisioning applies to new runs after the upgrade; running sandboxes keep their policy.
- Rollback: restore the pre-upgrade database backup, as `docs/content/operations/upgrades.md` describes. Migrations only go forward; an older control plane does not start on the newer schema.

## Decisions taken with Peter Kurfer (2026-11-24)

| # | Question | Decision |
|---|---|---|
| 1 | Sidecars in chats? | No, task runs only (D15) |
| 2 | Image allowlist here or with the repository file? | With the repository file, Kaneo DF-32 (D9) |
| 3 | Resources and ceiling | Resources optional, no ceiling; missing values from `sandbox.sidecarDefaultResources` (2026-12-16, D8) |
| 4 | `readOnlyRootFilesystem`? | Not set, as for the agent (D10) |
| 5 | Who edits sidecars? | `admin`, like the Integrations tab (D14) |
| 6 | Egress switch per sidecar? | None; every sidecar gets the proxy settings, the network policy and the allowlist limit it (D6) |
| 7 | Shared directory path | `/var/factory/shared` (2026-12-16, first `/srv`; D7) |
| 8 | Network policy before the pod | Yes, for every run (D10) |
| 9 | Start failure outcome | `sandbox_lost` (D4) |
| — | Follow-ups | Sidecar state, presets and kept logs are rejected (Non-Goals) |
| — | Resources in the repository file (2026-12-08) | A sidecar's resources may come from the repository; ADR-0039 amended (D9) |
| — | Network policy and loopback changes | Stay in this change (2026-12-08) |
| — | Sidecar logs (2026-12-16) | Modal from the task page with the shared build-log renderer, no following (D13) |
| — | Unauthenticated harness listeners (2026-12-16) | Documented as a risk, not blocked (D10) |
| — | Files from the repository (2026-12-16) | In this change, thin version from the base branch (D17); replaces Kaneo DF-197 |

## Open Questions

None of these changes the specs or the task list; each has a default.

1. **Live cluster tests (TD-138, Kaneo DF-70).** The `df-k8s` live tests run only by hand. This change relies on kubelet behaviour (native sidecar start order, startup-probe kill events) that fixture tests can only imitate. Default: spike 1.1 records the real statuses, fixture tests copy them, and the e2e tests (group 9) check the behaviour end to end on kind in CI. DF-70 stays separate.
2. **Merging repository and UI sidecars** (Kaneo DF-32): suggestion in D9; decided with DF-32.
