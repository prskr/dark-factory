---
title: Agent channel configuration
linkTitle: Agent channel
weight: 2
---
`dark-factory serve` starts the agent port and the run scheduler. Settings come from the instance
configuration file (`--config`, default `/etc/dark-factory/config.yaml`).

## Configuration

| Key | Required | Default | Effect |
|-----|----------|---------|--------|
| `server.agentPort` | no | `9443` | Port of the mTLS agent service, separate from `server.httpPort`. |
| `server.healthPort` | no | `8081` | Port of the plain HTTP health listener: serves only `/healthz` and `/readyz` (no login), and is in no Service. |
| `agent.tls.certFile` | yes | none | PEM server certificate (chain) of the agent port. `serve` refuses to start without `agent.tls`. The three files are checked for changes at most every 10 s; changed (rotated) material applies to new connections without a restart, material that does not parse is ignored with a warning. |
| `agent.tls.keyFile` | yes | none | PEM private key of `certFile`. |
| `agent.tls.clientCaFile` | yes | none | PEM CA bundle. Client certificates must chain to it. |
| `agent.gitUsername` | no | `dark-factory` | User name the gateway's Git proxy sends with the project's forge token. |
| `harness.claudeCode.image` | no | `ghcr.io/prskr/dark-factory/claude-harness:0.118.1` | Harness image, mounted read-only at `/opt/harness/claude-code` in the sandbox of every run whose project has no adapter command. The tag is the adapter version. The chart renders it from `image.harness.claudeCode.*`. |
| `harness.claudeCode.adapterCommand` | no | `["/opt/harness/claude-code/bin/node", "/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js"]` | ACP adapter command from the harness image; a project's own adapter command replaces it (and the harness image mount). Personas have no adapter command. |
| `harness.claudeCode.env` | no | `{}` | Non-secret environment for the harness (`Assign.harness.acp.env`). |
| `harness.claudeCode.settingsJson` | no | `""` | Claude Code `settings.json` content. A non-empty value is passed as the harness file `.claude/settings.json` (`Assign.harness.acp.files`), which the runtime writes before every start. |
| `harness.opencode.image` | no | `ghcr.io/prskr/dark-factory/opencode-harness:2.5.1` | Image of the `opencode` harness (patched OpenCode release binary and the musl runtime it needs), mounted read-only at `/opt/harness/opencode` in the sandbox of every `opencode` run whose project has no adapter command. The tag is the OpenCode version. The chart renders it from `image.harness.opencode.*`. A blank value counts as not configured: such a run fails provisioning with a message naming the harness. |
| `harness.opencode.adapterCommand` | no | `["/opt/harness/opencode/bin/opencode", "acp"]` | ACP adapter command from the harness image; a project's own adapter command replaces it (and the harness image mount). |
| `harness.opencode.env` | no | `{}` | Non-secret environment for the harness (`Assign.harness.acp.env`). The environment below wins over it. |
| `harness.mistralVibe.image` | no | `ghcr.io/prskr/dark-factory/mistral-vibe-harness:3.2.10` | Image of the `mistral-vibe` harness (the Vibe prefix with its own Python and C runtime), mounted read-only at `/opt/harness/mistral-vibe` in the sandbox of every `mistral-vibe` run whose project has no adapter command. The tag is the Vibe version. A blank value counts as not configured: such a run fails provisioning with a message naming the harness. |
| `harness.mistralVibe.adapterCommand` | no | `["/opt/harness/mistral-vibe/bin/vibe-acp"]` | ACP adapter command from the harness image; a project's own adapter command replaces it (and the harness image mount). |
| `harness.mistralVibe.env` | no | `{}` | Non-secret environment for the harness (`Assign.harness.acp.env`). The environment below wins over it. |
| `runs.maxWallClockSeconds` | no | `7200` | `Assign.budgets.max_wall_clock`. Counts from the runtime's first `Hello`, not from run creation. A value too large to represent as a date means no limit. |
| `runs.connectTimeoutSeconds` | no | `600` | Time from run creation until the runtime opens its stream; then the run fails with `connect_timeout`. |
| `runs.cancelGraceSeconds` | no | `300` | Grace after the wall-clock budget. |
| `runs.keepAliveSeconds` | no | `600` | How long a run of a task waits for a follow-up after a normal turn end (`awaiting_input`) before the control plane sends `Release` and the run ends `end_turn`. `0` releases right after the turn. A run that waits for a job (`awaiting_job`) is not released. Idle time counts toward `maxWallClockSeconds`. |
| `runs.chatKeepAliveSeconds` | yes | none (the chart renders `1800`, 30 minutes) | The same as `runs.keepAliveSeconds` for the runs of chats (task kind `chat`), which wait for a human: how long a chat run stays up after a normal turn end before the control plane sends `Release`. `0` releases right after the turn. A chat run that waits for a job (`awaiting_job`) is not released. `runs.keepAliveSeconds` applies to every other task. Idle time counts toward `maxWallClockSeconds`. Under slot pressure the chat run that has been idle longest is released regardless. |
| `sandbox.sharedDirSizeLimit` | yes | none (the chart renders `1Gi`) | Size limit of the shared directory (`/var/factory/shared`) of a run with sidecars, a Kubernetes quantity above zero. |
| `sandbox.sidecarDefaultResources` | yes | none (the chart renders requests `100m`/`128Mi`, limits `1`/`1Gi`) | `requests` and `limits` a sidecar gets for what its definition doesn't set. `{}` sets nothing. Invalid resource names or quantities fail startup. `limits` must not hold `ephemeral-storage`: a limit on a sidecar limits the whole pod, so the control plane refuses to start with it and names the key; use a sidecar's scratch size limit instead. A default ephemeral storage request stays allowed. |
| `sandbox.gitNetworkTimeoutSeconds` | yes | none (the chart renders `1800`) | Time limit in seconds, above zero, of a Git command that talks to the remote in a sandbox (clone, fetch, push, the checkout of a blobless clone). The control plane passes it into the sandbox pod as `DF_GIT_NETWORK_TIMEOUT_SECONDS`. See the [Helm reference](../../operations/sandbox-nodes-and-resources.md#reference). |
| `sandbox.readOnlyDataSizeLimit` | yes | none (the chart renders `10Gi`) | Size limit of the `emptyDir` that is `/data` of a run with a read-only workspace (a chat or a read-only subtask; no PVC). A Kubernetes quantity above zero: the full quantity grammar is accepted (`10Gi`, `500Mi`, `1.5G`, `10e9`, `20000m`, `+5Gi`); `0`, a negative value, `10GB` or any other text is rejected at startup with an error naming the option. A pod above the limit is evicted and the run ends as a lost sandbox. `sandbox.pvcSize` is checked the same way. The chart value is `sandboxNamespace.readOnlyDataSizeLimit`. |
| `sandbox.defaultImage` | no | unset | Image of the projects whose image source is "Instance default". Unset or blank: the project form does not offer that source, a project that still uses it shows the notice "No project image", the startup log warns naming it, and its tasks stay queued. The chart value is `sandbox.defaultImage`. |
| `imageBuild.namespace` | no | unset | Namespace of the build pods. It is never created by the control plane; startup checks that it exists and that the control plane may create, get, list, watch and delete pods, get pod logs, create and delete ConfigMaps and list and watch events there (only while image builds are enabled). The chart value is `buildNamespace.name`. |
| `imageBuild.registryPrefix` | no | unset | Registry path the images are pushed under: `<registryPrefix>/<project key in lower case>:<context hash>-<build number>`. Lower case, no trailing `/`. |
| `imageBuild.pushSecret` | no | unset | Name of the `kubernetes.io/dockerconfigjson` Secret in the build namespace that the pusher mounts. Its existence is not checked: a build whose pod cannot mount it fails with a reason naming the Secret. |
| `imageBuild.builder.image` | no | unset | Image of the builder init container, which writes an image tarball in the format of `docker save` and gets no credentials. |
| `imageBuild.builder.args` | no | Kaniko arguments | Arguments of the builder; empty uses `--context=dir://$(DF_CONTEXT_DIR) --dockerfile=$(DF_CONTAINERFILE) --no-push --tar-path=$(DF_OUTPUT) --destination=$(DF_IMAGE_REF)`. |
| `imageBuild.pusher.image` | no | unset | Image of the pusher container, which pushes the tarball and writes `<image>@sha256:<digest>` to its termination message. |
| `imageBuild.pusher.args` | no | `crane push` arguments | Arguments of the pusher; empty uses `push $(DF_OUTPUT) $(DF_IMAGE_REF) --image-refs /dev/termination-log`. |
| `imageBuild.deadlineSeconds` | no | `1800` | At least 1. A build pod that runs longer is stopped and the build fails with "deadline exceeded". |
| `imageBuild.maxConcurrent` | no | unset | At least 1. Builds that run at the same time across projects; further builds wait as `queued` and start in order. Unset: no limit. |
| `imageBuild.resources` | no | none | `requests` and `limits` (resource name to quantity) of both containers of a build pod. |
| `volumes.retainAfterCloseSeconds` | no | `604800` (7 days) | The volume of a `completed` or `cancelled` task without an active run is deleted this long after its last run ended. A task with a read-only workspace (a chat) has no volume: this check never touches it or its stored session state. The volume of a task whose pull request was merged is deleted at the next check, whatever this value. The check runs once per hour on the replica holding the instance Lease (not without a cluster). `0` deletes at the next check; a value too large to represent as a date means never. |
| `volumes.idleTtlSeconds` | no | `2592000` (30 days) | The volume of any task with a writable workspace and without an active run is deleted this long after its last run ended; same check and value rules as `retainAfterCloseSeconds`. The next run creates a fresh volume, clones again and restores the WIP snapshot. A board member can delete a volume at once with "Reset workspace" (`crates/df-web/README.md`). |
| `taskRetention.deleteAfterDays` | no | `0` | The task retention period in days: a closed task or archived chat becomes due this many days after its closed time, and the leader's hourly scan deletes it then ([Task retention](../../operations/task-retention.md)). `0` (the default) turns automatic deletion off. Turning retention on or shortening the period starts a 7-day grace: nothing is deleted earlier than 7 days after the change. The chart value is `taskRetention.deleteAfterDays`. |
| `runs.maxConcurrent` | no | `4` | At least 1 (0 is rejected at startup). Runs of tasks that may be non-terminal at the same time, counted across all replicas; the runs of chats count against `runs.maxConcurrentChats`. Further due tasks keep their status until a slot frees and then start oldest resume time first. |
| `runs.maxConcurrentChats` | no | `2` | At least 1 (0 is rejected at startup). Runs of chats that may be non-terminal at the same time, counted across all replicas. Chat runs count against this limit and not against `runs.maxConcurrent`, and task runs don't count against it. When a chat is queued and no chat slot is free, the chat run that has waited longest after a turn (inside `runs.chatKeepAliveSeconds`) is released (never one that waits for a job); its chat keeps its status and the queued chat starts in the freed slot. Set both limits with the capacity of the cluster in mind: together they bound the sandboxes that run at once. |
| `runs.maxAutoResumes` | no | `3` | Consecutive automatic resumes after `sandbox_lost`, `connect_timeout` or `provisioning_failed` (backoff `scheduling.resumeBackoffSeconds` x (resumes + 1), 2 min x (resumes + 1) by default); then the task becomes `failed`. A message or a run that ends with a `RunReport` resets the count; a capacity rejection does not count. |
| `scheduling.tickMillis` | no | `5000` | Between 1 and 60000 (anything else is rejected at startup, naming the setting). How often the scheduler looks for due tasks (resume times, freed run slots) and ends timed-out runs. A due task starts within one tick. It also paces the check for lost sandboxes after a start and the poll of the outbox dispatcher, which runs jobs whose retry delay elapsed. For test clusters: a low value (for example `500`) starts tasks sooner at the cost of CPU; production keeps the default. |
| `scheduling.resumeBackoffSeconds` | no | `120` | Between 1 and 3600. Base of the automatic resume after `sandbox_lost`, `connect_timeout` or `provisioning_failed`: the n-th resume starts n times this long after the run ended. Also the wait after a capacity rejection (`provisioning_failed` with the detail `capacity`). A rate limit resumes at the provider's retry time and is not affected. For test clusters: a few seconds make a failed start visible sooner. |
| `scheduling.forgeRetryBaseSeconds` | no | `30` | Between 1 and 600. Delay before the first retry of a failed pull request action (`pr.sync`, `pr.mark_draft`); it doubles up to 10 minutes, and the action is given up after one hour. Those two limits are fixed. For test clusters: a few seconds. |
| `tasks.maxDepth` | no | `5` | At least 1. Most ancestors a task created by an agent may have: `create_task` fails with an error naming `tasks.maxDepth` when the calling task has this many ancestors already (so it cannot create subtasks). Tasks created in the UI are not limited. |
| `tasks.maxOpenSubtasks` | no | `10` | At least 1. Open subtasks a task may have at once: `create_task` fails with an error naming `tasks.maxOpenSubtasks` while the calling task has this many. Which subtasks count as open, including a `failed` subtask based on its parent that still has a pull request or a pending job that opens one: see [Delegation](../../using/delegation.md#limits). |
| `artifacts.maxTextBytes` | no | `1048576` (1 MiB) | Largest text artifact (`write_artifact`). Between 1 and 8388608 (8 MiB, the most the runtime sends); anything else is rejected at startup. |
| `artifacts.maxImageBytes` | no | `3932160` (3.75 MiB) | Largest image artifact (PNG, JPEG, WebP, GIF), also limited to 8000 px per side (a constant). Same range as `maxTextBytes`. |
| `artifacts.maxPerTask` | no | `50` | Artifacts per task, at least 1. Replacing an artifact does not count; a write of a new name over the limit is rejected. |
| `web.showHiddenBlocks` | no | `false` | Show transcript content blocks marked `hidden` (instructions for the agent, e.g. the `set_task_title` request) in the task page and the queued message stack, muted and labeled "Instruction for the agent". Hidden blocks are always delivered to the harness. A queued forge webhook message always shows its one-line event summary ("Forge events: alice requested changes on PR #41") in the stack, with the option on as well. Read at startup; a change needs a restart. |
| `web.codeTheme.light` | no | `Dark Factory` | Theme of highlighted code blocks in agent messages and of the code in the diffs of tool calls, in the light UI theme. `Dark Factory` (the own theme, whose colors are the design tokens) or any other theme bundled with `arborium`: both settings accept every valid name, and the lists below group the themes by color scheme for orientation only. An unknown name — the old `syntect` names among them — fails startup with an error that names the option and lists the valid themes. Only the default `Dark Factory` is checked for the minimum contrast; another theme can miss it. Read at startup; a change needs a restart. |
| `web.codeTheme.dark` | no | `Dark Factory` | Theme of highlighted code blocks and diffs in the dark UI theme; same rules as `web.codeTheme.light` (`Dark Factory` or any bundled theme, the lists below grouping them by color scheme for orientation only). Only the default `Dark Factory` is checked for the minimum contrast; another theme can miss it. |
| `web.preloadCodeLanguages` | no | `bash`, `python`, `json`, `yaml`, `typescript`, `markdown` | Languages whose highlighting is loaded at startup, before the control plane accepts requests. Every other supported language loads on first use, so the option does not change which languages are highlighted; an empty list preloads nothing. A name resolves like a fence tag: the canonical language names listed below, an alias or any case are valid; an unknown name fails startup with an error that names the option and lists the valid names. Read at startup; a change needs a restart. |
| `lifecycleEvents.signingKeyFile` | no | none | PEM file with the instance's Ed25519 private key (PKCS#8, as written by cert-manager or `openssl genpkey -algorithm ed25519`). Unset, lifecycle events are off: nothing is recorded or sent, and `GET /lifecycle-events/public-key` answers `404`. Set, `serve` refuses to start if the file cannot be read or holds no Ed25519 key; the public key is served at `GET /lifecycle-events/public-key` (`whpk_<base64>`, no login). Read at startup. |
| `lifecycleEvents.subscriptions[].url` | no | `[]` | Instance subscription: receives the events of every project. Must be an `http(s)` URL; any address is allowed, including cluster-internal ones. Subscriptions without `signingKeyFile` refuse the start. |
| `lifecycleEvents.subscriptions[].events` | no | `[]` (all) | Event types sent to this subscription (`volume.provisioned`, `volume.destroyed`, `sandbox.provisioning`, `sandbox.provisioned`, `sandbox.provisioning_failed`, `sandbox.destroyed`). Empty means all, including types added later. An unknown type refuses the start. |

The valid names of `web.codeTheme.light` and `web.codeTheme.dark`, grouped by color scheme for
orientation: both settings accept every name. `Dark Factory` has colors for each scheme; the
others are the display names of the themes bundled with `arborium`:

- Light: `Dark Factory`, `Alabaster`, `Ayu Light`, `Catppuccin Latte`, `Dayfox`, `GitHub Light`, `Gruvbox Light`, `Light Owl`, `Lucius Light`, `Melange Light`, `Rustdoc Light`, `Solarized Light`
- Dark: `Dark Factory`, `Ayu Dark`, `Catppuccin Frappé`, `Catppuccin Macchiato`, `Catppuccin Mocha`, `Cobalt2`, `Desert256`, `Dracula`, `EF Melissa Dark`, `Evergarden Fall`, `GitHub Dark`, `Gruvbox Dark`, `Kanagawa Dragon`, `Melange Dark`, `Monokai`, `Nord`, `One Dark`, `Rosé Pine Moon`, `Rustdoc Ayu`, `Rustdoc Dark`, `Solarized Dark`, `Tokyo Night`, `Zenburn`

The valid names of `web.preloadCodeLanguages` are the canonical names of the supported languages
listed below; a name resolves like a fence tag, so an alias (for example `rs` or `yml`) and any
case name the same language. The enum of the Helm values schema lists the canonical names and
every alias, in lower case:

- Languages: `bash`, `c`, `c-sharp`, `cpp`, `css`, `diff`, `dockerfile`, `go`, `hcl`, `html`, `ini`, `java`, `javascript`, `json`, `make`, `markdown`, `php`, `proto`, `python`, `ruby`, `rust`, `scala`, `sql`, `starlark`, `toml`, `tsx`, `typescript`, `wit`, `xml`, `yaml`

The Helm chart sets `agent.tls` to the cert-manager secret mounted at `/etc/dark-factory/tls`.

The commit identity of a run is not a setting: it is the identity of the run's persona (display name
and commit email), copied onto the run when it is created and sent as
`Assign.workspace.commit_identity`. The gateway's Git route carries the same values, so the sandbox
and the `df:identity` check always agree. An edit of a persona applies to runs created after it. The
former setting `agent.commitIdentity` is removed; a configuration file that still has it fails
validation (unknown field).

A tool call has a fixed budget of 60 s. A handler that is not done by then, or is still running when a
shutdown drain (20 s, below the 30 s grace of the control plane) runs out of budget, stores an error
result ("the call timed out" or "the call was interrupted by shutdown", each with the hint that the
effect may have happened), and a re-sent call reads that result instead of running again. The
teardown of a finished run runs next to the session and is covered by the same drain.

The `scheduling` section holds only waits after which the control plane acts on its own. Timeouts
(handshake, connect, keepalive, drain, wall clock) are fixed or have their own setting under `runs`,
because shortening them changes how failures behave, not how fast things run. The Helm chart renders
the section from `scheduling.*` of the values.

### Harness environment and files

The control plane builds `Assign.harness.acp` per run from the persona's harness and the persona's
model. The wire API is the one of the model; the harness has no order of preference. Configured
`harness.<name>.env` entries are added first, so the values below win.

| | `claude-code` | `opencode` | `mistral-vibe` |
|---|---|---|---|
| Wire APIs the harness can use | Anthropic Messages | OpenAI Chat Completions, OpenAI Responses, Anthropic Messages | OpenAI Chat Completions, OpenAI Responses, Anthropic Messages |
| Base URL | `ANTHROPIC_BASE_URL` = `<gateway>/inference` | none; in the configuration document | none; `api_base` in the configuration document |
| Persona's model | `ANTHROPIC_MODEL` = the model ID (`ANTHROPIC_SMALL_FAST_MODEL` stays unset) | none; `model` and `small_model` in the configuration document | none; `active_model` and the `[[models]]` entry in the configuration document |
| Placeholder key `df-placeholder` | `CLAUDE_CODE_OAUTH_TOKEN` (provider scheme `claude-subscription`), otherwise `ANTHROPIC_API_KEY` | none; in the configuration document | `MISTRAL_API_KEY` |
| CA file `/run/factory/ca/ca.crt` | `NODE_EXTRA_CA_CERTS` | `NODE_EXTRA_CA_CERTS` | `DF_HARNESS_CA_FILE`, read only by the `sitecustomize.py` of the harness image's Python; the agent's tools keep their own CA store |
| Fixed variables | `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`; `CLAUDE_CODE_EXECUTABLE=/opt/harness/claude-code/bin/claude` only when the run mounts the harness image | `OPENCODE_DISABLE_MODELS_FETCH=1`, `OPENCODE_DISABLE_AUTOUPDATE=1` | `VIBE_DISABLE_EXTERNAL_MONITORING=1` |
| Configuration document | none | `OPENCODE_CONFIG_CONTENT` (below) | the file `.vibe/config.toml` (below) |
| System prompt file (below `HOME`) | `.claude/CLAUDE.md` | `.config/opencode/AGENTS.md` | `.vibe/AGENTS.md` |
| Other files | `.claude/settings.json` when `harness.claudeCode.settingsJson` is not empty | none | `.vibe/trusted_folders.toml`, which trusts `/data/repo` |
| Skill directories | global `.claude/skills`; repository `.claude/skills` | global `.config/opencode/skills`, further home directories `.claude/skills` and `.agents/skills`; repository `.opencode/skills`, `.claude/skills`, `.agents/skills` | global `.vibe/skills`, further home directory `.agents/skills`; repository `.vibe/skills`, `.agents/skills` |
| Session state directories (in `Assign.harness.acp.session_state_dirs` for a read-only workspace) | `.claude/projects` | `.local/share/opencode` | `.vibe/logs/session` |

The file list of `Assign.harness.acp.files` holds the system prompt (when the persona has one) and
the other files of the table. The runtime writes them below `/data/home` and knows no harness
specific path.

`OPENCODE_CONFIG_CONTENT` is one JSON document per run. It ranks above OpenCode's global and
project configuration, so a repository's `opencode.json` cannot redirect the model:

| Part | Value |
|---|---|
| `provider.df` | package by the wire API of the model and the kind of the provider: `@ai-sdk/mistral` for a provider of kind `mistral` on Chat Completions, otherwise `@ai-sdk/openai-compatible` for Chat Completions, `@ai-sdk/openai` for Responses, `@ai-sdk/anthropic` for Messages; `options.baseURL` `<gateway>/inference/v1`, `options.apiKey` `df-placeholder` |
| `provider.df.models` | the persona's model; `limit.context` and `limit.output` only when the model has limits |
| `model`, `small_model` | `df/<model>` |
| `enabled_providers` | `["df"]` |
| `autoupdate` | `false` |
| `policies` | denies `plugin.use`: plugins are neither installed nor loaded |
| `permission` | `question` and `websearch` denied: they are not offered to the model (questions go through the factory tool `ask_question`) |

`.vibe/config.toml` is one TOML document per run, written below `HOME` before Vibe starts. It
defines the provider `df` at the inference endpoint, a provider named `mistral` that replaces
Vibe's built-in one, and the persona's model as the only and active model, and turns every
network feature off:

| Part | Value |
|---|---|
| `active_model` | the persona's model ID |
| `default_approval_policy` | `auto-approve` |
| `enable_telemetry`, `enable_model_catalog`, `enable_builtin_models`, `enable_update_checks`, `enable_connectors`, `enable_pr_monitoring`, `enable_otel` | `false` |
| `vibe_base_url` | `<gateway>/inference` (without `/v1`): Vibe's first-party requests (the managed-config fetch of a `mistral` backend) go to the gateway, which answers 404 and Vibe carries on |
| `session_logging.generate_titles` | `false` |
| `providers.df` | `api_base` `<gateway>/inference/v1`, `api_key_env_var` `MISTRAL_API_KEY`, `api_style` by the wire API of the model (`openai`, `openai-responses`, `anthropic`), `backend` by the kind of the run's model provider: `mistral` for kind `mistral` (Mistral's dialect), otherwise `generic` |
| `providers.mistral` | replaces Vibe's built-in provider of that name (Vibe merges its default providers into the effective config by name): same `api_base`, `api_key_env_var` and `api_style` as `df`, `backend` `generic` — so Vibe's default provider never points at `api.mistral.ai` |
| `models` | one entry: the persona's model on provider `df` |

