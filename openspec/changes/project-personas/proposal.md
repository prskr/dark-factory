# Proposal: project personas

Backlog: none yet; related to DF-166 "Org chart between personas" (per-project persona rosters). Companion of the change `sandbox-placement` (DF-146).

## Why

Personas are global to the instance (ADR-0011): every project can use every persona, every persona picker lists all of them, and an agent can hand work to any persona of the instance through `create_task`. Two kinds are used in practice: purpose personas such as a researcher or a reviewer, which work in every project, and project-specific personas, whose system prompt carries one project's guidelines and which make sense only there. The second kind cannot be kept to its project today, so its settings are reachable from everywhere. With sandbox profiles (change `sandbox-placement`) that includes where and how its sandboxes run: an agent of any project can create a task for any persona and get its profile.

## What Changes

- **Optional project of a persona.** A persona gets an optional project, the field "Project" in the group "Identity" of the persona form ("All projects" or one project, new personas start on "All projects"). Stored as nullable `project_id` on `personas`, audited. Existing personas stay instance-wide. A project persona is a full persona of its own; it does not inherit from an instance-wide persona.
- **Available only in its project.** Tasks, chats and routines of other projects cannot have a project persona. The database enforces it for every path that creates them (composer, new chat, routine form and firing, agent tools, later the linked-project requests of `project-links-delegation`).
- **Pickers follow the project.** The new-task composer, the new chat dialog, the routine form and the persona choice of a project's Memory tab offer and accept only the personas available in their project; changing the composer's or a new routine's project refreshes the choices.
- **Agent tools.** `create_task` treats a persona of another project like an unknown persona (same error text); `list_personas` lists only the personas available in the run's project.
- **Moving a persona.** Setting a persona's project is refused while tasks, chats or routines of another project have it; the form names those projects. Back to "All projects" always works.
- **Persona list.** A project persona's card shows its project key as a chip.
- **Docs.** The persona settings, delegation and chats pages explain project personas.

## Capabilities

### New Capabilities

- `project-personas`: the optional project of a persona, where a persona is available, the persona pickers, changing a persona's project, and the project chip in the persona list.

### Modified Capabilities

- `configuration-management`: the field "Project" in the group "Identity" of the grouped persona form.
- `factory-tools`: `create_task` refuses a persona not available in the run's project; `list_personas` lists only the personas available there.
- `chat-ui`: the new chat dialog lists only the personas available in the project.
- `routines`: a routine's persona is available in its project.

## Out of Scope

- **Personas available in several chosen projects** (an allowlist instead of one project): rejected for now (ADR-0087).
- **A project persona derived from an instance-wide persona** (inheriting its prompt and adding project guidelines): rejected (ADR-0087); a project persona copies a prompt it wants to start from.
- **Moving a persona that other projects already used into one project:** rejected; a new persona is created for the project.
- **Delegation allowlists and per-project persona rosters beyond one project per persona:** DF-166.
- **Per-persona permissions** (who may hand work to whom): DF-29.

## Tech debt

`cargo xtask tech-debt for --change openspec/changes/project-personas` reports no entry for the touched paths.

## Dependencies and order

- `sandbox-placement` (proposed next to this change) adds sandbox profiles to projects and personas. The two changes are independent; together, an agent reaches only the profiles of instance-wide personas and of its own project's personas. Both modify the requirement "Grouped persona form" of `configuration-management` (this change the group "Identity", `sandbox-placement` a new group "Sandbox"): the change archived second merges both into the requirement.
- `project-links-delegation` (in flight) creates tasks in a linked project with a persona named in a `create-task` request. The persona then has to be available in the target project, not in the run's: that change checks it when the request is made and again at approval, where the database check of this change refuses a persona moved meanwhile (design D5). The change implemented second specifies the check and the lock order.
- `mistral-vibe-harness` (in flight) modifies the persona requirement "Personas" in `configuration-management`; this change modifies "Grouped persona form" only.

## Impact

- **Database:** migration adding nullable `project_id` to `personas` and the triggers that keep every task's and routine's persona available in its project; `df-db/src/catalog.rs` (persona records and save functions, `personas_available_in`, `persona_id_by_handle_in`).
- **Agent channel:** `df-agent-channel/src/tools/delegation.rs` (`create_task`, `list_personas`), `contract/mcp/factory-tools.v2.json` (`list_personas` description).
- **Web:** `df-web/src/config_pages/personas.rs`, `df-web/src/config_pages/persona_page.rs` (field and chip), `df-web/src/task_pages.rs` (composer choices and refresh), `df-web/src/chat_pages.rs` (new chat picker), `df-web/src/config_pages/routines.rs` (routine persona choices), `df-web/src/config_pages/memory_tab/form.rs` (persona choice of a memory).
- **Docs:** `docs/content/using/setup.md` (section "Personas"), `docs/content/using/delegation.md`, `docs/content/using/chats.md`, `docs/content/operations/upgrades.md`.
- **Domain model:** glossary terms "Project persona" (new) and "Persona" (changed: no longer in every project), both in `product/GLOSSARY.md`; ADR-0087 "Personas can belong to one project" (new, amends ADR-0011, where personas are global to the instance).
