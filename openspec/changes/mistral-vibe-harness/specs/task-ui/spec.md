## ADDED Requirements

### Requirement: Factory tool call titles alike for every harness
A transcript view (task and chat) SHALL show a tool call of origin `FACTORY` with the title `factory: <tool>`, where `<tool>` is the factory tool's name, whatever title the harness sent, unless another requirement gives that call its own title (the delegation row of `create_task`). This holds for transcript events stored before the change too. A tool call of origin `HARNESS` SHALL keep the title the harness sent.

#### Scenario: Mistral Vibe factory tool
- **WHEN** the transcript shows a Vibe tool call of origin `FACTORY` titled `mcp_factory.ask_question`
- **THEN** its title reads `factory: ask_question`

#### Scenario: Claude Code factory tool
- **WHEN** the transcript shows a Claude Code tool call of origin `FACTORY` titled `factory: ask_question`
- **THEN** its title reads `factory: ask_question`

#### Scenario: Tool of another MCP server
- **WHEN** the transcript shows a tool call of origin `HARNESS` titled `mcp_ext.kaneo_search`
- **THEN** its title reads `mcp_ext.kaneo_search`
