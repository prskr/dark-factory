---
title: Skills
linkTitle: Skills
weight: 3
---

A **skill** is a piece of Markdown instructions that an agent loads when it needs them. Dark
Factory keeps skills in its database, versions them and writes them into the skill directory of the
agent's harness at the start of every run. Use skills for working rules that should reach many
runs: how your team writes release notes, what to check before a deploy, how a service is built.

Skills are loaded on demand: the harness shows the model only the name and the description of each
skill, and the model reads the rest when the description fits the task. Project rules that belong
to one repository (build commands, code style) stay in its `AGENTS.md`.

## Built-in skills

Every run gets two built-in skills, `dark-factory-basics` and `dark-factory-memory`. They ship with
Dark Factory and are read-only. `dark-factory-basics` holds the working rules of agents: one task
and one branch, commits, rejected pushes, pull requests, artifacts, questions and approval
requests, finishing a task, delegating and escalating, and a short section on memory.
`dark-factory-memory` holds the rules of [agent memory](agent-memory.md): what to remember and what
to leave out, how to treat the memory block, when to replace or forget. Their version is the Dark
Factory version. They cannot be removed from a persona or project, and no instance skill may start
with `dark-factory-`.

The system prompt of a run tells the agent to load `dark-factory-basics` before its first action. In
a chat, the chat instructions come first: the sections of the skill about branches, commits, pushes,
pull requests and `complete_task` do not apply there.

## Create a skill

1. Open **Settings → Skills** and choose **New skill**.
2. Enter a **name** and a **description** and choose **Create**. The skill page opens at version 1.

| Field | Rule |
| --- | --- |
| Name | 1 to 64 lowercase letters, digits and hyphens, none at the start, at the end or twice in a row. Unique, and it cannot change later: it is the directory name and other skills refer to it. Names that start with `dark-factory-` are reserved. |
| Description | Required, one line, at most 1024 characters. It tells the model what the skill is for and when to load it. |

The **skill page** (`/skills/<name>`) has four tabs, named in the URL (`?tab=content`). One **Save**
button saves all tabs as one new version; a rejected field opens its tab.