Web search is not offered: in Vibe 3.2 it is a built-in connector, removed by
`enable_connectors = false`. The document does not list it in `disabled_tools`, where Vibe warns
that the name matches no tool.

Because `.vibe/trusted_folders.toml` trusts `/data/repo`, Vibe also reads the repository's
`.vibe/config.toml` and lets it override the generated settings key by key, including the model;
the gateway and the egress policy still apply to every request.

The three files are checked for changes by the first connection that arrives at least 10 s after
the last check; changed material applies to new connections without a restart, and material that
does not parse is ignored (logged) until fixed. At most 256 TLS handshakes run at the same time.

## Run lifecycle

```mermaid
stateDiagram-v2
    [*] --> pending: task queued, no active run
    pending --> provisioning: volume ensured
    pending --> failed: provisioning_failed
    pending --> failed: connect_timeout
    provisioning --> connecting: provider Started (pod IP)
    provisioning --> failed: provisioning_failed
    provisioning --> failed: connect_timeout
    provisioning --> failed: sandbox_lost
    connecting --> preparing: Hello
    connecting --> failed: connect_timeout
    connecting --> failed: sandbox_lost
    preparing --> running: PhaseChanged RUNNING
    running --> awaiting_input: PhaseChanged AWAITING_INPUT (turn ended)
    awaiting_input --> running: PhaseChanged RUNNING (follow-up prompt)
    awaiting_input --> finalizing: idle deadline (Release) or mark done (Cancel)
    awaiting_input --> failed: sandbox_lost
    running --> awaiting_job: PhaseChanged AWAITING_JOB (turn ended, job pending)
    awaiting_job --> running: PhaseChanged RUNNING (prompt, also job.ended)
    awaiting_job --> failed: sandbox_lost
    preparing --> finalizing: wall-clock budget (Cancel)
    running --> finalizing: wall-clock budget (Cancel)
    awaiting_input --> finalizing: wall-clock budget (Cancel)
    awaiting_job --> finalizing: wall-clock budget (Cancel)
    finalizing --> finalizing: mark done (Cancel after the idle Release)
    finalizing --> succeeded: RunReport completed / end_turn / limit_reached / rate_limited
    finalizing --> cancelled: RunReport cancelled
    finalizing --> failed: RunReport failed
    finalizing --> failed: sandbox_lost
    preparing --> failed: sandbox_lost
    running --> failed: sandbox_lost, hard stop
    preparing --> finalizing: human stop / PR merge (Cancel)
    running --> finalizing: human stop / PR merge (Cancel)
    awaiting_input --> finalizing: human stop / PR merge (Cancel)
    awaiting_job --> finalizing: human stop / PR merge (Cancel)
    pending --> cancelled: human stop / PR merge
    provisioning --> cancelled: human stop / PR merge
    connecting --> cancelled: human stop / PR merge
    finalizing --> cancelled: stop timeout (120 s)
```

