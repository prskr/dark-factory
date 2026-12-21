# mistral-vibe-harness Specification

## Purpose

Running Mistral Vibe (`vibe-acp`) as an ACP harness: a configuration file rendered per run that points it at the inference endpoint, network features and tools without a gateway route turned off, a trusted workspace, and session state below `HOME`.

## Requirements

### Requirement: Generated Vibe configuration
For a `mistral-vibe` run the control plane SHALL pass `.vibe/config.toml` as a harness file. It SHALL define the provider `df` at `<inference endpoint>/v1` whose key is read from `MISTRAL_API_KEY`, its API style following the model's wire API, the persona's model as the only model and the active model, and `default_approval_policy = "auto-approve"`. The run SHALL get `MISTRAL_API_KEY` set to the placeholder key.

#### Scenario: Chat Completions model
- **WHEN** a run starts for a `mistral-vibe` persona with model `mistral-large-4` (OpenAI Chat Completions)
- **THEN** `Assign` carries `.vibe/config.toml` with provider `df`, `api_base` `https://<gateway>/inference/v1`, `api_key_env_var` `MISTRAL_API_KEY`, API style `openai`, model `mistral-large-4` as `active_model`, and the env holds `MISTRAL_API_KEY=df-placeholder`

#### Scenario: API style per wire API
- **WHEN** the persona's model uses OpenAI Responses, or Anthropic Messages
- **THEN** the provider's API style is `openai-responses`, or `anthropic`

#### Scenario: Tool calls without a permission round trip
- **WHEN** Vibe runs a shell command in a `mistral-vibe` run
- **THEN** it runs without waiting for a `session/request_permission` answer, because the approval policy is `auto-approve`

### Requirement: Vibe backend follows the provider kind
In the generated configuration, provider `df` SHALL have `backend = "mistral"` when the persona's provider has kind `mistral`, otherwise `backend = "generic"`. Every generated configuration SHALL set `vibe_base_url` to the inference endpoint.

#### Scenario: Base URL for first-party requests
- **WHEN** a run starts for a `mistral-vibe` persona
- **THEN** `.vibe/config.toml` sets `vibe_base_url` to `https://<gateway>/inference`

#### Scenario: Backend per provider kind
- **WHEN** the persona's provider has kind `mistral`, or kind `generic`
- **THEN** provider `df` has `backend = "mistral"`, or `backend = "generic"`

#### Scenario: Tool call follow-up to a Mistral provider
- **WHEN** a `mistral-vibe` run on a provider of kind `mistral` gets a model answer with reasoning and a tool call, runs the tool and sends the follow-up request
- **THEN** the follow-up request's assistant message carries no `reasoning_content` field, and a provider that rejects unknown message fields like Mistral (422 `extra_forbidden`) accepts it

### Requirement: Built-in provider replaced
The generated configuration SHALL define a provider named `mistral` with `backend = "generic"` at the inference endpoint, replacing Vibe's built-in provider of that name (Vibe merges its default providers into the effective config by name), so Vibe's default provider does not point at `api.mistral.ai`. First-party requests of a `mistral` backend SHALL go to the inference endpoint: the managed-config fetch through `vibe_base_url`, the model card through the provider's `api_base`.

#### Scenario: Built-in provider overridden
- **WHEN** a run starts for a `mistral-vibe` persona
- **THEN** `Assign` carries `.vibe/config.toml` with a provider named `mistral` at `https://<gateway>/inference/v1` with `backend = "generic"`, replacing Vibe's built-in provider

### Requirement: Vibe network features off
A `mistral-vibe` run SHALL get `VIBE_DISABLE_EXTERNAL_MONITORING=1`, `DF_HARNESS_CA_FILE` set to the instance CA and no `SSL_CERT_FILE`, and a configuration with telemetry, the model catalogue, built-in models, update checks, connectors, PR monitoring, OpenTelemetry export and session title generation turned off. With no tool calls, Vibe SHALL contact no host other than the inference endpoint.

#### Scenario: Start without egress
- **WHEN** a `mistral-vibe` run starts and answers a prompt without tool calls
- **THEN** the only host it resolves or connects to is the gateway, and the model request is the only request to the inference endpoint (no title request); on a provider of kind `mistral`, Vibe's managed-config request to `<inference endpoint>/api/v1/code/managed-config` and its model-card request to `<inference endpoint>/v1/models/<model>` are the only other requests; the gateway answers both with 404 and the run continues after them

#### Scenario: Session start without a model catalogue
- **WHEN** a `mistral-vibe` run starts in a sandbox where only the gateway is reachable
- **THEN** `session/new` answers without any request or DNS lookup for the model catalogue or connectors

#### Scenario: Gateway certificate
- **WHEN** Vibe calls the inference endpoint, from its main process and from its background worker
- **THEN** it trusts the gateway's certificate through the instance CA in `DF_HARNESS_CA_FILE`

