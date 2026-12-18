## MODIFIED Requirements

### Requirement: Provider headers replace client headers
The endpoint SHALL forward all other client headers except hop-by-hop headers, `Host` and `Content-Length`, SHALL replace `Accept-Encoding` with `identity` so that usage can be read from the response, and SHALL set the run's rendered provider headers, replacing client headers of the same name.

#### Scenario: Compression not requested upstream
- **WHEN** the harness sends `Accept-Encoding: gzip, br`
- **THEN** the upstream request carries `Accept-Encoding: identity`

#### Scenario: Client sends its own session header
- **WHEN** the provider sets `x-opencode-session: 3f1c…` for the run and the harness sends `x-opencode-session: abc`
- **THEN** the upstream request carries only `x-opencode-session: 3f1c…`

#### Scenario: Harness header passes through
- **WHEN** Claude Code sends `anthropic-beta: oauth-2025-04-20,claude-code-20250219`
- **THEN** the upstream request carries the same `anthropic-beta` header

#### Scenario: Mistral Vibe identifies itself upstream
- **WHEN** Vibe sends a Chat Completions request with its own `User-Agent` and model `mistral-large-4` to a provider at `https://api.mistral.ai`
- **THEN** the upstream request carries the same `User-Agent` and the body names model `mistral-large-4`
