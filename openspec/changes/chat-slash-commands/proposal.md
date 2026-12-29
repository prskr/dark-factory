# Proposal: slash commands in chats

Base: `shared-composer` (proposal merged, not yet built; it must be built first). The autocomplete lives in the shared composer (`crates/df-web/src/components/composer.rs`, which `shared-composer` introduces).

## Why

Claude Code, OpenCode and Mistral Vibe have slash commands (`/review`, `/init`, and every skill Dark Factory delivers into the run). Zed shows them as autocomplete in its chat input; a board member in a Dark Factory chat can only type them from memory. ACP reports the list as `SessionUpdate::AvailableCommandsUpdate` (name, description, input hint); `factory-agent` drops it in `forward_session_update` (`crates/factory-agent/src/runner.rs`).

Verified while planning (details and gaps in design D1):

- `claude-agent-acp` 0.115.1 (the version in the harness image) sends the update after session setup and again when the skill files change. It already leaves out Claude Code's terminal-bound commands and `/clear`, `/fast`, `/doctor`, `/agents`, `/color`, `/focus`, `/reload-plugins` and a few internal ones; it adds `/mcp`, `/plugin` and, when supported, a remote-control entry.
- `vibe-acp` 3.2.9 (the `mistral-vibe` harness) reports twelve built-in commands (`help`, `compact`, `reload`, `log`, `mcp`, `teleport`, `proxy-setup`, `retry`, `leanstall`, `unleanstall`, `data-retention`, `usage`) plus every user-invocable skill by name. Several are harmful or useless in the sandbox (`mcp` OAuth login, `teleport`, `proxy-setup`, `leanstall`/`unleanstall`, `usage`); they join the hide list (design D3).
- A skill is a command of the same name in all three harnesses, so the Dark Factory skills (`dark-factory-basics`, persona and project skills, repository skills) appear in the list. Which commands the live Claude Code and `opencode acp` report in a sandbox was **not** verifiable here (no credentials; `opencode` is not installed) and gets a verification task.
- The runtime sends every prompt with an author line (`Peter Kurfer:`) as its own content block before the text. All three harnesses recognize a command by the start of the message text, so a command typed today is probably not run. The change must send a command so that the harness sees `/name args` first.

## What Changes

- The runtime forwards `AvailableCommandsUpdate` as a new agent message `AvailableCommands` (name, description, input hint; `AgentMessage` body `<n1>`, final number assigned when the change is implemented). It is not a transcript event and not a transcript item.
- The control plane stores the last reported list per persona and project (new table `harness_commands`), after dropping the commands on a hide list (design D3) and bounding names, descriptions and counts. Every run that reports a list replaces it. The same `(project_id, persona_id)` key and bounding helper are shared with `acp-session-options` (`persona_session_options`).
- The chat message boxes (new chat dialog and the box of a chat) show the commands as autocomplete when the message starts with `/`: filter by prefix, arrow keys and Enter or Tab to choose, the input hint as a placeholder after the name. A chat without an active run shows the stored list; a persona without a stored list shows no autocomplete (the message is still sent as typed).
- A prompt that starts with `/<name>` of a command in the harness's current list becomes a turn of its own: the text is the first and only content block (no author line, no summary, no memory block, which wait for the next turn), so the harness runs the command.
- Hide-only policy for harmful or useless commands; typing a hidden command is not blocked (design D3).

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `acp-harness`: `AvailableCommandsUpdate` is forwarded; command prompts form their own turn.
- `agent-channel`: new `AvailableCommands` body.
- `chats`: the list of commands per persona and project; hide list; bounds.
- `chat-ui`: autocomplete in the message boxes.

## Out of Scope

- `@`-mentions of files: not part of ACP (editors build them on the client side). Already tracked as Kaneo **DF-167** (composer path completion over `repository-contents`).
- Slash commands in the message box of task pages: the chat input is the ask; the endpoint takes a persona and a project, so a task page could reuse it.
- Other ACP features the runtime ignores (terminals, config options, images): memory m12 lists them for a later exploration.
- Blocking hidden commands when typed: see design D3.
- Rendering the command output differently: it is an ordinary agent message in the transcript.

## Impact

- **Code:** `contract/proto/darkfactory/agent/v1/agent.proto` (`AgentMessage` body `<n1>`), `factory-agent` (`runner.rs`, `harness.rs` prompt building), `df-agent-channel` (`session.rs`), `df-db` (new `harness_commands` module, migration, `.sqlx/`), `df-web` (`components/composer.rs`, one endpoint, one Alpine component).
- **Database:** new table `harness_commands(project_id, persona_id, commands, updated_at)`. Rolling back drops it; nothing else reads it.
- **Domain model:** new glossary term **Slash command**. New ADR-0080.
- **Operators:** none. No configuration key.
- **Compatibility:** a control plane that does not know the body ignores it (as for `RuntimeTiming`).