On startup the control plane ends every run in `connecting` or a later non-terminal state with
`sandbox_lost` if its sandbox pod no longer exists.

A `RunReport` is accepted in any non-terminal state. `Cancel` is sent by the replica holding the
stream at connect + `maxWallClock` + `cancelGrace` (and at the handshake if that moment has passed).
The scheduler tears the sandbox down at connect + `maxWallClock` + 2 x `cancelGrace`. Prompts and
`Cancel` are not sent once the run has ended; the prompt stays queued for the next run.

| Run outcome | Run state | Task status |
|-------------|-----------|-------------|
| `completed` | `succeeded` | `in_review` (`completed`, done, for a subtask without a pull request: it has none to wait for) |
| `end_turn` | `succeeded` | `waiting` |
| `limit_reached` | `succeeded` | `limit_reached` |
| `cancelled` | `cancelled` | `waiting` (`cancelled` if a board member or the agent of the parent task cancelled the task) |
| `blocked` | `blocked` | `waiting` |
| `rate_limited` | `succeeded` | `rate_limited` with a resume time (the retry time, or one hour ahead) |
| `failed` | `failed` | `failed` |
| `provisioning_failed`, `connect_timeout`, `sandbox_lost` | `failed` | `queued` with a resume time and the resume count + 1, until `runs.maxAutoResumes`, then `failed` |
| `provisioning_failed` with detail `capacity` (quota exceeded) | `failed` | `queued` after `scheduling.resumeBackoffSeconds` (2 minutes by default), resume count unchanged |