| Tab | Holds |
| --- | --- |
| General | The name, the description with its character count and the size of the skill against the 256 KiB limit. |
| Content | The text of `SKILL.md` without frontmatter, in the [Markdown editor](setup.md#write-the-system-prompt). |
| Files | Supporting files: text the skill refers to, such as `references/style.md` or `scripts/collect.sh`. |
| Versions | The versions of the skill, newest first, with author and time. Read-only. |

Dark Factory renders `SKILL.md` itself: frontmatter with `name` and `description`, then your text.
You never write the frontmatter.

### Supporting files

A file has a path relative to the skill directory (`scripts/collect.sh`), UTF-8 text and an
**Executable** checkbox for scripts the agent should run. The checkbox is hidden for `.md`,
`.markdown`, `.txt`, `.json`, `.yaml`, `.yml`, `.toml` and `.csv` files. `.md` and `.markdown`
files open in the Markdown editor; other files open in the same editor without preview,
highlighted by the extension (shell, JavaScript, TypeScript, Python, JSON, YAML, TOML, SQL, Rust)
where the editor knows it.

| Rule | Limit |
| --- | --- |
| Path | At most 255 bytes and 8 components, no empty, `.` or `..` component, no NUL byte, unique, not `SKILL.md`, and no path may be the folder of another |
| Files per skill | 50 |
| Size of a skill | 256 KiB: `SKILL.md`, the paths and the contents of the files |
| Skills of one run | 4 MiB together |

### Generate the description

On the **General** tab, the button **Generate description from the skill content** (a wand, lower
right corner of the description) asks the [factory minion](factory-minion.md) to write a description
from the content in the form, saved or not. The answer replaces the text in the box; it is stored
when you save. The button is disabled while the minion is off or the content is empty, and an error
under the box says when the call failed.

## Give skills to personas and projects

An instance skill reaches a run through its persona or its project:

- **Personas → persona → Skills** lists every skill as a checkbox. `dark-factory-basics` and
  `dark-factory-memory` are shown checked and disabled ("every run").
- **Projects → project → Skills** lists the instance skills only; built-in skills reach every run
  and are not listed.

**Save persona** and **Save project** store the checked skills. A run gets the built-in skills that
apply to every run, the skills of its persona and the skills of its project, without duplicates. A
chat gets the same skills as a task of the same persona and project.

## What a run gets

```mermaid
flowchart LR
  DB[(Skills in the database)] -->|first connect| S[Snapshot of the run]
  S -->|Assign| R[Runtime]
  R -->|before the harness starts| D["~/.claude/skills, ~/.config/opencode/skills or ~/.vibe/skills"]
  D --> H[Harness lists name and description]
```

- When the agent first connects, the control plane stores the current versions of the run's skills
  as a **snapshot**. Every later connect of the same run (a reconnect) gets the snapshot, so editing
  or deleting a skill, changing an assignment or upgrading Dark Factory during a run changes nothing
  for that run. The next run gets the new state.
- The runtime **owns the skill directory**. Before the harness starts, it empties it and writes the
  skills of the run, read-only (files `0444`, scripts `0555`, directories `0555`). Skills an agent
  wrote there earlier are gone. The read-only modes make a write fail with `Permission denied`; they
  are a signal, not a barrier, and a change lasts one run at most. Agent knowledge that should last
  belongs in artifacts or in the repository.
- The transcript shows a notice `skills.delivered` with every skill and version (`name@version`).
- Skills over 4 MiB together end the run `FAILED` with a reason that names the limit.

| Harness | Directory the runtime writes | Other global directories it empties | Repository directories it reads |
| --- | --- | --- | --- |
| Claude Code | `~/.claude/skills` | none | `.claude/skills` |
| OpenCode | `~/.config/opencode/skills` | `~/.claude/skills`, `~/.agents/skills` | `.opencode/skills`, `.claude/skills`, `.agents/skills` |
| Mistral Vibe | `~/.vibe/skills` | `~/.agents/skills` | `.vibe/skills`, `.agents/skills` |

A harness without a skill directory cannot load skills. It gets the text of the skills that apply
to every run in its system prompt, and a notice `skills.unsupported` (level WARNING) lists all
skills of the run.

## Skills in the repository

Skills in the repository are untrusted input, like every file there. They stay available; Dark
Factory never hides, renames or removes them. If a repository skill has the name of a skill the run
got, the harness's own lookup order decides which one it loads, and the transcript shows a notice
`skills.repository_skill_shadowed` (level WARNING) naming the repository path.

| Harness | Order on a name clash |
| --- | --- |
| Claude Code | The skill from Dark Factory wins: personal skills come before project skills. |
| OpenCode | The skill from Dark Factory wins over `.claude/skills` and `.agents/skills` of the repository. A skill in the repository's `.opencode/skills` wins over the one from Dark Factory. |
| Mistral Vibe | A skill in the repository's `.vibe/skills` or `.agents/skills` wins over the one from Dark Factory: Vibe offers the repository copy on a name clash in both directories (verified live in the harness image's `:live_test`, case "Vibe lists the factory skills"). |

To resolve a clash, rename one of the two skills. Only the directories at the root of the repository
are checked; skills in subdirectories are not.

## Change and delete

Every save is a new version; the list of versions is for reading, there is no rollback in the UI.
**Delete** on the skill page asks first and names the personas and projects that use the skill.
Deleting removes the skill from them and deletes its versions; runs that already got it keep it
until they end. Creating, saving and deleting a skill, and changing the skills of a persona or
project, are in the audit log (`skill.create`, `skill.update`, `skill.delete`, `persona.update`,
`project.update`).
