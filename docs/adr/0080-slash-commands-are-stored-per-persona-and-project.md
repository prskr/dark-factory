# ADR-0080: Slash commands are stored per persona and project

- **Status:** Proposed (change `chat-slash-commands`)
- **Date:** 2026-12-17
- **Related:** [ADR-0005](0005-agent-runtime-stack.md)

## Context

The harness reports its slash commands over ACP (`available_commands_update`) only while a session is active. A chat spends most of its time without an active run, and the first message of a new chat is when a board member most wants `/review`. The list depends on the harness, the delivered skills and the repository's own skills.

## Decision

The control plane stores the last list a run reported, one row for each persona and project (`harness_commands`), and the web UI reads it for the chat input. The control plane hides a fixed set of commands that cannot work or must not change the run (login, configuration, model, MCP and plugin management, remote control), and bounds the list. Hidden commands are not blocked when typed.

## Consequences

- Autocomplete works for idle chats and new chats of a persona that ran in the project before; a persona that never ran in the project has none.
- The list can be stale until the next run; no refresh run is started for it.
- The hide list is code, not configuration; changing it is a release.
- Nothing is added to the transcript; the transcript storage is unaffected.

## Alternatives considered

- Per chat: a new chat would have no list when it is needed most.
- No list without an active run: autocomplete would be missing in the common state.
- Starting a harness session only to read the list: a run's cost for a convenience.
- Blocking typed commands: a second, weaker filter next to the sandbox, which already contains their effect.