If prompts are still undelivered when a run ends with an outcome other than `failed`-class or
`rate_limited`, the task becomes `queued` and the next run starts with them. A task a board member
marked done, or whose pull request was merged (`completed`), keeps its status when its run ends,
unless prompts are undelivered.

### Run transitions

Every change of `runs.state` goes through one function of `df-core`
(`run_transition::run_transition`, ADR-0061); `df_db::apply_run_event` locks the run row, applies
the result and runs its effects (publish `run_changed`, sandbox lifecycle events, the task events
of a turn or of the run end) in the caller's transaction. An event that changes nothing, such as a
repeated connect, writes and publishes nothing. Stopping a run that already ended is rejected.

The events and what raises them:

| Event | Raised by |
|-------|-----------|
| provisioning started, sandbox started | the scheduler, the sandbox provider |
| connected | the runtime's first `Hello` |
| turn started, turn ended | the runtime's phases `RUNNING` and `AWAITING_INPUT` |
| finalize (`idle`, `budget`, `done`) | the idle timer, the budget timer, a board member marking the task done |
| stop requested | a board member stopping the run or cancelling the task, the parent's agent cancelling it with `cancel_subtask`, the merge of the pull request |
| ended | the `RunReport`, a lost or failed sandbox |
| overdue | the scheduler's timeout enforcement; it ends the run only if the run is still overdue when its row is locked |

