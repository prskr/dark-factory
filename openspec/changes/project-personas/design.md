# Design: project-personas

## Context

See proposal.md for the motivation. Current state (verified in the code at `b34074c3`):

- Personas are global to the instance (ADR-0011): `personas` has no project column and handles are unique. `df-db/src/catalog.rs` `list_personas` returns all of them, and every persona picker uses it: the new-task composer (`df-web/src/task_pages.rs`), the new chat dialog (`df-web/src/chat_pages.rs`), the routine form (`df-web/src/config_pages/routines.rs`, whose project is a select for a new routine and fixed for an edited one) and the persona choice of a project's Memory tab (`df-web/src/config_pages/memory_tab/form.rs`).
- `create_task` resolves the handle with `catalog::persona_id_by_handle` over all personas and `list_personas` lists all (`df-agent-channel/src/tools/delegation.rs`); the descriptor in `contract/mcp/factory-tools.v2.json` says "the personas of this instance".
- Every task row (chats are tasks of kind `chat`) is inserted in one place, `df-db/src/tasks.rs` (`insert_task`), reached through `create_task_on_tx` (composer, `create_task`, routine firing in `df-db/src/routines/fire.rs`) and `df-db/src/chats.rs` `create_chat_tx`. No production SQL changes `tasks.persona_id` or `tasks.project_id`; routines (`routines.project_id`, `routines.persona_id`) are updated by `df-db/src/routines.rs`, which always sets `persona_id`.
- Personas are edited only through `df-web` (`df-web/src/config_pages/personas.rs`, `df-web/src/config_pages/persona_page.rs`) by board members; roles are instance-wide, so every board member sees every project.

## Goals / Non-Goals

**Goals:**

- A persona can be kept to one project, so its prompt and its other settings are used, and reachable by agents, only there.
- Purpose personas keep working in every project, unchanged.
- No path creates a task, chat or routine with a persona of another project.

**Non-Goals:**

- Personas available in several chosen projects: rejected for now (ADR-0087).
- Inheriting a project persona from an instance-wide persona: rejected (ADR-0087).
- Moving a persona that other projects already used into one project: rejected; a new persona is created for the project instead (D2).
- Delegation allowlists and rosters beyond one project per persona: DF-166.

## Decisions

### D1. Two kinds of persona, one optional column (ADR-0087)

Two kinds of persona are expected in practice: purpose personas such as a researcher or a reviewer, used across projects and kept instance-wide; and project-specific personas, whose system prompt carries the project's guidelines and which make sense only in that project. The second kind is a project persona: an ordinary persona with its own system prompt, harness, model, skills and other settings, bound to one project. There is no inheritance from an instance-wide persona; a project persona that should start from a purpose persona's prompt copies it.

```sql
ALTER TABLE personas ADD COLUMN project_id UUID REFERENCES projects(id);  -- NULL: all projects
CREATE INDEX personas_project_id ON personas (project_id);
```

Existing personas get `NULL` and stay available everywhere. Handles stay unique in the instance, so an agent's handle never means two personas, and commit emails and signing keys are unchanged.

### D2. The rule in the database

"A task's or routine's persona is available in its project" is enforced by triggers, so every creating path is covered, also routine firing, `create_task` and the linked-project requests of the in-flight `project-links-delegation`:

- `BEFORE INSERT OR UPDATE OF persona_id, project_id` on `tasks` and on `routines`: read the persona's `project_id` with `FOR SHARE` and raise a named error (`persona_not_available`) when it is set and differs from the row's project.
- `BEFORE UPDATE OF project_id` on `personas`: when the new value is set, raise a named error (`persona_used_elsewhere`) listing the keys of other projects that have a task (any kind, any status, archived or not) or a routine with the persona.

