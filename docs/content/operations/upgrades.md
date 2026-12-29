---
title: Upgrades
weight: 1
---

Dark Factory is pre-MVP: any release may change the configuration, the database schema or the web
UI incompatibly, and there are no migration guarantees between releases yet. Read the release notes
on the [releases page](https://github.com/prskr/dark-factory/releases) before every upgrade.

## Upgrade a release

1. Back up the database ([Backup and restore](backup.md)).
2. Let active runs finish, or accept that they are cut off: a run whose sandbox disappears ends
   with `sandbox_lost` and its task is queued again automatically.
3. Upgrade with the new chart version and your values:

   ```bash
   helm upgrade dark-factory oci://ghcr.io/prskr/dark-factory/charts/dark-factory \
     --namespace dark-factory \
     --version 2026.11.1 \
     --values values.yaml
   ```

4. The `migrate` job runs first (pre-upgrade hook) and applies the new schema migrations; then the
   control plane and the gateway roll. Check:

   ```bash
   kubectl -n dark-factory get pods
   kubectl -n dark-factory rollout status deploy/dark-factory-control-plane
   ```

5. The profile menu shows the new version and links to its docs.

The control plane, runtime, gateway and plugin images follow the chart's `appVersion` unless you
pinned them; a pinned plugin image keeps its version until you change it.

## Rolling back

Schema migrations only go forward: there are no down migrations. `helm rollback` restores the old
images and values but not the old schema, and an older control plane may not start on a newer schema.
To go back, restore the database backup taken before the upgrade, then roll back the release.

## Release-specific steps

### Jobs

Agents can run long commands as [jobs](../architecture/agent-runs.md#jobs).

- The migration adds the run state `awaiting_job` to the check on `runs.state`.
- **Before a downgrade**, stop every run in `awaiting_job` (**Waiting for job** on its run card) and
  wait until it has ended: an older release does not know the state. To go back, restore the
  database backup, as [above](#rolling-back).

### Sidecar settings

- **Breaking:** a sidecar definition refuses `ephemeral-storage` in `resources.limits`, and so does
  `sandbox.sidecarDefaultResources.limits`: the control plane stops at startup with an error that
  names the key. Use the sidecar's new `scratch_size_limit` instead; it sets the `sizeLimit` of the
  scratch `emptyDir`, needs a `scratch_path` and limits only that directory, never the agent. An
  ephemeral storage **request** stays valid, in a definition and in the defaults.
- **Breaking:** the migration rewrites every stored sidecar definition that has
  `resources.limits.ephemeral-storage`: with a `scratch_path` the value becomes `scratch_size_limit`,
  without one the limit is dropped. `runs.sidecars` is not migrated: a run keeps the definition it
  was created with. Rolling back means restoring the database backup, as [above](#rolling-back).
- **Breaking:** the instance configuration needs `sandbox.sharedDirSizeLimit` and
  `sandbox.sidecarDefaultResources`. The chart renders both (`1Gi`; requests `100m`/`128Mi`, limits
  `1`/`1Gi`). A hand-written instance configuration that leaves one out stops the control plane at
  startup with an error that names the key; `sidecarDefaultResources: {}` sets no defaults.
- **Breaking:** the control plane's Role in the sandbox namespace needs `get` on `pods/log`, `list`
  on `resourcequotas` and `limitranges`, and `create`, `get` and `delete` on `configmaps`. The chart
  grants them; add them to a Role you manage yourself. The control plane refuses to start without
  them and names each.
- The control plane now creates a run's `NetworkPolicy` before its pod, and refuses a pod that the
  namespace's quotas can never admit (see [Quota](sandbox-nodes-and-resources.md#quota)).
- The `NO_PROXY` of sandbox pods also lists `localhost`, `127.0.0.1` and `::1`.
- To go back to an earlier version, restore the database backup, as
  [above](#rolling-back).

### Transcript items

The transcript is stored as one row per item (message, thought, tool call, plan, notice, turn start
or end, forge activity, factory activity) in the new table `transcript_items`, instead of one row
per streamed chunk in `transcript_events` and a second copy of every message in
`transcript_messages` ([Agent runs](../architecture/agent-runs.md)).

- **Back up the database first.** The `migrate` job folds every existing transcript into items
  (messages and tool calls are joined, history search text is filled) and drops
  `transcript_events` and `transcript_messages` in the same transaction. Rolling back means
  restoring the backup taken before the upgrade; the old tables are gone afterwards.
- **A rollout window with errors.** The migration locks the old tables, so control plane replicas
  of the old release cannot write transcript events from then on, and their task pages and event
  streams fail until they are replaced. A run's runtime gets no acknowledgement for what the old
  replica could not store, keeps it, and sends it again to a new replica: no agent text is lost.
  The window lasts as long as the rolling update.
- **Open pages reload their transcript once.** A task page loaded before the upgrade reconnects
  with an event id the new release does not know and receives the whole transcript once, then
  follows live.
- Items of runs that ended in the middle of a message, thought or tool call, and messages,
  thoughts and tool calls that were still open when a turn ended with stop reason cancelled or
  error (an interrupt or a harness failure), show the marker "interrupted";
  items that were cut at the size limit of 1 MiB per message or thought show "truncated" (the
  migration does not cut existing text).
- New metrics: `df.transcript.deltas`, `df.transcript.delta_bytes` and
  `df.transcript.dropped_events` ([Telemetry](../observability/telemetry.md)).

### Read-only subtasks

Agents can create [read-only subtasks](../using/delegation.md#read-only-subtasks).

- The migration replaces the check on `tasks.read_only_workspace`: a task of kind `task` may now have a
  read-only workspace, with a base task and without a branch. Existing rows already satisfy the
  new checks. Rolling back means restoring the database backup; read-only subtasks created since the
  upgrade are lost with it.
- **Breaking:** `sandbox.readOnlyDataSizeLimit` and `runs.chatKeepAliveSeconds` have no default in
  the instance configuration any more; the chart's `values.yaml` owns them
  (`sandboxNamespace.readOnlyDataSizeLimit`, `runs.chatKeepAliveSeconds`) and always renders them.
  A hand-written instance configuration (the `runs` section and the `sandbox` keys) that leaves them
  out stops the control plane at startup with an error that names the missing key; add both.
- New setting `sandbox.gitNetworkTimeoutSeconds` (chart: `sandbox.gitNetworkTimeoutSeconds`, default
  1800): the time limit of Git commands that use the network in a sandbox. A hand-written instance
  configuration has to set it too.

### Image builds and the project image source

Projects can build their project image from the repository ([Image builds](image-builds.md)). Nothing
changes until you opt in (`imageBuild.enabled: false` by default).

- The migration gives every project the image source **Image** with its current image, creates the
  tables of the builds and their logs, and adds a column to the runs for the image a run started with.
  `projects.image` is optional now; roll back only after giving every project an image.
- **Breaking:** `.dark-factory/**` is no longer always rejected by the push checks. It is the first
  default protected glob, with the project's protected path mode (default *approval*): a push that
  changes it raises an exception request that a board member can approve. The migration adds the glob
  at the front of every stored push policy that does not list it, and leaves the mode alone: a
  project on *reject* keeps rejecting. A project can remove the glob.
- **Breaking:** the chart value `image.testProject` (unused) is gone; remove it from your values. The
  instance configuration section `imageBuild` and the keys `sandbox.defaultImage`,
  `buildNamespace.*` and `imageBuild.*` of the chart are new.
- The scheduler starts a task only when its project has a usable image. A project that uses
  **Instance default** without `sandbox.defaultImage`, or **Build from repository** without
  `imageBuild`, keeps its tasks queued; the startup log lists such projects.

### Build retention

[Image builds](image-builds.md#retention) now delete what finished builds no longer need: once per
hour the leader deletes the stored log, and the image when the build recorded a digest, of every
finished build that finished more than `imageBuild.retentionSeconds` ago (default 604800, seven
days), except the project's latest succeeded build and its latest finished build.

- The migration adds the columns `log_deleted_at`, `image_deleted_at` and `image_delete_error` to
  `image_builds`. Existing builds start with `NULL`, so the first scan after the upgrade deletes
  every log and up to 50 images per hour that are already due. Deleted logs and images stay deleted
  on a rollback; the old release ignores the columns.
- **The Role in the build namespace changes.** The chart grants the control plane `get` on the push
  Secret, limited by `resourceNames` to `imageBuild.pushSecret`, and the startup check verifies it: a
  control plane that may not get the Secret refuses to start, naming `get secrets/<pushSecret>`. A
  `Role` you manage yourself needs the rule before the new control plane starts.
- New chart value and instance setting `imageBuild.retentionSeconds` (default `604800`, at least
  3600). The push credential needs delete rights at the registry; a registry that refuses the delete
  (405, or an `UNSUPPORTED` code on a 4xx answer) is recorded on the build and not asked again, while
  other 403 answers (such as `DENIED`: the credential lacks the delete right) are a configuration
  fault: nothing is recorded and the next scan tries again.

### Chats without volumes

Chats have a [read-only workspace](../architecture/agent-runs.md#read-only-workspaces): their
sandbox gets an `emptyDir` instead of a PVC, and the harness session travels with the control
plane.

- The migration adds `tasks.read_only_workspace` (true for every chat) and the table
  `task_session_states`, and marks the volumes of existing chats as deleted. It deletes nothing in
  the cluster. New settings: `sandboxNamespace.readOnlyDataSizeLimit` (default `10Gi`) and
  `runs.chatKeepAliveSeconds` (default 1800; chats no longer use `runs.keepAliveSeconds`). Both have
  defaults; set `runs.chatKeepAliveSeconds` if you tuned `runs.keepAliveSeconds` for chats. The
  chart and the instance configuration check `sandbox.pvcSize` and
  `sandbox.readOnlyDataSizeLimit` at startup: a value that is no Kubernetes quantity above zero
  (`10GB`, `0`, `-1Gi`) now stops the control plane with an error that names the option.
- The continuation summary changed: tool lines now show the command, paths, pattern or URL of the
  call, the calls of the last two turns show their output, and a line names the entries dropped at
  the size cap. The agent gets the summary inside a block marked as background. No setting or
  stored data changes; a run that starts a new session after the upgrade gets the new format.
  The migrations add the project setting `continuation_summary` (default `mechanical`, so nothing
  changes until a board member selects `minion`) and the table `task_summaries`. The minion strategy
  runs its jobs in a third outbox dispatcher on the leader.
- The first run of an existing chat has no stored session: it starts a new session with the summary
  of the transcript (one `context_compacted` notice). Its files are stored when the run ends, and
  the run after it resumes the session.
- **Delete the old chat PVCs by hand.** Nothing removes them. Select them by label, not by name: a
  name ending in `-chat` could belong to something else in a shared namespace. First list the PVCs
  of the instance with the task key as a column, and check that the rows whose task key ends in
  `-CHAT` are the old chat volumes:

  ```bash
  kubectl get pvc -n <sandbox namespace> \
    -l app.kubernetes.io/managed-by=dark-factory,dark-factory.io/instance=<instanceName> \
    -L dark-factory.io/task-key
  ```

  Then delete exactly those names, for example `kubectl delete pvc -n <sandbox namespace>
  task-df-12-chat task-df-30-chat`.
- Rolling back: restore the database backup as always. A control plane of the old release creates a
  PVC for a chat again on its next run, and the chat starts once with the summary.

### Skills

- The migration adds the tables `skills`, `skill_versions`, `persona_skills`, `project_skills` and
  `run_skills`; no existing data changes. After the upgrade every run gets the built-in skill
  `dark-factory-basics`, and the system prompt of a run has a "Skills" section.
- Old runtimes ignore the new `Assign` fields and deliver no skills. A new runtime with an old
  control plane gets no skill directory and writes nothing.
- Rolling back: restore the database backup as always. Runtimes of the new release have written the
  skill directories below each task volume's home; an old runtime never touches them, so the
  harness keeps reading stale skills. Delete the task volumes, or remove `.claude/skills` and
  `.config/opencode/skills` below each home without following symlinks, before the downgraded
  runtimes start runs.
- Nothing else is needed: skills are managed in **Settings → Skills**.

### Factory minion

- The migrations make `model_usage.run_id` nullable and add the columns that name the caller of a
  usage record (a run, or a minion job with its project, task and persona), and add the table
  `minion_settings` with its one row. Existing usage records stay run records. The minion is
  **off** after the upgrade until a board member selects a model in the "Factory minion" section of
  **Model providers**.
- The control plane and the gateway come from the same chart version. A gateway pod of the previous
  version does not serve `Inference.Complete`: during a rolling upgrade the minion's background
  jobs fail with `UNIMPLEMENTED` and are retried (a retry costs no tokens, because the pod answers
  before any provider request).
- Rolling back needs the database backup taken before the upgrade, as always.

### Forge credential kinds

A credential reference has a **kind**: `token` (a fixed token, what every reference was before) or
`github-app` ([Connect GitHub with a GitHub App](../integrations/forges/github-app.md)).

- The migration of the `migrate` job adds the kind; every existing reference becomes `token` and
  nothing else changes. The control plane's `terminationGracePeriodSeconds` is now 40 seconds, 10
  seconds above its shutdown budget.
- **Before a rollback**, switch every project that uses a GitHub App reference to a token credential
  and delete all `github-app` references. The previous version reads such a reference as a fixed
  token and would send the App's private key to GitHub as a password for Git.

### OAuth grants

- The migration adds the tables `oauth_clients` and `oauth_grants` (empty) and the credential kind
  `oauth`, which has no secret reference. Existing references are unchanged. The first stored grant
  creates data key 1 in the default secret store ([OAuth grants](oauth-grants.md)); new values
  `dataKey.id`, `dataKey.algorithm` and `dataKey.discardUnreadable` (defaults 1,
  `xchacha20poly1305`, none).
- The control plane's Role in the instance namespace gets `delete` on Secrets (next to `create`,
  `update` and `get`), to discard a lost data key.
- No `oauth` reference exists before the connect flows do, so an older image still starts after a
  rollback.

### Forgejo OAuth applications

- The migration adds `oauth_clients.issuer`, `authorization_endpoint` and `generation`,
  `credential_refs.authorization_needed_since` and `authorization_needed_reason` (the
  "Authorization needed" mark) and `oauth_grants.account`. Existing references are unchanged. The
  kind **Forgejo OAuth application** needs a Forgejo route, `publicUrl` and an application registered
  in Forgejo ([Connect Forgejo with an OAuth
  application](../integrations/forges/forgejo-oauth.md)).
- **Before a rollback**, switch every project that uses an `oauth` credential to a token credential
  (**Projects → Forge credential**). The previous version has no plugin host support for the kind and
  its forge calls would fail without a secret reference.

### Secret stores

- **Credential values are cached for 30 seconds** per control plane replica
  (`secretStore.cacheTtlSeconds`, 0 to 300). A secret rotated in a store reaches a replica within that
  time. Set `secretStore.cacheTtlSeconds: 0` for the old behaviour. Persona signing keys and generated
  secrets are never read from the cache. Nothing else changes without `secretStore.plugins`
  ([Secret stores](secret-stores.md)).

### Commit signing

Every persona gets an Ed25519 signing key, and the Git proxy rejects task-branch commits that are
not signed with it (`df:signature`, [Git proxy](../security/git-proxy.md)).

- **Let active runs finish before the upgrade, or restart them afterwards.** The sandbox of a run
  that is active during the upgrade runs the old runtime image without the signing shim, so its
  pushes fail `df:signature`. A run that ends (or is stopped and resumed) starts again with the new
  runtime.
- The control plane's `Role` in the instance namespace gets `create` and `update` on Secrets: it
  creates `df-persona-key-<id>` and replaces it on a rotation. The chart renders this; a
  `Role` that you manage yourself needs the two verbs.
- Keys are created when a persona is saved and before the first run of a persona without one, so
  existing personas need no step. Register each persona's public key and commit email on the
  forge's bot account to have the forge show its commits as verified
  ([Verify persona commits on the forge](../using/verify-persona-commits.md)). Back up the new
  Secrets ([Backup and restore](backup.md)).

### Secret references

A credential reference holds one **secret reference** (`k8s://<secret>/<key>`) instead of a Secret
name and a key, and the instance configuration names webhook secrets the same way
([Credential references](../using/setup.md#credential-references)).

- The migration of the `migrate` job rewrites every credential reference to
  `k8s://<secret name>/<key>`; nothing else to do. A credential reference whose key is `.` or `..`
  stops the migration before any change and names the reference (Kubernetes never accepted such a
  key). Change or delete these references with the old version, then upgrade again.
- A hand-written instance configuration must change `plugins.<name>.webhookSecret` from
  `{name, key, generate}` to `{ref: "k8s://<name>/<key>", generate}`; the control plane does not
  start with the old form and names the unknown field. The Helm chart renders the new form from the
  same values (`existingSecret`, `key`).
- Secrets that the control plane creates from now on (generated webhook secrets, persona signing
  keys) carry only the labels `app.kubernetes.io/name`, `app.kubernetes.io/managed-by` and
  `app.kubernetes.io/instance`. The labels `app.kubernetes.io/component=webhook-secret`,
  `dark-factory.io/plugin` and `dark-factory.io/persona-key` are gone; existing Secrets keep theirs.
  Update backup and cleanup scripts that select by them ([Backup and restore](backup.md)).
- The credential form checks the grammar of the secret reference only. A reference the secret store
  refuses, for example a Secret name in upper case, fails when it is used, with an error that names
  the reference.
- Rolling back needs the database backup taken before the upgrade: the old control plane cannot
  read the new `secret_ref` column ([Rolling back](#rolling-back)).

### Private health port

The kubelet probes of the control plane and the gateway moved to a port of their own,
`controlPlane.ports.health` and `gateway.ports.health`, both `8081` by default ([Health
ports](../security/#health-ports)).

- The UI port no longer serves `/healthz` and `/readyz`; they answer `404` there. Point an uptime
  check at `/assets/logo.svg` or at the metrics instead.
- The gateway's health port was `8080`. A check aimed at it must use `8081`.
- The render fails when the health port equals another port of the same component, for example a
  values file that sets `gateway.ports.proxy: 8081`. Set a different health port.
- With a CNI that filters traffic from the node (Cilium with `--allow-localhost=policy`) allow it for the
  health port, or the pods never become ready ([Troubleshooting](troubleshooting.md)).
- An instance configuration outside the chart must set `sandbox.runtimeImage` and
  `sandbox.issuerName`; they have no default any more. The chart renders `dataKey` and the limits
  of the secret store plugin (`callTimeoutSeconds`, `memoryMib`) only when you set them; the
  defaults are unchanged.

### Sandbox values moved, no sandbox LimitRange

The chart no longer renders a `LimitRange` in the sandbox namespace. The size of sandbox pods is
`sandbox.resources` (defaults: requests `250m`/`512Mi`, limits `2`/`4Gi`, the values the LimitRange
applied), and every sandbox pod carries it ([Sandbox nodes and resources](sandbox-nodes-and-resources.md)).
Three values moved from `sandboxNamespace` to `sandbox`, and the old keys fail the render with a
message naming the new key:

| Old value | New value |
| --- | --- |
| `sandboxNamespace.runtimeClassName` | `sandbox.runtimeClassName` |
| `sandboxNamespace.imagePullSecrets` | `sandbox.imagePullSecrets` |
| `sandboxNamespace.serviceAccountName` | `sandbox.serviceAccountName` |
| `sandboxNamespace.limitRange.defaultRequestCpu` | `sandbox.resources.requests.cpu` |
| `sandboxNamespace.limitRange.defaultRequestMemory` | `sandbox.resources.requests.memory` |
| `sandboxNamespace.limitRange.defaultCpu` | `sandbox.resources.limits.cpu` |
| `sandboxNamespace.limitRange.defaultMemory` | `sandbox.resources.limits.memory` |

- Upgrade with `--values` or `--reset-then-reuse-values` (Helm 3.14 or newer). `--reuse-values` carries
  the old keys, so the render fails, and it misses the defaults of the new keys.
- The control plane and the gateway roll once (new pod template, anti-affinity). Running sandboxes
  keep their spec. Brief unavailability during the roll:
  - Control plane: a surge pod starts first and the leader Lease passes to it. The web UI and the
    agent port drop their connections during the switch; sandboxes reconnect.
  - Gateway: the connections of the terminating pod (sandbox egress, Git proxy) are cut, also with
    two or more replicas (the PodDisruptionBudget does not apply to rolling updates). With one
    replica new connections fail until the new pod is ready; with two or more they go to a ready
    replica.
- Later changes of `sandbox.nodeSelector`, `sandbox.tolerations`, `sandbox.affinity`,
  `sandbox.resources` or `sandbox.runtimeClassName` roll both as well (both hash the whole
  configuration); running sandboxes keep their spec and new values apply to pods created afterwards.
  A change of `podAntiAffinity` or `affinity` of a component rolls only that component.
- Upgrade window: Helm deletes the LimitRange while the old control plane still leads. Sandbox pods
  it creates in that time have no resources and the `ResourceQuota` rejects them
  (`must specify limits.cpu`); the run ends `provisioning_failed` and is queued again, which counts
  towards `runs.maxAutoResumes`. Upgrade when no run is starting to avoid it.
- With `sandboxNamespace.create: false`, sandboxes now get the chart defaults instead of no size from
  Dark Factory. On runc that is a 4Gi memory limit (a heavy build can end `OOMKilled`); an
  operator-managed LimitRange stops filling in defaults, and its `max` or ratio rules can reject the
  new values. To keep the old behaviour set `sandbox.resources: {requests: null, limits: null}`.
- `controlPlane.podAntiAffinity` and `gateway.podAntiAffinity` default to `soft`: the replicas prefer
  different nodes, a single-node cluster is unaffected.

### Gateway replicas

`gateway.replicas` now defaults to `1` (was `2`, minimum `2`) and the gateway PodDisruptionBudget
exists only with more than one replica. A release that relied on the default runs one gateway after
the upgrade. To keep two, set `gateway.replicas: 2` in your values.

### Prompt batches

The agent protocol replaces the singular `Prompt` control message with `Prompts` batches. The
sandbox runtime and control plane must come from the same release and chart version. If you pin
their images, align both pins with that version.

Let active runs finish before upgrading, or accept the interrupted-run behavior described above.
Roll back the runtime and control plane together, following the
[database restore requirements](#rolling-back).

### Cluster-scoped RBAC names

The cluster-scoped `ClusterRole`s and `ClusterRoleBinding`s and the reader `Role`s in
`clusterTargets.namespaces` now carry the release namespace in their names
(`<release-namespace>-<fullname>-…`), so that [several instances](multiple-instances.md) can share
a cluster. `helm upgrade` removes the old objects and creates the new ones; no step is needed.

If `<release-namespace>-<fullname>` is longer than 40 characters, it is now shortened with a hash
instead of being cut off, which also renames the chart-created CA (`tls.ca.create: true`).
cert-manager then issues new certificates from a new CA: let active runs finish before the upgrade,
since sandboxes with a certificate of the old CA lose their connection.

### Model providers (inference endpoint)

From this release on, harnesses reach their model through the gateway's
[inference endpoint](../security/inference-endpoint.md), and every persona uses a
[model provider](../using/model-providers.md) instead of a harness credential. No model credential
reaches a sandbox any more.

1. The `migrate` job converts the data: for every credential that personas used as harness
   credential, it creates one model provider "Claude subscription (<credential name>)" (Anthropic
   Messages, `https://api.anthropic.com`, scheme `claude-subscription`) and points those personas
   at it.
2. A persona without a harness credential stops the migration with a message naming the persona.
   The `migrate` job fails and the release stays on the old version. Give the persona a harness
   credential (or delete it), then upgrade again.
3. After the upgrade, check **Settings → Model providers** and the persona list; add providers for other
   services as needed. A persona created later needs a model provider.
4. Remove `api.anthropic.com` from the instance egress allowlist: model traffic no longer uses the
   egress proxy. Leaving the entry is harmless.
5. Run the gateway and the control plane from the same chart version: the gateway reports usage
   over a new internal call.

6. The Helm value and instance setting `forge.allowPlainHttp` moved to `network.allowPlainHttp`,
   because it now also governs the model provider upstreams. There is no alias: rename it in your
   `values.yaml` (or in the `network` section of a hand-written instance config). The old key is ignored silently, and plain HTTP stays off until you do.

To roll back, restore the database backup taken before the upgrade, then roll back the release
(see above): the migration cannot be reverted.

### Provider models and the OpenCode harness

Personas now select a model of their [model provider](../using/model-providers.md#models), and the
harness `opencode` is available ([guide](../using/opencode.md)).

1. The `migrate` job turns the model of every persona into a model of its provider on Anthropic
   Messages, without limits, and the persona references it. The Anthropic Messages API must be
   one of the provider's (the providers the previous migration created are).
2. A persona without a model stops the migration with a message naming the persona. The `migrate`
   job fails and the release stays on the old version. Set a model on the persona (or delete it),
   then upgrade again. The model is required from now on.
3. After the upgrade, add the models you use on the provider's **Models** tab (the presets
   prefill them) before you create personas on a new provider; a persona can only select a model
   the provider lists.
4. The agent protocol changed: the runtime writes the files of `Assign.harness.acp.files`
   instead of fixed Claude Code paths. Run the sandbox runtime and the control plane from the same chart
   version; let active runs finish before the upgrade.
5. A new image `opencode-harness` and the values `image.harness.opencode.*` (instance setting
   `harness.opencode.image`) hold OpenCode. The chart default tag is the OpenCode version; released
   charts pin the image digest.
6. The `claude-harness` image has no launcher any more: the default `harness.claudeCode.adapterCommand` is
   `["/opt/harness/claude-code/bin/node", "/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js"]`
   (it was `["/opt/harness/claude-code/bin/claude-agent-acp"]`). If you override the setting, change it
   to the new command, otherwise `claude-code` runs fail to start. Use the chart version for the control
   plane and the harness image together.

To roll back, restore the database backup taken before the upgrade, then roll back the release.

### The Mistral Vibe harness image

The harness `mistral-vibe` runs from a new image `mistral-vibe-harness` (values
`image.harness.mistralVibe.*`, instance setting `harness.mistralVibe.image`), mounted read-only at
`/opt/harness/mistral-vibe` in `mistral-vibe` runs.

1. The image brings its own Python and C runtime
   ([ADR-0083](https://github.com/prskr/dark-factory/blob/main/docs/adr/0083-harness-images-bring-their-own-c-runtime.md)):
   a python-build-standalone prefix, the hash-locked Vibe wheels and a glibc runtime from pinned
   Debian packages. It runs in any project image, glibc or musl, on amd64 and arm64; there is no
   launcher and no `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH`.
2. The chart default tag is the Vibe version; released charts pin the image digest. The copies of
   the version (`MODULE.bazel`, `requirements.lock`, the df-core default, the chart values and
   README, the reference docs) are checked by `deploy/images/check_versions.sh`; Renovate bumps
   them in one PR ("Mistral Vibe harness") and rewrites `requirements.lock`.
3. The instance CA reaches the harness Python only through `DF_HARNESS_CA_FILE`: the image's
   `sitecustomize.py` loads it into every SSL context the harness creates. An unreadable file
   fails the start with a message naming the variable and the path, before the first model
   request. The tools the agent runs keep their own CA store.
4. The Python user site is off (the prefix's `pyvenv.cfg`): a package a tool installs into
   `~/.local` does not change the harness.
5. The migration of the `migrate` job extends the check on `personas.harness` with `mistral-vibe`.
   Existing personas and providers stay valid, and the chart's `image.harness.mistralVibe` default
   leaves existing values files unchanged: nothing is breaking.

**Rolling back:** an older release refuses the runs of `mistral-vibe` personas (unknown harness);
every other persona is unaffected. Before you roll back, move those personas to another harness or
leave them unused — personas cannot be deleted (there is no persona delete, and `tasks.persona_id`
blocks it). The wider check constraint does no harm to an older release, so this change needs no
database restore on its own.

### Provider kind

A model provider has a **kind** next to its wire APIs: `generic` (the plain wire format) or
`mistral` (Mistral's own chat dialect). The generated harness configuration follows it — Vibe's
provider backend and OpenCode's AI SDK package
([Model providers](../using/model-providers.md#provider-kind)).

1. The migration of the `migrate` job adds `model_providers.kind` with the default `generic` and a
   check on the two values. **Every existing provider keeps `generic`** — nothing is breaking, and
   the audit log records kind changes with the provider's other fields.
2. **Set the kind of a Mistral provider by hand**: edit the provider and set **Kind** to *Mistral*
   (the Mistral preset sets it for new providers). With kind `generic`, a `mistral-vibe` run
   against Mistral fails after the first tool call with `422`, because the generic dialect sends
   the earlier reasoning back as `reasoning_content`, which Mistral rejects; the gateway logs the
   answer. A provider of kind `mistral` offers only OpenAI Chat Completions.
3. On a provider of kind `mistral`, a `mistral-vibe` run makes two first-party requests at start
   (the managed-config fetch and the model-card fetch) that the gateway answers with 404 and logs
   as warnings; Vibe continues without them. What the gateway should serve on `/v1/models` and
   `/v1/models/<model>` may change in a later release.

**Rolling back:** the column with its default and check constraint does no harm to an older
release; providers keep working with the kind the older release ignores. No database restore is
needed for this change on its own.

### Persona identity

Every persona now has a handle, a display name and a commit email, and agents commit as their
persona ([Give a persona its identity](../using/setup.md#give-a-persona-its-identity)).

1. **Let active runs finish, or cancel them, before the upgrade.** An active run can hold unpushed
   commits with the old instance identity, which the Git proxy would reject (`df:identity`) against
   the persona's identity. Run the control plane, the gateway and the sandbox runtime image from the
   same chart version.
2. The `migrate` job gives every persona an identity. The handle is the name as a slug (lower
   case, other characters than letters and digits become `-`, at most 39 characters; `persona` if
   nothing is left); a handle that an earlier persona (by creation time) holds gets `-2`, `-3`, ….
   The display name is the old name without control characters, `<` and `>`, at most 100
   characters. The commit email is `<handle>@dark-factory.localhost`. Runs that exist get the
   identity of their persona.
3. **Set real emails.** Commits after the upgrade carry the placeholder email until you edit the
   persona. Check **Settings → Personas**.
4. `create_task` takes the persona's **handle**; `list_personas` returns handle, display name and
   description. Agents that named a persona by its old name need the handle.
5. The key `agent.commitIdentity` of the instance configuration file is removed: delete it from
   your file, the configuration fails validation with it (the chart has no value for it). The runtime has no
   built-in author any more and fails a run whose `Assign` has no commit identity.

To roll back, restore the database backup taken before the upgrade, then roll back the release.

### Task retention and the artifact move

Closed tasks and archived chats can now be deleted automatically after a retention period
([Task retention](task-retention.md)). Nothing is deleted until a period applies — the instance
period `taskRetention.deleteAfterDays` (default `0`, off) or a project's own period — and 7 days
have passed, or a board member deletes a task by hand (a deletion by hand needs no period).

- The migration adds the tombstone and retention columns, the tables `instance_retention`,
  `model_usage_totals`, `task_export_leases`, `blob_refs` and `stored_blobs`, and copies the
  artifact content and the session snapshots into `stored_blobs`. It deletes no data; it backfills
  `closed_at` and `blob_refs`.
- **Rolling update:** replicas of the previous release keep working during the rollout; the old
  `content` and `data` columns stay. Rows written by the new release carry only a `blob_key`.
- **Rolling back** after the new release has written artifacts or session snapshots needs the
  manual SQL copy back from `stored_blobs` first
  ([Task retention](task-retention.md#rolling-back-after-the-artifact-move)); afterwards the old
  columns hold the content again. Once a task has been deleted, its content is gone; restore the
  database backup to undo it.
- New chart value `taskRetention.deleteAfterDays` (default `0`).

### Other releases

Some releases need a step beyond `helm upgrade`, for example removing the forge host from the egress
rules after the switch to the Git proxy. They are listed in the release notes and in the
[chart README](https://github.com/prskr/dark-factory/blob/main/deploy/helm/dark-factory/README.md).

### Landlock for the harness

The runtime now starts every harness inside a Landlock domain (`sandbox.landlock: enforce`, the
default). Nodes need Linux 6.12 or newer with `landlock` in the LSM list (with Kata, the guest
kernel). On other nodes, every run fails with a `sandbox.landlock_unavailable` notice until the
kernel is upgraded or you set `sandbox.landlock: disabled` in your values, which runs the harness
unrestricted. The harness can write only `/data/repo`, `/data/home`, `/tmp` and `/dev`; tools that write
elsewhere fail with `Permission denied`. See
[Sandbox filesystem isolation](../security/sandbox.md).
