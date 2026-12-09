# Proposal: iter4-skills

## Why

Agents get their working rules only from the persona's system prompt and the repository's `AGENTS.md`. The rules of [`product/agent-playbook.md`](../../../product/agent-playbook.md) (one task one branch, rejected pushes, asking and requesting, finishing) reach no agent today. Each operator would have to copy them into every persona prompt. Harnesses already have a skill concept: Markdown instructions in a skill directory that the model loads when they apply. ACP has none (iteration 4, decision 4). So the factory must write skills into the harness's skill directory itself, on every run.

## What Changes

- **Skills as factory data.** A skill has a name, a description, a body (the `SKILL.md` text) and optional supporting text files. Every save makes a new version. Skills are database rows (iteration 4, decision 11), with size limits.
- **Built-in skills** ship with Dark Factory and are read-only. The first one is `dark-factory-basics`, written from §1 of the agent playbook. Every run gets it. Its content is versioned with the release, so later changes (for example agent memory, ADR-0040) can add to it.
- **Instance skills** are created, edited and deleted by board members on a new "Skills" page in the settings area, each skill on its own page with tabs (like personas). The factory minion can write a skill's description from its content. Changes are audited.
- **Assignment** of instance skills per persona and per project ("Skills" tab of the persona page and of the project settings page). A run gets the built-in skills, the persona's skills and the project's skills (union).
- **Delivery on every run.** `Assign` carries the run's skills and the harness's skill directory. The runtime replaces the skill directory under `HOME` before the harness starts. This works on a reused home and on a fresh one (planned `emptyDir` chats).
- **Skill paths are harness profile data.** `HarnessProfile` gets the skill directory the runtime writes (relative to `HOME`), other global skill directories the harness reads (emptied on every run), and the repository skill directories (relative to the workspace). Claude Code: `.claude/skills` below `HOME` and in the workspace. OpenCode: values from the spike in task 1. The harness registry and "Generic ACP" (DF-27) set the same three values as settings. No code per harness.
- **Repository skills stay untouched.** Human-edited skills are trusted; skills from the repository are untrusted like any repository content, and stay usable. On a name clash the harness's own lookup order decides; in Claude Code personal skills win, so the factory skill wins (iteration 4, decision 12). The runtime does not hide repository skills. A clash gives a `skills.repository_skill_shadowed` warning in the transcript, and users resolve it by renaming.
- **Runtime-owned, read-only skill directory.** Skill files and directories are written read-only, as a signal to the agent. Changes the agent makes anyway are gone at the next run.
- **Pointer in the system prompt.** When a run has skills, the system prompt tells the agent to load `dark-factory-basics` before its first action, because harnesses load skills on demand only, and says the skill directory is managed by Dark Factory. A harness without a skill directory gets `dark-factory-basics` in the system prompt instead.

Out of scope:
- Agents changing skills or assignments as an instance operation (`instance-operation` approval): backlog DF-29, "Full permission model (ADR-0011)". It needs the permission modes first.
- What agents put into memory and how: `openspec/changes/iter6-agent-memory` (ADR-0040). That change adds to `dark-factory-basics` or adds a dedicated skill.
- Per-persona tool permissions (allowed, ask, denied): backlog DF-29, "Full permission model (ADR-0011)", separate change.
- The `admin` role for skill management: backlog DF-29, "Full permission model (ADR-0011)". Until then board members manage skills, like personas.
- Pattern skills from playbook §2 (for example `dependency-updates`) as built-ins: backlog (proposed at archive). This change provides the mechanism and `dark-factory-basics` only.
- Import of skills from a Git repository, an archive upload or a marketplace: backlog (proposed at archive).
- Pinning a persona or project to an old skill version, and rollback from the UI: backlog (proposed at archive).
- A project removing a persona's skill (assignment exclusions): backlog (proposed at archive).
- Hiding or filtering repository skills that do not collide with a factory skill: backlog (proposed at archive).
- Binary supporting files (images, archives): rejected. Skills are text that reaches the model's context.

## Capabilities

### New Capabilities
- `skills`: what a skill is, validation and size limits, versions, built-in skills, the skills page, assignment per persona and project, which skills a run gets, audit.

### Modified Capabilities
- `acp-harness`: the runtime validates the skill paths and replaces the harness's skill directory (read-only, no symlink following) before the harness starts, warns about clashing repository skills, and the system prompt points to `dark-factory-basics`.
- `opencode-harness`: OpenCode's skill directory and repository skill directories.
- `run-orchestration`: `Assign` carries the run's skills and the harness's skill paths, also for chat runs. A slow sandbox teardown no longer holds back the scheduler (TD-8).
- `configuration-management`: the persona page and the project settings page get a "Skills" tab.
- `factory-minion`: a `skill-description` job kind.

## Impact

- **Contract** (`contract/proto/darkfactory/agent/v1/agent.proto`): `AcpHarness` gets `skills_dir`, `repository_skill_dirs`, `repeated Skill skills` and `other_home_skill_dirs` (placeholder field numbers; the final numbers are assigned at implementation). `Skill`: name, version, files with path, content and executable flag. Additive.
- **Core** (`df-core`): `Skill` domain type with validation, `SKILL.md` rendering, built-in skills embedded from `crates/df-core/skills/`, `HarnessProfile.skills_dir` and `repository_skill_dirs`.
- **Database** (`df-db`): new module `skills` with tables `skills`, `skill_versions`, `persona_skills`, `project_skills`, `run_skills` (snapshot of the skills a run got, deleted at run end); migration and `.sqlx` metadata.
- **Agent channel** (`df-agent-channel`, `assign.rs`): loads the run's skills and fills `AcpHarness`; adds the skill line to the system prompt.
- **factory-agent**: checks `HOME` and the skill paths, empties the skill directories and writes the skills with descriptor-relative no-follow operations (`rustix`), shadow check against the workspace, notices `skills.delivered` and `skills.repository_skill_shadowed`.
- **Web** (`df-web`): skills page (list, new-skill modal), skill page (tabs General, Content, Files, Versions; read-only built-ins; description generate button), "Skills" tab on the persona page and on the project settings page.
- **Minion** (`df-minion`): job kind `skill-description` with its prompt.
- **Orchestrator** (`df-orchestrator`): scheduler ends runs inline and tears sandboxes down in its background tasks; `docs/tech-debt/TD-8.md` deleted.
- **Seeds / e2e** (`df-e2e`, demo data): a seeded instance skill; an e2e test for delivery.
- **Docs**: new how-to `docs/content/using/skills.md`, `docs/content/using/setup.md`, `docs/content/using/opencode.md`, `crates/factory-agent/docs/` (notices), `product/agent-playbook.md` (§1 is now the source of `dark-factory-basics`).
- **Depends on** the change `markdown-editor` for the UI only: the Content tab of the skill page reuses its rich Markdown editor component for the body. Storage, `Assign` and runtime delivery do not depend on it. The harness registry (DF-27) moves the two profile fields into the registry; `iter4-permissions` later maps skill management to `admin`.