The runtime phases `PREPARING` and `FINALIZING` change nothing; the control plane moves a run to
`preparing` on `Hello` and to `finalizing` itself.

`runs.finalize_reason` is written when a run becomes `finalizing`. The command a session sends
follows from it alone, once per stream, also after a reconnect or on another replica:

| `finalize_reason` | Set by | Command |
|-------------------|--------|---------|
| `idle` | the idle deadline (`runs.keepAliveSeconds`, `runs.chatKeepAliveSeconds` for a chat) | `Release` |
| `budget` | the wall-clock budget (`runs.maxWallClockSeconds` + `runs.cancelGraceSeconds`) | `Cancel` ("wall-clock budget exceeded") |
| `stop` | a board member's stop, cancelling the task (also by the parent's agent), or the merge of the pull request | `Cancel` ("run stopped") |
| `done` | a board member marking the task done | `Cancel` ("task marked done") |

A reason can change while the run is `finalizing`, and a session that already sent the command of
the old reason sends the new one once:

- the budget takes over a run that is `finalizing` for `idle`: `Cancel` after the `Release`;
- a board member marking the task done takes over a run that is `finalizing` for `idle`: `Cancel`
  ("task marked done") after the `Release`;
- a stop that cancels the task takes over a run that is `finalizing` for `idle` or `budget`:
  `Cancel` ("run stopped"), after the `Release` or the budget `Cancel`;