The `FOR SHARE` read and the row lock of the persona update order the two: a task insert that runs while the persona's project is set waits for it and then sees the new value, and the other way round the update's check sees the committed task. This relies on both trigger functions being plpgsql functions declared `VOLATILE` (the default), which take a new snapshot per statement, under `READ COMMITTED` (no production code sets another isolation level); a `STABLE` function or `REPEATABLE READ` would miss the concurrent row. `df-db` maps both errors to `DbError` variants that the callers turn into the messages of the spec; `create_task` maps `persona_not_available` from the insert to the unknown-persona text too, for a persona moved between the lookup and the insert. The same check runs in the forms first, so a board member gets the message at the field.

Memories (ADR-0040) do not block a move: a persona memory in another project stays readable there, it only cannot get new ones because the persona is no longer offered on that project's Memory tab.

### D3. Lookups and agent tools

`df-db/src/catalog.rs` gets `personas_available_in(executor, project_id)` (instance-wide personas and those of the project, by handle) and `persona_id_by_handle_in(executor, handle, project_id)`. `create_task` uses the latter and gives the unknown-persona error for an unavailable persona, so an agent learns nothing about other projects' personas; `list_personas` uses the former with the run's project, and its descriptor in `contract/mcp/factory-tools.v2.json` says "the personas available in this project" instead of "the personas of this instance".

### D4. UI

- Persona form: field "Project" (select: "All projects", then the projects by key) as the last field of the group "Identity", on the settings page and in the "New persona" modal. It is edited by the same users as the other persona fields (board members). The error of `persona_used_elsewhere` is shown at the field.
- Persona list: the project key as a chip next to the handle of a project persona.
- New-task composer: the assignee choices are `personas_available_in` of the chosen project; changing the project re-renders the choices through an htmx request (`df-web/src/task_pages.rs`) and clears a chosen persona that is not among them. A remembered assignee (requirement "Composer remembers project and assignee" of `task-ui`) is preselected only when it is offered. The submission is checked again (forged ids).
- New chat dialog: its project is fixed, so the picker lists `personas_available_in` of that project.
- Routine form: the persona choices follow the chosen project like the composer for a new routine; an edited routine keeps its project, so its choices are those of that project.
- Memory tab of a project: the persona choice for a new persona memory is `personas_available_in` of the project, and the submission is checked against it.

The boards are drawn with `prepare-change` and listed in `design-boards.md`; the spec's texts are the content.

### D5. Requests for linked projects

In the in-flight `project-links-delegation`, a task is created in the target project after a human approves a `create-task` request. Its persona has to be available in the target project, not in the run's; that change checks it when the request is made and again at approval, where `create_task_on_tx` and the trigger refuse a persona moved meanwhile. The change implemented second specifies it and the lock order (the approval must not lock the target project before the persona).

### D6. Relation to sandbox profiles

With `sandbox-placement`, personas and projects get a sandbox profile and the persona's wins. Without project personas, an agent reaches the profile of every persona of the instance through `create_task`; with them, only the profiles of instance-wide personas and of its own project's personas. A profile meant for one project then belongs on that project's personas; the profiles of instance-wide personas must stay acceptable for every project. Neither change needs the other; whichever is archived second updates ADR-0086's consequences accordingly.

## Risks / Trade-offs

- [A persona used in several projects cannot become a project persona] → Intended (D2): moving it would leave tasks or routines of other projects with a persona that is not available there. A board member creates a new persona for the project instead (its own handle and commit email, ADR-0062).
- [Upgrade rollout] → Old replicas ignore `personas.project_id` and offer every persona in every project while the rollout runs; the triggers still refuse a task with a persona of another project, so such a submission fails with a database error on an old replica. The upgrade notes say to set persona projects only after the rollout has finished.
- [Names of other projects in the move error] → Board members see all projects anyway (roles are instance-wide), so naming them leaks nothing.

## Migration Plan

No breaking change. The migration adds the nullable column and the triggers of D2, which existing rows satisfy (every persona is instance-wide). The persona form gains the field "Project" (default "All projects"), so nothing changes until a board member sets one. Set persona projects only after the rollout of the new version has finished (Risks). Rollback: as for every release (`docs/content/operations/upgrades.md`, "Rolling back"): restore the database backup, then roll back the release.

## Open Questions

None.
