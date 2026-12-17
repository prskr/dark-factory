# Design: slash commands in chats

## D1 What the harnesses report (verified and unverified)

Verified by reading `claude-agent-acp` 0.115.1 in `/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist`:

- `availableCommands()` (`v1/acp-agent.js`) takes Claude Code's `supportedCommands()` and passes them through `getAvailableSlashCommands` (`slash-commands.js`): entries `{name, description, input: {hint} | null}`. Names with whitespace and duplicates are dropped; an MCP prompt is renamed `mcp:<server>:<name>`.
- The update is sent after session setup and again when Claude Code's skill files change (`refreshSkillFiles`; only for clients that declare the AIR extension, which we do not, so the list is not re-sent on skill changes: it is whatever session setup produced).
- Left out by the adapter (`claude-code-commands.js`): the commands Claude Code tags terminal-bound, and built-ins `clear`, `agents`, `heapdump`, `extra-usage`, `design-consent`, `design-revoke`, `auto-mode-setup`, `fast`, `color`, `doctor`, `focus`, `reload-plugins`, and internal workflow handoffs.
- Added by the adapter: `/mcp` (with its own actions), `/plugin` (not for remote sessions), and a remote-control entry when the Claude Code build supports it.
- A skill is listed as a command of its name, so every skill the runtime writes under `/data/home/.claude/skills` (Dark Factory's `dark-factory-basics`, persona and project skills) and repository skills appear. Not verified in a running sandbox.

Not verified, because the sandbox has no model credentials and no `opencode` binary:

- the exact list a live Claude Code 2.x reports (which built-ins it adds: `/review`, `/init`, `/compact`, `/model`, `/config`, `/login`, `/permissions`, …);
- what `opencode acp` reports (it is expected to list its built-in commands such as `init` and `review`, the commands of its config, and skills, but this is from memory, not from a source we read).

Task 1.1 captures both lists by starting the real adapters in a run with model credentials (a board member runs it if the sandbox cannot) and logging the `available_commands_update`, and records the result in this file before anything else is built. The hide list (D3) is checked against it.

## D2 Storage: last known list per persona and project

The list exists only while a session is active; commands depend on the harness (persona), the delivered skills (persona and project) and the repository's own skills (project). Options:

- **Per persona and project** (chosen): table `harness_commands(project_id, persona_id, commands jsonb, updated_at)`, one row, replaced by every run that reports a list. A new chat of a persona that worked in the project before shows the list immediately, an idle chat shows it too.
- Per chat: a new chat has none until its first run, which is exactly when the board member wants `/review` as the first message.
- Show none without an active run: autocomplete would be gone in the common state (a chat waits for the human between runs).
- Per persona only: skills of the project and the repository are missing or wrong.

A persona that never ran in the project has no row: no autocomplete, no error. Stale lists are acceptable (skills are delivered per run, so the list changes only when personas, skills or repository skills change; the next run replaces it). The UI says nothing about staleness. Rolling back means dropping the table.

Not a transcript item: a command list is not part of the conversation, and it keeps this change independent of `transcript-items`.

## D3 Hide, don't block

Commands are hidden from the autocomplete by a fixed deny list in the control plane (`df-agent-channel`), applied before storing, so the stored list is what the UI shows:

| Hidden | Why |
|---|---|
| `login`, `logout` | The credential comes from the inference endpoint; an interactive login cannot work in the sandbox. |
| `config`, `permissions`, `model`, `add-dir`, `terminal-setup`, `install-github-app`, `plugin`, `marketplace`, `mcp` | They change the harness's own configuration, model or MCP servers (the persona's model and the factory MCP server are set by the control plane). |
| `remote-control` | Exposes the session outside the factory. |
| `clear` | Already hidden by the Claude adapter; hidden again for OpenCode (`/new`, `/clear`-like) because it breaks the session continuity (`harness_session_id`). |

`/compact` stays: it is useful, and the transcript shows a compaction notice already (`chat-ui`). The list is a constant, not configuration (pre-MVP; a config key later if a board member needs it). It is matched case-sensitively on the name without the leading slash and by prefix `mcp:` kept (MCP prompts are useful).

