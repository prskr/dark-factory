# Design: slash commands in chats

Base: `shared-composer` (proposal merged, not yet built; it must be built first). The autocomplete is a control of the shared composer (`crates/df-web/src/components/composer.rs`, which `shared-composer` introduces), in the place "above the box" (D1 of `shared-composer`).

## D1 What the harnesses report (verified and unverified)

Verified by reading the pinned sources in the sandbox:

**`claude-agent-acp` 0.115.1** (`/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist`):

- `availableCommands()` (`v1/acp-agent.js`) takes Claude Code's `supportedCommands()` and passes them through `getAvailableSlashCommands` (`slash-commands.js`): entries `{name, description, input: {hint} | null}`. Names with whitespace and duplicates are dropped; an MCP prompt is renamed `mcp:<server>:<name>`.
- The update is sent after session setup and again when Claude Code's skill files change (`refreshSkillFiles`; only for clients that declare the AIR extension, which we do not, so the list is not re-sent on skill changes: it is whatever session setup produced).
- Left out by the adapter (`claude-code-commands.js`): the commands Claude Code tags terminal-bound, and built-ins `clear`, `agents`, `heapdump`, `extra-usage`, `design-consent`, `design-revoke`, `auto-mode-setup`, `fast`, `color`, `doctor`, `focus`, `reload-plugins`, and internal workflow handoffs.
- Added by the adapter: `/mcp` (with its own actions), `/plugin` (not for remote sessions), and a remote-control entry when the Claude Code build supports it.
- A skill is listed as a command of its name, so every skill the runtime writes under `/data/home/.claude/skills` (Dark Factory's `dark-factory-basics`, persona and project skills) and repository skills appear. Not verified in a running sandbox.

**`vibe-acp` 3.2.9** (the `mistral-vibe` harness, `/opt/harness/mistral-vibe/lib/python3.13/site-packages/vibe/`):

- Built-in commands (`vibe/core/commands/builtin_registry.py`, `_build_commands`): `help`, `compact`, `reload`, `log`, `mcp`, `teleport`, `proxy-setup`, `retry`, `leanstall`, `unleanstall`, `data-retention`, `usage`.
- Skills: every `user_invocable` skill is listed by its plain name (no prefix; `$name` only in the "T3 Code" client mode, which Dark Factory does not use), with the hint "instructions for the skill" (`vibe/acp/commands/controller.py`, `send_commands`).
- Command detection (`controller.py`, `execute`): the concatenated text of all prompt blocks is stripped and split; the command runs when the first token starts with `/` and matches a known name. An author line block before the command text would break detection, as with Claude Code.

Not verified, because the sandbox has no model credentials and no `opencode` binary:

- the exact list a live Claude Code 2.x reports (which built-ins it adds: `/review`, `/init`, `/compact`, `/model`, `/config`, `/login`, `/permissions`, …);
- what `opencode acp` reports (it is expected to list its built-in commands such as `init` and `review`, the commands of its config, and skills, but this is from memory, not from a source we read).

Task 1.1 captures the live lists by starting the real adapters in a run with model credentials (a board member runs it if the sandbox cannot) and logging the `available_commands_update`, and records the result in this file before anything else is built. The hide list (D3) is checked against it.

## D2 Storage: last known list per persona and project

The list exists only while a session is active; commands depend on the harness (persona), the delivered skills (persona and project) and the repository's own skills (project). Options:

- **Per persona and project** (chosen): table `harness_commands(project_id, persona_id, commands jsonb, updated_at)`, one row, replaced by every run that reports a list. A new chat of a persona that worked in the project before shows the list immediately, an idle chat shows it too.
- Per chat: a new chat has none until its first run, which is exactly when the board member wants `/review` as the first message.
- Show none without an active run: autocomplete would be gone in the common state (a chat waits for the human between runs).
- Per persona only: skills of the project and the repository are missing or wrong.

A persona that never ran in the project has no row: no autocomplete, no error. Stale lists are acceptable (skills are delivered per run, so the list changes only when personas, skills or repository skills change; the next run replaces it). The UI says nothing about staleness. Rolling back means dropping the table.

The same `(project_id, persona_id)` key is used by `acp-session-options` for `persona_session_options`; one bounding helper can serve both (whichever lands second reuses the other's).

Not a transcript item: a command list is not part of the conversation, and it keeps this change independent of `transcript-items`.

## D3 Hide, don't block

Commands are hidden from the autocomplete by a fixed deny list in the control plane (`df-agent-channel`), applied before storing, so the stored list is what the UI shows:

| Hidden | Why |
|---|---|
| `login`, `logout` | The credential comes from the inference endpoint; an interactive login cannot work in the sandbox. |
| `config`, `permissions`, `model`, `add-dir`, `terminal-setup`, `install-github-app`, `plugin`, `marketplace` | They change the harness's own configuration, model or MCP servers (the persona's model and the factory MCP server are set by the control plane). |
| `mcp` | OAuth login/logout for MCP servers cannot work in the sandbox (vibe-acp) or is the adapter's own meta-command (claude-agent-acp). MCP prompts named `mcp:<server>:<name>` are kept. |
| `remote-control`, `teleport` | Expose the session outside the factory. |
| `proxy-setup` | Changes proxy and SSL certificate settings; the sandbox network is fixed by the egress gateway. |
| `leanstall`, `unleanstall` | Install/uninstall the Lean 4 agent; useless in a Dark Factory sandbox. |
| `usage` | Shows the Vibe plan usage; the sandbox uses a placeholder key, so there is no plan to show. |
| `clear` | Already hidden by the Claude adapter; hidden again for OpenCode (`/new`, `/clear`-like) because it breaks the session continuity (`harness_session_id`). |

`/compact` stays: it is useful, and the transcript shows a compaction notice already (`chat-ui`). `help`, `reload`, `log`, `retry`, `data-retention` (vibe-acp) stay: they are harmless or useful in the sandbox. The list is a constant, not configuration (pre-MVP; a config key later if a board member needs it). It is matched case-sensitively on the name without the leading slash.

Typing a hidden command by hand is **not blocked**: the author is a signed-in board member, the sandbox (Landlock, egress allowlist, gateway-injected credentials) already contains what the command can do, and a block list for free text would be a second, weaker filter next to the one the prompt itself already bypasses ("run /login for me"). If task 1.1 finds a command that damages the run beyond the sandbox, this decision is revisited.

The list is verified against D1's captured lists; names the lists contain that are not in the table above are reviewed once.

## D4 Wire and bounds

New `AgentMessage` body `AvailableCommands` (field `<n1>`; final number assigned when the change is implemented, since `acp-session-options` adds a body too and the build order is open) `{ repeated Command commands }`, `Command {name, description, input_hint}`. It uses the normal sequence, outbox and replay (like `RuntimeTiming`); the runtime sends it for every `AvailableCommandsUpdate` of the session and, on a resumed run, again after `session/load` (the adapter's `sendAvailableCommandsUpdate` runs after session setup; whether that covers `session/load` is unverified, task 1.1). The runtime also keeps the latest list in memory for D6.

The list is agent-controlled input (harness output, skill names and descriptions from repositories). The control plane bounds it before storing: at most 200 commands, name `[A-Za-z0-9][A-Za-z0-9:_.-]{0,63}` (others dropped), description cut to 300 characters, hint to 100, control characters removed; a duplicate name keeps the first. The web renders them as text through `maud` escaping, never as HTML or as part of an attribute without escaping. The message size limit of `agent-channel` is unchanged. The bounding helper is written so `acp-session-options` can reuse it for `persona_session_options`.

## D5 Web: autocomplete in the shared composer

The composer of `shared-composer` (`crates/df-web/src/components/composer.rs`) is shared by the chat message box, the new chat dialog and the new task dialog. The slash command list is for **chats only**: the composer takes an optional `commands` slot (the place "above the box" of D1 in `shared-composer`); the chat callers fill it, the task caller leaves it empty. No empty parameter for a control a caller does not use.

- Endpoint `GET /chats/commands?project=<KEY>&persona=<id>` returns the stored list as JSON; the chat page knows its persona and project, the new chat dialog changes the persona with the shared picker (radio buttons `persona` of `components/persona_picker.rs`) and reloads it. Requires the same sign-in as the chat pages; a persona without a row returns `[]`.
- Behavior:
  - The list is anchored to the **top edge of the composer box** (the box is `relative` and does not clip, so the list can open above it).
  - Open only while the text before the caret starts with `/` and has no whitespace yet (the first token). Filter by name prefix, then substring.
  - Row: `/name`, description in muted text, truncated to one line; the input hint appears as the placeholder text after the inserted name.
  - Up/Down move, Enter or Tab insert `/name ` (Enter without an open list sends as before; with the list open it chooses). **Escape closes the list and is cancelled (`preventDefault`)**, or it would close the new-chat dialog. **The list closes when "Preview" opens.**
  - Choosing a command writes the Alpine value **`draft`**, not the textarea directly, so the stored draft follows (D7 of `shared-composer`).
  - **From 768 px the field is the highlighting editor (D5a of `shared-composer`)**: the keys of the list need a `keydown` listener **on the box in the capture phase** (it gets the arrow keys, Enter, Tab and Escape before the editor), and the text before the cursor comes from the editor, so the composer component needs a method for the cursor position. Below 768 px the field is the plain textarea and the same logic runs on it.
  - Mouse and touch: tap a row; rows are at least 44 px high on phones.
  - `x-on:keydown.ctrl.enter` (send) stays unchanged.
  - Accessibility: `role="listbox"`, `aria-activedescendant`, announced count.
- The list is fetched when the box gets focus (not per keystroke) and filtered in the browser (Alpine, no new dependency). No list or an empty one: no popover, the message is sent as typed.
- An unknown `/something` is sent as typed (the harness answers; a message like `/etc/hosts is wrong` is legitimate).
- Styling follows the shared composer and the persona picker (`bg-panel`, border, `rounded-xl`, same row density); interface-design review of the real component is part of task 4.3.

## D6 Sending a command

All three harnesses recognize a command by the start of the message text. The runtime today sends an author line block first (`build_acp_prompt_blocks` in `factory-agent/src/harness.rs`), and on the first turn the continuation summary and the memory block, so a command would not be first. (How Claude Code treats a multi-block prompt is unverified; task 1.2 checks it with the real adapter. vibe-acp concatenates all text blocks and checks the first token, so an author line before the command breaks detection there too. If the first text block is enough for Claude Code, the rule below shrinks to "the command block goes first".)

Rule: when the first queued prompt's text starts with `/<name>` (followed by whitespace or the end) and `<name>` is in the runtime's current list, the turn contains only that prompt, as one text block with the original text, without the author line, the summary or the memory block. Other queued prompts and the pending summary and memory block wait for the next turn. If nothing was reported yet (list empty or not yet known) the prompt is sent as before. A prompt that is not first in the queue is not looked at: it is merged in the usual way.

Consequences: the author of a command is not visible to the agent (the transcript user message still shows it); a command as the very first message of a run runs before the summary and memory block, which come with the next turn. Both are acceptable: commands are self-contained.

The match is on the runtime's own list (not on the hide list), so a hidden command typed by hand is also sent as a command: it is the board member's explicit intent (D3).

## D7 Open questions

None blocking. Open for the board's review of the PR: the hide list (D3) and the "no autocomplete for a persona without a stored list" fallback (D2); both are easy to change before implementation.
