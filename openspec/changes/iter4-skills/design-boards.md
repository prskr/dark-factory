# Design boards: iter4-skills

- Status: approved (2026-12-09)
- Tokens added: none
- Components added or changed: none (the `Settings nav` and the `Button` copies on the skills boards are detached: the nav gains "Skills", buttons gain icons). New icon: Lucide `save` (`icons/save.svg`).
- Pages added: "Config - Skills", "Config - Skill page" (to the page table of `docs/design-workflow.md` at `/complete-change`)

## Boards

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Config - Skills / Skills · list (1350) | `/skills` | instance skills `deploy-checks`, `release-notes`; pointer on the first row | 1350 |
| Config - Skills / Skills · empty | `/skills` | no instance skill. Partial board: main column only | 1350 |
| Config - Skills / Skills · new skill, description required | `/skills` | "New skill" clicked, name `release-notes`, empty description, "Create" clicked. Partial board: modal only | 1440 |
| Config - Skill page / Skill page · general | `/skills/<name>` | `release-notes` at version 4 (saved by Peter Kurfer), body and 2 supporting files, 12.4 KiB | 1440 |
| Config - Skill page / Skill page · built-in | `/skills/dark-factory-basics` | Dark Factory 0.9.0. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · content | `/skills/<name>?tab=content` | as Skill page · general; editor bundle embedded. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · files, path error | `/skills/<name>?tab=files` | as Skill page · general; third file added with path `../x.sh`, executable, shell content, saved. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · files, markdown file | `/skills/<name>?tab=files` | as Skill page · general; `references/style.md` selected. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · versions | `/skills/<name>?tab=versions` | as Skill page · general; versions 1–4 by Peter Kurfer and Ada Byron. Partial board: main column only | 1440 |
| Config - Skill page / Persona page · skills | `/personas/<id>?tab=skills` | persona `linus` with `release-notes`; instance skills `deploy-checks`, `release-notes`. Partial board: main column only | 1440 |
| Config - Skill page / Projects · settings page, skills | `/projects/<key>?tab=skills` | project `DF` with `release-notes`, login as admin. Partial board: main column only | 1440 |
| Config - Skills / Skill page · delete confirmation | `/skills/<name>` | `release-notes` used by persona `linus` and project `DF`; "Delete" clicked. Partial board: dialog only | 1440 |
| Config - Skills / Phone · skill page, general | `/skills/<name>` | as Skill page · general | 390 |

## Decisions the specs don't carry

- Settings nav: "Skills" (Lucide `book-open`) after "Personas".
- Skills list: built-in skills first, then instance skills by name. The "Built-in" label is a small chip (`bg-sunk`, `border`, 12 px, medium) after the name.
- Empty list: the built-in rows, then "No skills of your own yet." (14 px, medium) and "Create a skill to give personas and projects their own instructions. Built-in skills reach every run." (13 px, `text-muted`).
- Skill page header: name, then "Version <n> · saved by <author>, <date>" (`text-muted`); built-ins: "Built in · Dark Factory <version>". Buttons right: "Delete" (danger secondary, Lucide `trash`) and "Save" (primary, Lucide `save`, a new icon). Built-ins have no buttons.
- Verb-only labels with an icon where the context names the object: "Save", "Delete", "Create" (plus) in the new-skill modal, "Add" (plus) and "Remove" (trash) on the Files tab. "New skill" keeps its object, like "New project".
- General tab: group "Skill" with the name read-only in monospace and the hint "The name cannot change: agents and other skills refer to it.", the description box (counter "<n> / 1024") with the generate button as a 32 px icon button (Lucide `wand-sparkles`) in its lower right corner, then group "Size": "<size> of 256 KiB: SKILL.md and <n> supporting files." Built-ins show the description on `bg-sunk` without border, counter or button, and the name hint "Built-in skills ship with Dark Factory and cannot be changed. Every run gets this one."
- Files tab: two columns. Left (260 px): the file paths in monospace, the selected one on `bg-sunk`, an "executable" tag (12 px, `text-faint`) after executable files, a path with an error in `text-failed`, then "Add". Right: "Path" input (monospace, hint "Relative to the skill directory, for example scripts/collect.sh."), the "Executable" checkbox with the hint "The agent can run it, for example a script.", "Content", "Remove".
- File content editor by extension: `.md` and `.markdown` get the Markdown field of the Content tab; other files get the same CodeMirror editor without preview, highlighted with the languages the editor bundle already loads (shell for `.sh`/`.bash`, JavaScript/TypeScript, Python, JSON, YAML, TOML, SQL, Rust), plain text otherwise. The hint under it is "<size> · <language>, from the file extension." (Markdown: "<size> · Markdown.").
- The "Executable" checkbox is hidden for `.md`, `.markdown`, `.txt`, `.json`, `.yaml`, `.yml`, `.toml` and `.csv`.
- Versions tab: one row per version, newest first: "Version <n>" (14 px, medium), a "Current" chip (like "Built-in") on the newest, then "<author> · <date>, <time>" (13 px, `text-muted`); dividers between rows; no actions.
- Skills tabs (persona and project): heading "Skills", the intro text (13 px, `text-muted`), then one row per skill: a 16 px checkbox, the name (14 px, medium) and the description under it. On the persona tab `always` built-ins come first, checked and disabled (`border-strong` fill, name in `text-muted`), with "every run" (12 px, `text-faint`) after the name. The project tab lists instance skills only. Rows ordered by name.
- Delete confirmation: the `confirm_dialog` component; keep button "Keep skill", confirm button "Delete" (danger, trash icon).
- Phone (390 px): the four tabs fit in one row; the footer holds "Delete" and "Save" side by side at half width each. On the Files tab the file list stacks above the selected file's editor (no board).
- Generate button states (running, minion off, empty content, failed) look like those of "Config - Persona page / Persona page · generate description states"; only the label and the empty-content tooltip differ.