- a run that is `finalizing` for `stop`, `done` or `budget` keeps its reason, except for the stop
  above; the budget and a done task never replace each other.

A session that connects after the budget deadline sends the budget `Cancel`, never an idle
`Release`.

### Task transitions and delegation

Every change of `tasks.status` goes through one function of `df-core`
(`task_transition::transition`, ADR-0055); `df_db::apply_task_event` loads the task, applies the
result and runs its effects in the caller's transaction. Besides the table above:

- A run that ends with `completed` records `tasks.first_completed_at` (once), releases the tasks
  that depend on it and wakes the parent. A task marked done records `first_done_at`, releases and
  wakes the same way; a task that ends `failed` or is cancelled by a board member wakes its parent;
  a cancel by the parent's own `cancel_subtask` does not.
- A dependent leaves `awaiting_dependencies` for `queued` when all its dependencies are satisfied
  (`completion`: `first_completed_at` or `first_done_at` is set; `done`: `first_done_at` is set).
  It leaves the status once.
- The message to the parent has the author `system` with reason `task.child_ended` and goes through
  the same rules as any message. No message is queued on a parent that is `completed`, `cancelled`
  or `failed`.
- A child that stalls — its turn ends without a Completion and nothing else will continue it —
  queues a message on its parent in the same transaction, authored by `system` with reason
  `task.child_stalled`, for the first two stalls in a row; from the third on none is queued, and
  none on a parent that is `completed`, `cancelled`, `failed` or an archived chat. What counts as a
  stall and what the message contains: [Delegation](../../using/delegation.md#the-parent-hears-of-a-stalled-child).
- Cross-task effects lock only the other task's row, never its run rows.

The factory tools `create_task`, `list_personas`, `send_message` and `cancel_subtask` are described in
[Delegate work between agents](../../using/delegation.md). `create_task` stores the title with
source `agent`; a retried call (same `call_id`) returns the stored key and creates one task.

### Human stop and cancel

A board member stops the active run (`POST /tasks/{key}/stop`) or cancels the task (`POST /tasks/{key}/cancel`, which stops the run too). Both set `runs.stop_requested_at`.

- A connected run in `preparing`, `running`, `awaiting_input` or `awaiting_job` moves to `finalizing`; the session holding the stream sends `Cancel`, the runtime reports `cancelled` and the task becomes `waiting`. A run that is already `finalizing` is not marked by a stop (cancelling the task still marks it).
- A run without a connection (`pending`, `provisioning`, `connecting`) is ended `cancelled` by the scheduler on the next notification or tick and its sandbox is torn down. The task volume is kept. If the sandbox connects first, the run moves to `finalizing` (reason `stop`) and the session sends `Cancel` as for a connected run.
- A stopped run that has not ended 120 s after the stop is torn down and ends `cancelled` with detail `stop-timeout` (volume kept).
- Task status `cancelled` is kept when the run ends. A message reopens the task (`queued`); the next run starts after the stopped run ended.
- Only messages queued after the stop requeue the task at run end; older undelivered messages leave it `waiting`. Cancelling discards the undelivered messages and closes the pending requests (`task-cancelled`).
- No pull request is opened or marked ready for a `cancelled` task; an existing one is left as it is.

### Idle run (keep-alive)

After a normal turn end the runtime reports `AWAITING_INPUT`: the run becomes `awaiting_input`
and the task `waiting` (it stays `running` while a message is undelivered). The replica holding
the stream sends `Release` at the last persisted `TurnEnded` + `runs.keepAliveSeconds`
(`runs.chatKeepAliveSeconds` for a chat); a replica that takes over, or a run that reconnects after
the deadline, computes the same deadline. Before it sends `Release` the control plane moves the run
to `finalizing` with reason `idle`, and a session that connects later sends the command of the
stored reason ([Run transitions](#run-transitions)); no prompt is sent to a `finalizing` run, a
message queued meanwhile makes the task `queued` and the run end starts the next run. A message for
an `awaiting_input` run sets the task `running`, starts no run and is forwarded at once.

While a job is pending after a turn, the runtime reports `AWAITING_JOB` instead: the run becomes
`awaiting_job`, the task stays `running` and no `Release` is sent. A message is forwarded at once
and starts the next turn.

## Protocol behavior

- Identity: the client certificate must carry the URI SAN
  `spiffe://dark-factory/ns/<ns>/pod/<name>/<uid>`; `SandboxProvider::resolve_identity` maps SAN and
  peer IP to a run. Terminal runs are rejected with `UNAUTHENTICATED`.
- Handshake: `Hello` first (else `FAILED_PRECONDITION`), then `HelloAck`, `Assign`, then the prompts: undelivered prompts that are already forwarded
  (`task_messages.forwarded_at` set) are sent again, held-back ones are claimed (marked forwarded)
  and sent only while no turn is open (no persisted `TurnStarted` without a later `TurnEnded`).
  After a persisted `TurnEnded` the held-back prompts are sent. See "Queued messages reach the
  runtime between turns" in [`contract/README.md`](https://github.com/prskr/dark-factory/blob/main/contract/README.md).
- `Assign` carries the harness environment: the gateway's inference endpoint (`https://<gateway
  host>:<git port>/inference`) as base URL, the placeholder key `df-placeholder` and the instance
  CA path in the harness's variables (Claude Code also gets `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`), from the first wire API of the harness that the persona's
  model provider offers. No model credential is sent to a sandbox.
- Read-only workspaces: `tasks.read_only_workspace` (true for every chat and every read-only
  subtask, enforced by check constraints) decides `Workspace.read_only`, the empty task and WIP
  branches and the data volume. For such a run `AcpHarness.session_state_dirs` lists the
  directories of the harness profile (`.claude/projects`, `.local/share/opencode`; empty for a
  writable workspace) and `Continuation.session_state` carries the stored archive with its
  `harness_session_id`, unless a
  run of the task earlier than the assigned run and newer than the one that reported the archive has
  a persisted `turn_started` event (it was lost after its first turn, its turns are not in the
  archive). Then, and without a stored state, `harness_session_id` is empty: the fallback to an
  earlier id or to `tasks.harness_session_id` does not apply to these runs. The
  `Assign` is the same for every connect of the run. `RunReport.session_state` is applied only for
  such a run: unset keeps the stored row, an empty archive or one above 8 MiB deletes it (a warning
  for the latter), otherwise it replaces the row of the task (`task_session_states`, keyed by task
  id, deleted with the task). The control plane never decodes the archive. The agent channel
  accepts messages of up to 16 MiB in both directions; the runtime's client sets the same limit for
  what it receives.
- Commit signing: `Assign.workspace.signing_public_key` is the persona's current public key
  (OpenSSH format; empty if the persona has none, which cannot happen for a provisioned run: the
  scheduler creates the key before it creates the sandbox). A `SignRequest` (`AgentMessage.seq` 0,
  not persisted, not acknowledged, not part of the sequence) is answered with a `SignResponse` of the
  same `request_id`: the armored SSH signature (namespace `git`) or the reason it was refused. The
  service (`signing.rs`) checks in order that the run has not ended, that the payload is at most
  1 MiB, that it parses as a Git commit (a tag, other objects and a commit with a repeated `author`
  or `committer` header are refused) and that author and committer name and email equal the run's
  persona identity. It signs with SHA-512 through the `Signer` trait (`SecretSigner` reads the
  persona's Secret on every request). If the public key of the Secret differs from the one in the
  database, the service takes over the Secret's key first (audit entry
  `persona.signing_key.reconcile`, `egress_policy` published) and refuses with "key out of sync"
  only when that fails. Every signature writes the audit entry `commit.sign` (persona, run, task,
  key fingerprint, tree id), every refusal `commit.sign_refused` with the reason.
- Timeouts: `enforce_timeouts` ends every overdue run it can; a run that fails to end (or whose
  row cannot be read) is logged and does not stop the others.
- Ordering and delivery: messages are persisted in batches of up to 50 per transaction, duplicates
  (`seq` <= `runs.last_persisted_seq`, blobs included) are dropped, a gap closes the stream with
  `DATA_LOSS`, and the cumulative `ack` is sent after commit. Effects of the messages before a gap
  (teardown, pull request) still run. A message with an unknown body keeps its sequence number and is
  ignored.
- `ContextUsage` (`used`, `size` in tokens, how much of the harness's context window is in use)
  replaces the run's stored value (`runs.context_used`, `runs.context_size`) in the batch
  transaction and publishes `TaskChanged` (not `RunChanged`) only when the value changed. A `size`
  of 0 is ignored. The value stays after the run ends. It is a display value and never counts as model usage.
- Tool calls and credential requests that arrive after the run ended (for example after a hard
  stop) are refused: an error result and `DeniedReason`, nothing is executed or granted.
- The session does not call the forge. A task-branch `PushReport` ahead of base (task without a
  pull request) and a `RunReport` enqueue a `pr.sync` outbox job in the batch transaction (payload:
  `task_id`, `run_id`, `open`, `ready`); a rejected non-fast-forward push sets `diverged` in the same
  transaction. A run end enqueues `open` if `WorkspaceState.task_branch_pushed`, and `ready` (the
  completion time) if the outcome is `completed`; a run that did neither, or a `cancelled` task,
  enqueues nothing. **Mark done** enqueues `ready` without `run_id`.
- The `pr.sync` handler, on every attempt: skips a missing or `cancelled` task; opens (or finds) the
  draft pull request under the per-task advisory lock `task-pr:<id>` and continues with the one
  recorded on the task; marks it ready unless a message was queued after the `ready` time (checked
  under the same lock, which `pr.mark_draft` takes too); writes `pr-ready:<n>` to the run's
  transcript once; posts `runs.completion_summary` of the job's run if non-empty. A ready-only job
  without a recorded pull request waits (retry) while an unfinished `open` job of the task exists.
  Forge and database errors retry with backoff (`scheduling.forgeRetryBaseSeconds` base, 30 s by
  default, 10 min cap, given up after 1 h; lease 3 min); an invalid payload is given up. At most 8 jobs run at once, so at most 8 pooled connections
  wait for or hold the advisory lock.
- Shutdown (SIGTERM): the scheduler lets provisioning in flight finish (10 s); sessions stop reading,
  finish their in-flight tool calls and credential requests (up to 20 s, then they are aborted) and
  end their streams; the listeners get 30 s before they are aborted.
- A runtime failing before `Hello` is logged and answered with its gRPC status.
- Limits: 16 MiB per message (`RESOURCE_EXHAUSTED` above), HTTP/2 keepalive 30 s / 20 s, 10 s for
  the TLS handshake.
- Tool calls and credential requests run off the stream loop and are awaited (up to 60 s) when the
  stream ends. A tool call is claimed by `call_id` (`tool_calls` row) before it runs and executed at
  most once: a repeat gets the stored result, a call still running gets an error "in progress", and a
  claim without a result after 5 minutes is closed with an error and never executed. The forge is
  called without an open database transaction. Executed calls are audited as `tool_call.execute`.
- Git credentials are granted only when protocol, host and path equal the project's repository URL
  (a trailing `.git` is optional). Secret values are never logged or stored.

## Database changes

`20261216000001_read_only_subtasks.sql` drops `tasks_read_only_workspace_check` and adds three
checks: `tasks_chat_is_read_only` (every chat is read-only), `tasks_read_only_has_base_task` (a task
of kind `task` with a read-only workspace has a base task) and `tasks_read_only_holds_no_branch`
(a read-only workspace has an empty branch). Existing rows satisfy them; there is no down
migration.

`20261211000003_read_only_workspace.sql` adds `tasks.read_only_workspace` (true for every chat;
its check was replaced by `20261216000001_read_only_subtasks.sql`), marks the volumes of existing
chats as deleted (`volume_deleted_at` set, `volume_provisioned_at` cleared) and creates
`task_session_states` (`task_id` primary key referencing `tasks` with `ON DELETE CASCADE`, `run_id`,
`harness_session_id`, `data BYTEA`, `size_bytes`, `updated_at`).

`20261105000004_task_dependencies.sql` adds `tasks.parent_id`, turns `tasks.created_by` into a
JSONB principal (existing users become `human`, `NULL` becomes `system` with reason `migration`),
adds `tasks.first_completed_at` and `tasks.first_done_at` (filled from the status of existing
tasks), the table `task_dependencies (task_id, depends_on_task_id, kind)`, the status
`awaiting_dependencies` and `personas.description` (at most 500 characters).

`20261019000001_task_completion_summary.sql` adds `tasks.completion_summary` (unused since
`20261105000002_run_completion_summary.sql`) and `runs.connected_at` (first `Hello`; start of the
wall-clock budget). `20261105000002_run_completion_summary.sql` adds `runs.completion_summary`
(summary passed to `complete_task` by that run, posted on the pull request when the run completes;
values of `tasks.completion_summary` are not copied).
`20261105000003_task_message_queued_at_clock.sql` makes `task_messages.queued_at` default to
`clock_timestamp()` instead of the transaction start. The insert runs after the task row lock.
The `ready` time of a run end or **Mark done** and `runs.stop_requested_at` are read from the same
clock under that lock. Their order therefore matches the lock order, and "queued after the stop"
or "queued after the completion" is exact.
