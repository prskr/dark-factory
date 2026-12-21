## MODIFIED Requirements

### Requirement: Harness start
The runtime SHALL write the harness files from `Assign` under `/data/home` and start the adapter command of `Assign` (the project's, otherwise the image's default), under Landlock through its sandbox subcommand, with cwd `/data/repo`, `HOME=/data/home`, the pod's proxy environment and the `Assign` env: inference variables or an env configuration document, CA and fixed variables. It SHALL NOT advertise ACP file-system or terminal client capabilities.

#### Scenario: Adapter from the harness image
- **WHEN** a run of a project without an adapter command starts
- **THEN** the runtime starts `/opt/harness/claude-code/bin/node /opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js` through `factory-agent sandbox --`, with `CLAUDE_CODE_EXECUTABLE=/opt/harness/claude-code/bin/claude` in the env

#### Scenario: OpenCode adapter from the harness image
- **WHEN** a run of an `opencode` persona in a project without an adapter command starts
- **THEN** the runtime starts `/opt/harness/opencode/bin/opencode acp` through `factory-agent sandbox --`

#### Scenario: Mistral Vibe adapter from the harness image
- **WHEN** a run of a `mistral-vibe` persona in a project without an adapter command starts
- **THEN** the runtime starts `/opt/harness/mistral-vibe/bin/vibe-acp` through `factory-agent sandbox --`

#### Scenario: Adapter from the project image
- **WHEN** a run of a project with adapter command `/opt/harness/bin/fake-acp-agent` starts
- **THEN** the runtime starts that command through `factory-agent sandbox --`, and for `claude-code` the env has no `CLAUDE_CODE_EXECUTABLE`

#### Scenario: Adapter without Landlock
- **WHEN** a run starts with `sandbox.landlock: disabled`
- **THEN** the runtime starts the adapter command directly, without `factory-agent sandbox --`

