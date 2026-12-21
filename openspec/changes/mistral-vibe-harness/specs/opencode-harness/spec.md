## MODIFIED Requirements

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
