## ADDED Requirements

### Requirement: Provider kind
A model provider SHALL have a kind: `generic` (default) or `mistral`. The kind names the API dialect that clients speak to the provider on top of its wire APIs; harness configurations follow it (see `mistral-vibe-harness` and `opencode-harness`). A provider of kind `mistral` SHALL offer only OpenAI Chat Completions. The provider form and the provider settings page SHALL show the kind as a select. Changes SHALL be audited like the provider's other fields.

#### Scenario: Kind select
- **WHEN** a board member opens the new-provider form or a provider's settings page
- **THEN** it shows the select "Kind" with the options "Generic" and "Mistral" and the hint "The API dialect clients speak to this provider. Mistral offers only OpenAI Chat Completions."

#### Scenario: New provider defaults to generic
- **WHEN** a board member creates a provider without choosing a kind
- **THEN** the provider is stored with kind `generic`

#### Scenario: Mistral provider with another wire API
- **WHEN** a board member saves a provider of kind `mistral` that also offers OpenAI Responses
- **THEN** the form rejects it and shows below the wire APIs "A Mistral provider offers only OpenAI Chat Completions. Uncheck OpenAI Responses or choose kind Generic."

#### Scenario: Kind can be changed
- **WHEN** a board member changes an existing provider's kind from `generic` to `mistral`
- **THEN** the provider is stored with kind `mistral`, and runs started afterwards use the Mistral dialect

#### Scenario: Existing providers after the upgrade
- **WHEN** the migration runs on an instance with providers
- **THEN** every existing provider has kind `generic`

## MODIFIED Requirements

### Requirement: Presets
The provider form SHALL offer presets that prefill kind, wire APIs, upstream URLs, scheme and models with their wire API and limits: Anthropic, Claude subscription, OpenAI, OpenCode Go (with an `x-opencode-session` header) and Mistral. Presets SHALL NOT be stored; the saved provider holds the values.

#### Scenario: OpenCode Go preset
- **WHEN** a board member picks the OpenCode Go preset
- **THEN** the form holds OpenAI Chat Completions and OpenAI Responses at `https://opencode.ai/inference/go/openai`, Anthropic Messages at `https://opencode.ai/inference/go/anthropic`, scheme `bearer` and header `x-opencode-session: {{ task_id | sha256 }}`

#### Scenario: Preset models
- **WHEN** a board member picks the OpenCode Go preset
- **THEN** the form holds models `glm-5.3`, `kimi-k3` and `deepseek-v4-pro` on OpenAI Chat Completions, `minimax-m3`, `qwen3.8-max` and `claude-haiku-5-5` on Anthropic Messages and `gpt-6-luna` on OpenAI Responses, each with context window and max output tokens

#### Scenario: Anthropic and OpenAI preset models
- **WHEN** a board member picks the Anthropic, Claude subscription or OpenAI preset
- **THEN** the form holds `claude-opus-5-5`, `claude-sonnet-5-5` and `claude-haiku-5-5` on Anthropic Messages (context 1000000, output 128000), or `gpt-6-luna`, `gpt-6.1-terra`, `gpt-6.1-sol` and `gpt-6-astra` on OpenAI Responses (context 1050000, output 128000)

#### Scenario: Preset models can be changed
- **WHEN** a board member picks a preset, removes one model and adds `claude-opus-5-6`
- **THEN** the saved provider holds exactly the models in the form

#### Scenario: Mistral preset
- **WHEN** a board member picks the Mistral preset
- **THEN** the form holds kind `mistral`, OpenAI Chat Completions at `https://api.mistral.ai`, scheme `bearer`, and models `mistral-5-flash`, `mistral-5-nano`, `mistral-large-4`, `zai-glm-5`, `zai-glm-5-3-flash`, `zai-glm-5-3` and `deepseek-v4-1-flash-1017` on OpenAI Chat Completions, each with context window 1048576 and max output tokens 262144 (`mistral-5-flash`, `mistral-5-nano`, `mistral-large-4`), 131072 (`zai-glm-5`, `zai-glm-5-3-flash`, `zai-glm-5-3`) or 1048576 (`deepseek-v4-1-flash-1017`)

### Requirement: Harness compatibility
Each harness SHALL declare the wire APIs it can use: `claude-code` uses Anthropic Messages; `opencode` and `mistral-vibe` use OpenAI Chat Completions, OpenAI Responses and Anthropic Messages. A persona SHALL only be saved with a model whose wire API its harness can use, and `claude-subscription` providers only with harness `claude-code`. A run SHALL use the wire API of its persona's model. The persona form SHALL only offer compatible providers and models and say so under the selects.

#### Scenario: Incompatible provider
- **WHEN** a board member saves a `claude-code` persona with a provider offering only OpenAI Chat Completions
- **THEN** the form rejects it

#### Scenario: Incompatible model
- **WHEN** a board member saves a `claude-code` persona with model `glm-5.3` (OpenAI Chat Completions) of a provider that also offers Anthropic Messages
- **THEN** the form rejects it

#### Scenario: Wire API chosen at run start
- **WHEN** a run starts for an `opencode` persona whose model `glm-5.3` uses OpenAI Chat Completions at a provider that also offers Anthropic Messages and OpenAI Responses
- **THEN** the run uses OpenAI Chat Completions

#### Scenario: OpenCode with a Chat Completions model
- **WHEN** a board member saves an `opencode` persona with model `glm-5.3` (OpenAI Chat Completions)
- **THEN** the persona is stored

#### Scenario: Claude subscription with OpenCode
- **WHEN** a board member saves an `opencode` persona with a `claude-subscription` provider
- **THEN** the form rejects it

#### Scenario: Mistral Vibe with a Mistral model
- **WHEN** a board member saves a `mistral-vibe` persona with model `mistral-large-4` of a Mistral provider (OpenAI Chat Completions)
- **THEN** the persona is stored