#### Scenario: Claude Code sends no non-essential traffic
- **WHEN** a run of the `claude-code` harness starts, with a subscription or an API key provider
- **THEN** the harness environment contains `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, so its telemetry and update checks do not bypass the inference endpoint

#### Scenario: Model traffic bypasses the egress proxy
- **WHEN** the harness calls its base URL
- **THEN** the request goes directly to the gateway's inference endpoint, not through the CONNECT proxy

#### Scenario: Claude Code uses the persona's model
- **WHEN** a run of a `claude-code` persona with model `claude-sonnet-5-5` starts
- **THEN** the harness environment contains `ANTHROPIC_MODEL=claude-sonnet-5-5`, so Claude Code sends that model to the inference endpoint instead of its default

### Requirement: System prompt per harness
The control plane SHALL pass the persona's system prompt as a harness file at the harness's prompt path: `.claude/CLAUDE.md` for `claude-code`, `.config/opencode/AGENTS.md` for `opencode`, `.vibe/AGENTS.md` for `mistral-vibe`. For `claude-code` a non-empty `harness.claudeCode.settingsJson` SHALL be passed as `.claude/settings.json`.

#### Scenario: OpenCode system prompt
- **WHEN** a run starts for an `opencode` persona with a system prompt
- **THEN** `Assign` carries `.config/opencode/AGENTS.md` with that prompt and no `.claude` file

#### Scenario: Claude Code files
- **WHEN** a run starts for a `claude-code` persona with a system prompt and `harness.claudeCode.settingsJson` is set
- **THEN** `Assign` carries `.claude/CLAUDE.md` with the prompt and `.claude/settings.json` with the settings

#### Scenario: Mistral Vibe files
- **WHEN** a run starts for a `mistral-vibe` persona with a system prompt
- **THEN** `Assign` carries `.vibe/AGENTS.md` with that prompt, `.vibe/config.toml`, `.vibe/trusted_folders.toml` and no `.claude` file

### Requirement: Run outcome
After each turn the runtime SHALL continue with queued prompts if any; otherwise it SHALL finalize with outcome: `COMPLETED` if a tool result requested ending the run; `RATE_LIMITED` (with retry time if known) if the provider rate-limited; `LIMIT_REACHED` if a budget or max-token/turn stop reason was hit; `CANCELLED` on `Cancel`; `FAILED` if the harness crashed.

#### Scenario: complete_task called
- **WHEN** a `ToolCallResult` with `end_run_after_turn` arrived during the turn
- **THEN** after the turn the run finalizes with `COMPLETED`, even if prompts are queued, and does not wait

#### Scenario: Subscription limit
- **WHEN** the harness reports a provider rate limit
- **THEN** `TurnEnded.stop_reason` is `RATE_LIMITED` and the run finalizes with `RUN_OUTCOME_RATE_LIMITED`

#### Scenario: Mistral Vibe rate limit
- **WHEN** the inference endpoint answers a `mistral-vibe` run's model request with HTTP 429 and Vibe reports the error to the runtime
- **THEN** `TurnEnded.stop_reason` is `RATE_LIMITED` and the run finalizes with `RUN_OUTCOME_RATE_LIMITED`

### Requirement: Session state directories
Each harness profile SHALL declare its session state directories as paths relative to `HOME` (Claude Code: `.claude/projects`; OpenCode: `.local/share/opencode`; Mistral Vibe: `.vibe/logs/session`). `Assign.harness.acp.session_state_dirs` SHALL carry them for runs whose task has a read-only workspace and SHALL be empty for other runs. No harness-specific code SHALL be needed beyond this list.

#### Scenario: Claude Code with a read-only workspace
- **WHEN** a run of `DF-12-CHAT` with a `claude-code` persona connects
- **THEN** `Assign.harness.acp.session_state_dirs` is `[".claude/projects"]`

#### Scenario: Writable workspace
- **WHEN** a run of `DF-1` connects
- **THEN** `Assign.harness.acp.session_state_dirs` is empty

#### Scenario: Mistral Vibe with a read-only workspace
- **WHEN** a run of `DF-12-CHAT` with a `mistral-vibe` persona connects
- **THEN** `Assign.harness.acp.session_state_dirs` is `[".vibe/logs/session"]`

### Requirement: Skill directories apart from harness files
The runtime SHALL fail the run before anything is removed or written if `skills_dir` or an entry of `other_home_skill_dirs` is equal to, an ancestor of or a descendant of another of them, of a path of `Assign.harness.acp.files`, or of a session state directory of `Assign` (if the harness has any). The control plane SHALL check the same rule for every harness profile, and that a profile without `skills_dir` has no `other_home_skill_dirs`.

#### Scenario: Profiles are consistent
- **WHEN** the harness profiles are loaded
- **THEN** no profile has a skill directory that overlaps its system prompt path, settings path, configuration document file, fixed files or another skill directory

#### Scenario: Skill directory over the Vibe configuration file
- **WHEN** a profile declares `.vibe` as `skills_dir` and `.vibe/config.toml` as its configuration document file
- **THEN** the profile check fails and names both paths

## ADDED Requirements

### Requirement: Factory tool calls recognized by name
The runtime SHALL give a tool call origin `FACTORY` when its tool name is `factory` joined to a tool of the runtime's factory MCP server by `__`, `.`, `_` or `/`, with an optional `mcp__` or `mcp_` prefix. The tool name is ACP `_meta.tool_name` when present, otherwise the ACP tool call's name or title. Any other tool call SHALL get origin `HARNESS`, also a code tool call whose code calls factory tools. No harness-specific prefix SHALL be needed.

#### Scenario: Claude Code factory tool
- **WHEN** Claude Code calls a tool named `mcp__factory__read_artifact`
- **THEN** the transcript event has origin `FACTORY`

#### Scenario: Mistral Vibe factory tool
- **WHEN** Vibe sends a tool call with title `mcp_factory.recall` and `_meta.tool_name` `mcp_factory.recall` (the shape Vibe 3.2.4 sends, spike task 1.3)
- **THEN** the transcript event has origin `FACTORY`

#### Scenario: Tool of another MCP server
- **WHEN** a harness calls `ext.kaneo_search` or `mcp__ext__kaneo_search`
- **THEN** the transcript event has origin `HARNESS`

#### Scenario: OpenCode code mode
- **WHEN** OpenCode sends a code tool call whose code calls `tools.factory.recall(...)`
- **THEN** the transcript event has origin `HARNESS`

#### Scenario: Unknown tool behind the factory name
- **WHEN** a harness calls `factory_reset`, and `reset` is not a tool of the factory MCP server
- **THEN** the transcript event has origin `HARNESS`