Typing a hidden command by hand is **not blocked**: the author is a signed-in board member, the sandbox (Landlock, egress allowlist, gateway-injected credentials) already contains what the command can do, and a block list for free text would be a second, weaker filter next to the one the prompt itself already bypasses ("run /login for me"). If task 1.1 finds a command that damages the run beyond the sandbox, this decision is revisited.

The list is verified against D1's captured lists; names the lists contain that are not in the table above are reviewed once.

## D4 Wire and bounds

New `AgentMessage` body `AvailableCommands { repeated Command commands }`, `Command {name, description, input_hint}`. It uses the normal sequence, outbox and replay (like `RuntimeTiming`); the runtime sends it for every `AvailableCommandsUpdate` of the session and, on a resumed run, again after `session/load` (the adapter's `sendAvailableCommandsUpdate` runs after session setup; whether that covers `session/load` is unverified, task 1.1). The runtime also keeps the latest list in memory for D6.

The list is agent-controlled input (harness output, skill names and descriptions from repositories). The control plane bounds it before storing: at most 200 commands, name `[A-Za-z0-9][A-Za-z0-9:_.-]{0,63}` (others dropped), description cut to 300 characters, hint to 100, control characters removed; a duplicate name keeps the first. The web renders them as text through `maud` escaping, never as HTML or as part of an attribute without escaping. The message size limit of `agent-channel` is unchanged.

## D5 Web: autocomplete

- Endpoint `GET /chats/commands?project=<KEY>&persona=<id>` returns the stored list as JSON; the chat page knows its persona and project, the new chat dialog changes the persona with its picker and reloads it. Requires the same sign-in as the chat pages; a persona without a row returns `[]`.
- Behavior (design follows the existing composer and persona picker styles: popover above the box, `bg-panel`, border, `rounded-xl`, same row density as the persona picker; interface-design review of the real component is part of task 4.3):
  - Open only while the text before the caret starts with `/` and has no whitespace yet (the first token). Filter by name prefix, then substring.
  - Row: `/name`, description in muted text, truncated to one line; the input hint appears as the placeholder text after the inserted name.
  - Up/Down move, Enter or Tab insert `/name ` (Enter without an open list sends as before; with the list open it chooses), Escape closes. Mouse and touch: tap a row; rows are at least 44 px high on phones.
  - `x-on:keydown.ctrl.enter` (send) stays unchanged.
  - Accessibility: `role="listbox"`, `aria-activedescendant`, announced count.
- The list is fetched when the box gets focus (not per keystroke) and filtered in the browser (Alpine, no new dependency). No list or an empty one: no popover, the message is sent as typed.
- An unknown `/something` is sent as typed (the harness answers; a message like `/etc/hosts is wrong` is legitimate).

## D6 Sending a command

The harness recognizes a command by the start of the message. The runtime today sends an author line block first (`build_acp_prompt_blocks` in `factory-agent/src/harness.rs`), and on the first turn the continuation summary and the memory block, so a command would not be first. (How Claude Code treats a multi-block prompt is unverified; task 1.2 checks it with the real adapter. If the first text block is enough, the rule below shrinks to "the command block goes first".)

Rule: when the first queued prompt's text starts with `/<name>` (followed by whitespace or the end) and `<name>` is in the runtime's current list, the turn contains only that prompt, as one text block with the original text, without the author line, the summary or the memory block. Other queued prompts and the pending summary and memory block wait for the next turn. If nothing was reported yet (list empty or not yet known) the prompt is sent as before. A prompt that is not first in the queue is not looked at: it is merged in the usual way.

Consequences: the author of a command is not visible to the agent (the transcript user message still shows it); a command as the very first message of a run runs before the summary and memory block, which come with the next turn. Both are acceptable: commands are self-contained.

The match is on the runtime's own list (not on the hide list), so a hidden command typed by hand is also sent as a command: it is the board member's explicit intent (D3).

## D7 Open questions

None blocking. Open for the board's review of the PR: the hide list (D3) and the "no autocomplete for a persona without a stored list" fallback (D2); both are easy to change before implementation.