#### Scenario: Tools keep their CA store
- **WHEN** Vibe runs a `bash` tool call in a project image whose system store holds a CA other than the instance CA, and the tool makes an HTTPS request with the project image's Python `urllib` to a host with a certificate of that CA
- **THEN** the request succeeds, while the same request fails when `SSL_CERT_FILE` is set to the instance CA together with `SSL_CERT_DIR` pointed away (on a hashed store `SSL_CERT_FILE` alone leaves the default CA directory in effect, spike task 1.5)

### Requirement: Instance CA hook fails loudly
When `DF_HARNESS_CA_FILE` is set but the file is missing or unreadable, or `truststore` cannot be loaded, the harness image's interpreter SHALL stop at start with a message that names the variable and the path, and a non-zero exit code. Without the variable it SHALL start normally.

#### Scenario: Unreadable CA file
- **WHEN** `vibe-acp` starts with `DF_HARNESS_CA_FILE=/run/factory/ca/missing.crt`
- **THEN** it exits non-zero before ACP `initialize`, and stderr names `DF_HARNESS_CA_FILE` and `/run/factory/ca/missing.crt`

### Requirement: Web search not offered
Vibe's web search SHALL NOT be offered to the model: in Vibe 3.2 it is a built-in connector, removed by `enable_connectors = false`, so the generated configuration does not list it in `disabled_tools` (where Vibe warns that the name matches no tool). Vibe's `web_fetch` tool SHALL stay available and go through the egress proxy.

#### Scenario: Tool list
- **WHEN** Vibe sends a model request in a `mistral-vibe` run
- **THEN** its tool list contains no `web_search`, and the factory tools are available through the factory MCP server

### Requirement: Workspace trusted
The control plane SHALL pass `.vibe/trusted_folders.toml` as a harness file that trusts `/data/repo`, so Vibe reads the repository's `AGENTS.md` and its `.vibe/` configuration without asking. A setting in the repository's `.vibe/config.toml` overrides the same generated setting, including the provider and the active model.

#### Scenario: Both instructions
- **WHEN** the repository has an `AGENTS.md` and the persona has a system prompt
- **THEN** Vibe's model request contains both

#### Scenario: Repository configuration overrides the model
- **WHEN** the repository's `.vibe/config.toml` defines a model on provider `df` and sets it as `active_model`
- **THEN** Vibe sends its model requests to the inference endpoint with the repository's model, and every other generated setting stays in effect

### Requirement: Vibe skill directories
A `mistral-vibe` run SHALL get `.vibe/skills` as `skills_dir`, `.agents/skills` as `other_home_skill_dirs`, and `.vibe/skills` and `.agents/skills` as `repository_skill_dirs`.

#### Scenario: Vibe lists the factory skills
- **WHEN** a `mistral-vibe` run starts with skills `dark-factory-basics` and `release-notes`
- **THEN** both are written below `/data/home/.vibe/skills` and Vibe offers both to the model

#### Scenario: Repository skill with the same name
- **WHEN** a `mistral-vibe` run gets `release-notes` and the repository contains `.vibe/skills/release-notes/SKILL.md`
- **THEN** a `skills.repository_skill_shadowed` notice (level `WARNING`) names `.vibe/skills/release-notes`

### Requirement: Vibe session state
Vibe's session state SHALL live below `HOME` in `.vibe/logs/session`, declared as the profile's session state directory, so the next run resumes the session with `session/load`, on the task volume or restored for a read-only workspace.

#### Scenario: Resume after a run
- **WHEN** run 1 of a `mistral-vibe` task ended and run 2 starts with run 1's harness session id
- **THEN** `session/load` succeeds and replays run 1's conversation

#### Scenario: Resume a read-only workspace in a new pod
- **WHEN** run 1 of a `mistral-vibe` chat ended and run 2 starts in a new pod with run 1's session state and harness session id
- **THEN** `.vibe/logs/session` is restored before Vibe starts and `session/load` replays run 1's conversation

### Requirement: Vibe re-executes from the harness image
Vibe's background worker and PTY helper SHALL start from the interpreter in the harness image. The `mistral-vibe` profile SHALL add no `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH` to the environment of the harness or of the tools it runs.

#### Scenario: Shell tool in a run
- **WHEN** Vibe runs a `bash` tool call in a `mistral-vibe` run on a Debian and on an Alpine project image that set none of these variables
- **THEN** the command completes with its output, and its environment has no `LD_LIBRARY_PATH`, `PYTHONHOME` or `PYTHONPATH`

### Requirement: User site-packages ignored
The harness image's interpreter SHALL NOT read the user site-packages below `HOME` (`.local/lib/python3.13/site-packages`), in its main process and in every process it re-executes, so packages and `sitecustomize.py` files that the agent's tools install there cannot shadow the image's packages or its CA hook.

#### Scenario: Packages installed by a tool
- **WHEN** `/data/home/.local/lib/python3.13/site-packages` holds a `sitecustomize.py` that writes a marker file and a package `httpx` that raises on import, and a `mistral-vibe` run starts and runs a `bash` tool call
- **THEN** the run completes its model requests, and no marker file exists
