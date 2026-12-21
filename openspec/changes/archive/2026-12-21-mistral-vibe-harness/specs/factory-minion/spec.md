## MODIFIED Requirements

### Requirement: Single tool-less model call
A minion job SHALL make one provider-neutral `Complete` call with the fixed system prompt of its job kind as instructions, one input text and the output token limit of its job kind, and SHALL use only the returned output text. Only "Text over the limit gets one retry" allows a second call. The control plane SHALL NOT build provider-specific requests or headers.

#### Scenario: Title job
- **WHEN** a `task-title` job runs
- **THEN** the control plane sends one `Complete` request with the `task-title` instructions, the framed description as input and a ceiling of 2048 output tokens, and the title is taken from the returned text

#### Scenario: Mistral answer with reasoning
- **WHEN** the minion's model is on a provider of kind `mistral` and the provider answers a `Complete` call with `content` as a list of a `thinking` chunk and a `text` chunk
- **THEN** the returned output text is the `text` chunk only
