---
title: Run a persona with Mistral Vibe
linkTitle: Mistral Vibe
weight: 3
---

[Mistral Vibe](https://mistral.ai) (`vibe-acp`, PyPI `mistral-vibe`) is the third harness next to
Claude Code and OpenCode. It speaks ACP and works with any [model provider](model-providers.md)
that serves a model over OpenAI Chat Completions, OpenAI Responses or Anthropic Messages. Like
every harness it reaches its model only through the gateway's
[inference endpoint](../security/inference-endpoint.md) with a placeholder key. Vibe is a Python
program, so its harness image brings its own Python and C runtime and runs in any project image,
glibc or musl, on amd64 and arm64.

## Create the provider and the persona

Mistral has two key types, and both are `bearer` credentials at `https://api.mistral.ai`:

- a **Studio key**, an API key from the Mistral console;
- a **Vibe CLI key** from chat.mistral.ai (Code › Extensions), the key of a Mistral coding plan.

1. Create the credential reference for the key ([Credentials](setup.md#credential-references)).
2. **Settings → Model providers → New model provider**, preset *Mistral*. It prefills Chat
   Completions at `https://api.mistral.ai`, scheme `bearer`, kind `mistral`, and the models
   `mistral-5-flash`, `mistral-5-nano`, `mistral-large-4`, `zai-glm-5`, `zai-glm-5-3-flash`,
   `zai-glm-5-3` and `deepseek-v4-1-flash-1017`, each with its context window and max output
   tokens (the table in [Model providers](model-providers.md#presets) lists them). Check the
   models on the **Models** tab and add the ones you need. A provider you created by hand needs
   **Kind** set to *Mistral* — with kind `generic` a run fails after the first tool call (see
   [Troubleshooting](#troubleshooting)).
3. **Settings → Personas → New persona**: harness `mistral-vibe` (shown as "Mistral Vibe"), the
   model provider, and a model of it, for example `mistral-large-4`. The provider list shows only
   providers that offer a wire API of Vibe, the model list only models served over one.
4. Create a task for the persona. The first run starts Vibe from the harness image
   (`harness.mistralVibe.image`).

A Vibe CLI key is for Vibe and belongs only to `mistral-vibe` personas; Dark Factory does not
enforce that (see [Terms](#terms)).

## What a run gets

The control plane generates Vibe's configuration for every run and writes it as the file
`.vibe/config.toml` below `HOME`, next to `.vibe/trusted_folders.toml`, which trusts `/data/repo`:

- One provider `df` at `<gateway>/inference/v1` whose key is read from `MISTRAL_API_KEY` (set to
  the placeholder `df-placeholder`), with the persona's model as the only and active model, and a
  second provider named `mistral` at the same endpoint that replaces Vibe's built-in provider of
  that name, so Vibe's default provider never points at `api.mistral.ai`. The backend of `df`
  follows the [kind](model-providers.md#provider-kind) of the run's model provider (`mistral` for
  kind `mistral`, otherwise `generic`), and `vibe_base_url` is the inference endpoint. On a
  provider of kind `mistral` Vibe makes two first-party requests at start — the managed-config
  fetch to `<gateway>/inference/api/v1/code/managed-config` and the model-card fetch to
  `<gateway>/inference/v1/models/<model>` — which the gateway answers with 404 and logs as
  warnings ([Logging](../observability/logging.md#gateway-inference-logs)); Vibe continues
  without them.
- `default_approval_policy = "auto-approve"`: a tool call runs without a permission round trip.
- Telemetry, the model catalogue, built-in models, update checks, connectors, PR monitoring,
  OpenTelemetry export and session title generation are off, and `VIBE_DISABLE_EXTERNAL_MONITORING=1`
  is set: with no tool calls Vibe contacts no host besides the gateway.
- Web search is off (a built-in connector, see [What is disabled](#what-is-disabled-and-why)).
- The persona's system prompt is `.vibe/AGENTS.md`. The repository's own `AGENTS.md` still applies:
  the workspace is trusted, so the model sees both.
- [Skills](skills.md) are written to `~/.vibe/skills` before Vibe starts. Vibe also reads
  `~/.agents/skills`; the runtime empties it on every run. A repository skill in `.vibe/skills` or
  `.agents/skills` with the name of one of the run's skills shows as a notice (level WARNING) in
  the transcript.
- The instance CA reaches Vibe through `DF_HARNESS_CA_FILE`, read only by the `sitecustomize.py` of
  the harness image's Python; `SSL_CERT_FILE` is not set, so the tools the agent runs keep their
  own CA store. The Python user site is off (the prefix's `pyvenv.cfg`): a package a tool installs
  into `~/.local` cannot shadow the harness's packages or its CA hook.

The reference table is in
[Agent channel configuration](../reference/agent-channel/configuration.md); the keys
`harness.mistralVibe.image`, `.adapterCommand` and `.env` of the instance configuration (chart
values `image.harness.mistralVibe.*`) change the image, command and environment.

## Repository configuration

Because `.vibe/trusted_folders.toml` trusts `/data/repo`, Vibe reads the repository's
`.vibe/config.toml` and lets it override the generated settings key by key — the model, a provider,
tools. This is accepted:

- The sandbox holds no credential: a redirected provider gets no real key, whichever variable it
  names, and every request still goes through the gateway or the egress proxy.
- `VIBE_DISABLE_EXTERNAL_MONITORING=1` ranks above both files: a project file can turn telemetry
  off but not on.
- A redirect to a host the [egress policy](network-access.md) does not allow fails visibly in the
  run.

## What is disabled, and why

| Feature | State | Why |
| --- | --- | --- |
| `web_search` tool | off (connector) | In Vibe 3.2 web search is a built-in connector, off through `enable_connectors = false`; it would call the Mistral API directly with its own key, outside the gateway. |
| `web_fetch` tool | allowed | It goes through the egress proxy like every other outbound request: allow the host in [Network access](network-access.md). |
| Telemetry, model catalogue, update checks, connectors, PR monitoring, OTel, title generation | off | No host besides the gateway is contacted at start, and no title request is made. |
| Built-in `mistral` provider | replaced | Vibe merges its default providers into the effective config by name; the generated provider of that name points at the gateway with `backend = "generic"`, so Vibe's default provider never points at `api.mistral.ai`. |
| Permission requests | auto-approve | A blocking permission round trip would end the turn of a run; the runtime approves every permission request anyway. |

## Session resume

Vibe keeps its session state below `HOME` (`/data/home`), in `.vibe/logs/session`. The next run of
the task starts with the harness session id of the previous run and loads the session
(`session/load`), so Vibe continues with its conversation. If it cannot, the run starts a new
session and the control plane passes a summary of the earlier runs, as for Claude Code.

Where the files come from depends on the workspace:

- **Writable workspace** (a task): they are on the task volume, which survives between runs.
- **Read-only workspace** (a chat): there is no volume. The runtime packs `.vibe/logs/session`
  when the run ends, the control plane stores it with the chat, and the next run restores it before
  Vibe starts. The stored session is limited to 8 MiB compressed. See
  [Read-only workspaces](../architecture/agent-runs.md#read-only-workspaces).

## The harness image

The image `mistral-vibe-harness` is mounted read-only at `/opt/harness/mistral-vibe` and starts Vibe
with `/opt/harness/mistral-vibe/bin/vibe-acp`. It brings its own Python (python-build-standalone)
and a glibc runtime from pinned Debian packages, so it takes no library or language runtime from
the project image and runs in any of them, glibc or musl, on amd64 and arm64. There is no launcher,
and the profile adds no `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH`.

The image is about 126 MB gzipped per architecture (about 370–390 MB unpacked), more than the other
harness images. It is pulled once per node and tag.

## Terms

A personal Vibe CLI key (consumer terms) is for one person's own use. An instance shared by several
people needs a Team or commercial plan. Dark Factory does not resell access; each operator is
Mistral's customer. A Vibe key belongs only to `mistral-vibe` personas; nothing enforces it.
Requests through the gateway are charged like direct ones: a `mistral-vibe` run with a Vibe CLI key
counts against the Vibe allowance of the coding plan, a run with a Studio key against the API
(completion) budget.

## Known limitations

- The harness inherits the project image's environment. A project image should not set
  `PYTHONHOME`, and should keep `PYTHONPATH` free of packages that Vibe also uses: `PYTHONPATH`
  entries precede the harness image's own packages and can shadow or break them (a shadowing
  package that fails to import breaks every flow that imports it).

## Troubleshooting

| Symptom | Cause |
| --- | --- |
| The run fails right at the start and names the harness | `harness.mistralVibe.image` is blank and the project sets no adapter command. |
| The run fails before the first model request, naming `DF_HARNESS_CA_FILE` and a path | The instance CA file is missing or unreadable in the sandbox. |
| Model requests answer `502` | See [Model providers](model-providers.md#troubleshooting). |
| The run fails after the first tool call with `422` | The provider's [kind](model-providers.md#provider-kind) is `generic` against Mistral: the generic backend sends the earlier reasoning back as `reasoning_content`, which Mistral rejects. Edit the provider and set **Kind** to *Mistral*; the gateway log shows Mistral's `extra_forbidden` answer. |
