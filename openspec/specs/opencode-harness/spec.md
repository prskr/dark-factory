# opencode-harness Specification

## Purpose
Running OpenCode (`opencode acp`) as an ACP harness: a configuration generated per run that points it at the inference endpoint, disabled network features and tools, and session state on the task volume.

## Requirements

### Requirement: Generated OpenCode configuration
For an `opencode` run the control plane SHALL pass one configuration document in `OPENCODE_CONFIG_CONTENT`: a single enabled provider `df` at `<inference endpoint>/v1` with the placeholder key, the persona's model as `model` and `small_model` with its limits when the model has them, and update checks off. The provider package SHALL follow the model's wire API and the provider kind.

#### Scenario: Chat Completions model with limits
- **WHEN** a run starts for an `opencode` persona with model `glm-5.3` (OpenAI Chat Completions, context 1000000, output 131072)
- **THEN** `OPENCODE_CONFIG_CONTENT` holds provider `df` with package `@ai-sdk/openai-compatible`, base URL `https://<gateway>/inference/v1`, API key `df-placeholder`, model `glm-5.3` with limit context 1000000 and output 131072, `model` and `small_model` `df/glm-5.3` and `enabled_providers: ["df"]`

#### Scenario: Package per wire API
- **WHEN** the persona's model uses OpenAI Responses, or Anthropic Messages
- **THEN** the provider package is `@ai-sdk/openai`, or `@ai-sdk/anthropic`

#### Scenario: Mistral provider
- **WHEN** a run starts for an `opencode` persona with model `mistral-large-4` of a provider of kind `mistral`
- **THEN** provider `df` has package `@ai-sdk/mistral` (bundled in the OpenCode binary, nothing is installed at run time) with base URL `https://<gateway>/inference/v1`, and a multi-step tool turn against a provider that rejects unknown message fields like Mistral (422 `extra_forbidden`) completes

#### Scenario: Model without limits
- **WHEN** the persona's model has no context window
- **THEN** the model entry has no `limit`

#### Scenario: Repository configuration cannot redirect the model
- **WHEN** the repository's `opencode.json` defines another provider, sets `model` and `small_model` to it, allows it and allows `question` and `websearch`
- **THEN** the resolved configuration lists the generated document last, its `model` and title model are the persona's model, its `provider.use` and `plugin.use` policies and its `question` and `websearch` denies come after the repository's and override them, and model requests go only to the inference endpoint

#### Scenario: Provider defined in the repository
- **WHEN** the repository's `opencode.json` defines a provider whose host the egress policy does not allow
- **THEN** OpenCode contacts that host at start, the egress log shows it denied, and the run fails at harness start; repository customization otherwise stays enabled

### Requirement: No network access beside the inference endpoint
An `opencode` run SHALL get `OPENCODE_DISABLE_MODELS_FETCH=1`, `OPENCODE_DISABLE_AUTOUPDATE=1` and `NODE_EXTRA_CA_CERTS` set to the instance CA. With an empty prompt history and no tool calls, OpenCode SHALL contact no host other than the inference endpoint, unless the repository's configuration defines providers (scenario "Provider defined in the repository").

#### Scenario: Start without egress
- **WHEN** an `opencode` run starts and answers a prompt without tool calls
- **THEN** the only host it resolves or connects to is the gateway

#### Scenario: Gateway certificate
- **WHEN** OpenCode calls the inference endpoint
- **THEN** it trusts the gateway's certificate through the instance CA

### Requirement: Plugins denied
The generated configuration SHALL deny the use of OpenCode plugins, so plugins listed in the repository's or a global OpenCode configuration are neither installed nor loaded.

#### Scenario: Plugin in the repository
- **WHEN** the repository's `opencode.json` lists a plugin
- **THEN** the session starts, no package registry is contacted and the plugin is not loaded

### Requirement: Tools without a counterpart denied
The generated configuration SHALL deny OpenCode's `question` and `websearch` tools, so they are not offered to the model. Questions to humans go through the factory tool `ask_question`.

#### Scenario: Tool list
- **WHEN** OpenCode sends a model request in an `opencode` run
- **THEN** its tool list contains neither `question` nor `websearch`, and the factory tools are available through the factory MCP server

### Requirement: Repository instructions kept
OpenCode's project configuration SHALL stay enabled, so the repository's `AGENTS.md` reaches the model together with the persona's system prompt.

#### Scenario: Both instructions
- **WHEN** the repository has an `AGENTS.md` and the persona has a system prompt
- **THEN** OpenCode's model request contains both

### Requirement: Session state on the task volume
OpenCode's session state SHALL live below `HOME`, in `.local/share/opencode`. For a task with a writable workspace it is on the task volume; for a task with a read-only workspace it is carried to the next run as the task's session state. In both cases the next run resumes the session with `session/load`.

#### Scenario: Resume after a run
- **WHEN** run 1 of an `opencode` task ended and run 2 starts with run 1's harness session id
- **THEN** `session/load` succeeds and replays run 1's conversation

#### Scenario: Resume a read-only workspace in a new pod
- **WHEN** run 1 of an `opencode` chat ended and run 2 starts in a new pod with run 1's session state and harness session id
- **THEN** `.local/share/opencode` is restored before OpenCode starts and `session/load` replays run 1's conversation

### Requirement: OpenCode skill directories
An `opencode` run SHALL get OpenCode's own global skill directory (`.config/opencode/skills`) as `skills_dir`, the other global skill directories OpenCode reads (`.claude/skills`, `.agents/skills`) as `other_home_skill_dirs`, and every workspace directory it reads project skills from (`.opencode/skills`, `.claude/skills`, `.agents/skills`) as `repository_skill_dirs`. The paths are those observed with OpenCode 2.4.6 (spike 1.2 of `iter4-skills`).

#### Scenario: OpenCode lists the factory skills
- **WHEN** an `opencode` run starts with skills `dark-factory-basics` and `release-notes`
- **THEN** both are written below `/data/home/.config/opencode/skills` and OpenCode's skill tool lists both

#### Scenario: Claude-compatible repository skill
- **WHEN** an `opencode` run gets `release-notes` and the repository contains `.claude/skills/release-notes/SKILL.md`
- **THEN** a `skills.repository_skill_shadowed` notice (level `WARNING`) names `.claude/skills/release-notes`, and OpenCode loads the factory skill because the global `.config/opencode/skills` comes after a repository `.claude/skills` and `.agents/skills` in its order

#### Scenario: OpenCode-specific repository skill
- **WHEN** an `opencode` run gets `release-notes` and the repository contains `.opencode/skills/release-notes/SKILL.md`
- **THEN** a `skills.repository_skill_shadowed` notice (level `WARNING`) names `.opencode/skills/release-notes`, and OpenCode loads the repository skill because a repository `.opencode/skills` comes after the global directory in its order
