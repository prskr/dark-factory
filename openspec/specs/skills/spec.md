# skills Specification

## Purpose
Skills managed in Dark Factory: what a skill consists of, its validation, limits and versions, the built-in skills shipped with Dark Factory, the skills page, assignment per persona and project, and which skills a run gets. Delivery into the harness is part of `acp-harness`.

## Requirements

### Requirement: Skill name and description
A skill SHALL have a name, a description, a body and zero or more supporting files. The name SHALL be 1–64 characters of `[a-z0-9-]` without a leading, trailing or double hyphen, unique across built-in and instance skills, and SHALL NOT change after creation. The description SHALL be one line of 1–1024 characters.

#### Scenario: Invalid name
- **WHEN** a board member saves a skill named `Release_Notes`
- **THEN** the form shows a field error for the name and nothing is saved

#### Scenario: Name taken
- **WHEN** a board member creates a skill named like an existing skill
- **THEN** the form shows a field error naming the existing skill and nothing is saved

#### Scenario: Name fixed after creation
- **WHEN** a board member opens the page of an existing skill
- **THEN** the General tab shows the name with the hint "The name cannot change: agents and other skills refer to it.", and it cannot be edited

#### Scenario: Description required
- **WHEN** a board member presses "Create" in the "New skill" modal with name `release-notes` and an empty description
- **THEN** the modal shows "Describe what the skill is for and when to load it." under the description and nothing is saved

### Requirement: Supporting files
A supporting file SHALL have a relative path of at most 255 bytes, without NUL bytes, and 1–8 normal components (no empty, `.` or `..` component), UTF-8 text content and an executable flag. Paths SHALL be unique within the skill, no path SHALL be an ancestor of another, and no path SHALL be `SKILL.md` or start with `SKILL.md/`.

#### Scenario: Valid supporting files
- **WHEN** a board member adds `scripts/collect.sh` and `references/style.md` to a skill
- **THEN** the skill is saved with both files

#### Scenario: Supporting file outside the skill
- **WHEN** a board member adds a supporting file with path `../x.sh`
- **THEN** the form shows a field error for that path and nothing is saved

#### Scenario: NUL byte in a path
- **WHEN** a board member submits a supporting file whose path contains a NUL byte
- **THEN** the form shows a field error for that path and nothing is saved

#### Scenario: Path below SKILL.md
- **WHEN** a board member adds a supporting file with path `SKILL.md/notes.txt`
- **THEN** the form shows a field error for that path and nothing is saved

#### Scenario: File and directory with the same path
- **WHEN** a board member adds the files `scripts` and `scripts/collect.sh`
- **THEN** the form shows a field error naming both paths and nothing is saved

### Requirement: Rendered SKILL.md
Dark Factory SHALL render a skill's `SKILL.md` as YAML frontmatter with `name` and `description`, followed by the body. Users SHALL NOT write the frontmatter themselves.

#### Scenario: Valid skill
- **WHEN** a board member saves skill `release-notes` with description "Write release notes from merged pull requests." and a body
- **THEN** the skill is stored and its `SKILL.md` starts with frontmatter `name: release-notes` and that description, followed by the body

#### Scenario: Description with YAML characters
- **WHEN** the description is `Use when: the PR is "ready"`
- **THEN** the rendered frontmatter is valid YAML and its `description` is exactly that text

### Requirement: Skill size limits
Sizes SHALL count everything a skill adds to `Assign` (name, version, rendered `SKILL.md`, paths and contents of supporting files). A skill SHALL be at most 256 KiB with at most 50 supporting files; saving a larger skill SHALL fail with a field error naming the limit. If the skills of a run exceed 4 MiB together when its `Assign` is first built, the run SHALL fail before the harness starts with a reason naming the limit.

#### Scenario: Skill too large
- **WHEN** a board member saves a skill whose body and files are 300 KiB together
- **THEN** the form shows an error naming the 256 KiB limit and nothing is saved

#### Scenario: Run over the limit
- **WHEN** a run's persona and project together have skills of 5 MiB
- **THEN** the run ends `FAILED` before the harness starts, its reason names the 4 MiB limit, and the runtime does not reconnect

#### Scenario: Edit during a run does not fail a reconnect
- **WHEN** a run started with 3 MiB of skills, a board member grows one of them so the current versions are 5 MiB, and the agent reconnects
- **THEN** the reconnect gets the versions the run started with and the run continues

### Requirement: Skill versions
Every save of an instance skill SHALL create a new version numbered from 1 and record its author and time. A run SHALL get the current version of each skill and the built-in skills when its `Assign` is first built, and SHALL keep this content for the whole run, also on reconnects and after the skill is deleted. The Versions tab of the skill page SHALL list the versions read-only.

#### Scenario: Edit during a run
- **WHEN** run 1 of `DF-3` started with version 2 of `release-notes` and a board member saves version 3 during the run
- **THEN** run 1 keeps version 2 and run 2 gets version 3

#### Scenario: Edit between provisioning and the first Assign
- **WHEN** run 1 of `DF-3` is provisioned while `release-notes` is at version 2, and a board member saves version 3 before the agent first connects
- **THEN** the first `Assign` of run 1 carries version 3

#### Scenario: Skill deleted during a run
- **WHEN** a board member deletes `release-notes` while run 1 of `DF-3`, which got it, is running, and the agent reconnects
- **THEN** the reconnect's `Assign` still carries `release-notes` with the content run 1 started with

#### Scenario: Reconnect after a release upgrade
- **WHEN** run 1 started on a control plane whose `dark-factory-basics` differs from the release that serves the agent's reconnect
- **THEN** the reconnect's `Assign` carries the `dark-factory-basics` content and version run 1 started with

#### Scenario: Version list
- **WHEN** a board member opens the Versions tab of a skill saved three times
- **THEN** the tab lists versions 1 to 3 with author and time

### Requirement: Built-in skills
Dark Factory SHALL ship built-in skills with the release, versioned with the Dark Factory version. Built-in skills SHALL be shown on the skills page with a "Built-in" label and SHALL NOT be editable or deletable. Their names SHALL start with `dark-factory-`, and an instance skill name SHALL NOT start with `dark-factory-`. The built-in `dark-factory-basics` SHALL contain the principles of the agent playbook and SHALL be part of every run.

#### Scenario: Built-in read-only
- **WHEN** a board member opens `dark-factory-basics` on the skills page
- **THEN** its page shows the description and content read-only, under the subtitle "Built in · Dark Factory <version>", without "Save", "Delete", the generate button or a Versions tab

#### Scenario: Reserved prefix
- **WHEN** a board member creates an instance skill named `dark-factory-review`
- **THEN** the form shows a field error for the name and nothing is saved

#### Scenario: Basics in every run
- **WHEN** a run starts for a persona and a project without assigned skills
- **THEN** the run's skills are exactly `dark-factory-basics` at the Dark Factory version

### Requirement: Skill assignment
Board members SHALL assign instance skills to personas and to projects. The skills of a run SHALL be the built-in skills that apply to every run, the skills of the run's persona and the skills of the run's project, without duplicates, ordered by name. Chat runs SHALL get the same skills as task runs of the same persona and project.

#### Scenario: Persona and project skills
- **WHEN** persona `linus` has skills `rust-style` and `release-notes` and project `DF` has `release-notes` and `deploy-checks`, and a run of `DF-3` by `linus` starts
- **THEN** the run's skills are `dark-factory-basics`, `deploy-checks`, `release-notes` and `rust-style`

#### Scenario: Assignment changed during a run
- **WHEN** a board member removes `rust-style` from `linus` while run 1 of `DF-3` is running
- **THEN** run 1 keeps the skill and run 2 does not get it

#### Scenario: Chat run
- **WHEN** a chat of project `DF` with persona `linus` starts a run
- **THEN** the run gets the same skills as a task run of `linus` in `DF`

### Requirement: Skills page
The settings area SHALL have a "Skills" page (`/skills`) listing built-in and instance skills in two-line rows (name, description), built-ins labeled "Built-in"; a row SHALL open the skill's page. "New skill" SHALL open a modal with name and description; creating SHALL save version 1 with an empty body and open the skill's page.

#### Scenario: Empty list
- **WHEN** no instance skill exists
- **THEN** the page lists the built-in skills first, then "No skills of your own yet." with "Create a skill to give personas and projects their own instructions. Built-in skills reach every run.", and the header offers "New skill"

### Requirement: Skill page
The skill page (`/skills/<name>`) SHALL have a back link "Skills", the name as heading, a "Delete" action and the tabs, named in the URL (`?tab=`): "General" (name read-only, description, size against the 256 KiB limit), "Content" (the body in the Markdown editor), "Files" and "Versions". One "Save" SHALL save all tabs as one new version; a field error SHALL open the tab that holds the field.

#### Scenario: Create a skill
- **WHEN** a board member creates skill `release-notes` with a description in the "New skill" modal, then adds `scripts/collect.sh` marked executable on the Files tab and saves
- **THEN** the list shows `release-notes` with its description and the skill has versions 1 and 2

#### Scenario: Error on another tab
- **WHEN** a board member on the Content tab saves a skill whose Files tab holds the path `../x.sh`
- **THEN** the page opens the Files tab with `../x.sh` selected and the error "Use a path inside the skill: no empty, "." or ".." parts." under its path, and nothing is saved

#### Scenario: Version list rows
- **WHEN** a board member opens the Versions tab of `release-notes` at version 4
- **THEN** the rows list versions 4 to 1, newest first, each with author and time, and version 4 is labeled "Current"

### Requirement: Files tab
The Files tab SHALL list the supporting files by path with "Add", and show the selected file's "Path", an "Executable" checkbox and its content with "Remove". The "Executable" checkbox SHALL be hidden for paths ending in `.md`, `.markdown`, `.txt`, `.json`, `.yaml`, `.yml`, `.toml` or `.csv`.

#### Scenario: Markdown reference
- **WHEN** a board member selects `references/style.md`
- **THEN** no "Executable" checkbox is shown

### Requirement: Supporting file editor
Content of `.md` and `.markdown` files SHALL be edited in the Markdown editor of the Content tab. Other files SHALL be edited in the same editor without preview, highlighted by the language of their extension where the editor knows it, as plain text otherwise.

#### Scenario: Shell script
- **WHEN** a board member selects `scripts/collect.sh`
- **THEN** its content is highlighted as shell, the hint names "Shell, from the file extension", and "Executable" is shown

#### Scenario: Markdown file content
- **WHEN** a board member selects `references/style.md`
- **THEN** its content opens in the Markdown editor with Editor, Split and Preview

### Requirement: Delete a skill
The "Delete" action of an instance skill's page SHALL ask for confirmation, list the personas and projects that use the skill, and on confirmation remove its versions and assignments.

#### Scenario: Delete a used skill
- **WHEN** a board member deletes `release-notes`, which persona `linus` and project `DF` use
- **THEN** the confirmation "Delete release-notes?" says "Persona linus and project DF use this skill. Deleting it removes it from them and deletes its versions." and "Runs that already got it keep it until they end.", offers "Keep skill" and "Delete", and after "Delete" the skill and both assignments are gone

### Requirement: Generate a skill description
The description box on the General tab of an instance skill's page SHALL have a button in its lower right corner, labeled "Generate description from the skill content" (wand icon), that runs a `skill-description` minion call with the body currently in the form, saved or not. The answer SHALL replace the text in the description box without saving the skill.

#### Scenario: Description from unsaved content
- **WHEN** the minion is on and a board member changes the body of `release-notes` on the Content tab and presses the button on the General tab
- **THEN** the description box shows a description of the changed body, and the stored skill is unchanged until the board member saves

### Requirement: Skill description button states
While the call of the skill description button runs, the button SHALL show progress and be disabled, and the description box SHALL be read-only. A failed call SHALL show "The factory minion could not write a description. Try again." under the description box and keep the box unchanged. The button SHALL be disabled with an explanation as its tooltip while the minion is off or the body is empty.

#### Scenario: Generate call fails
- **WHEN** the minion's provider is down and a board member presses the button
- **THEN** the error text is shown under the description box and the box keeps its text

#### Scenario: Minion off for skills
- **WHEN** the minion is off and a board member opens the page of `release-notes`
- **THEN** the button is disabled and its tooltip is "The factory minion is off. Turn it on in Settings → Model providers."

#### Scenario: Empty skill content
- **WHEN** the minion is on and the body in the form is empty
- **THEN** the button is disabled and its tooltip is "Write the skill content first: the description is made from it."

### Requirement: Skill changes are audited
Every create, edit and delete of an instance skill SHALL write an audit entry (`skill.create`, `skill.update` with the old and new content, `skill.delete` with the last content). Assignment changes SHALL be part of the audit entry of the persona or project.

#### Scenario: Skill edited
- **WHEN** a board member changes the body of `release-notes`
- **THEN** an audit entry `skill.update` with the old and new body exists

#### Scenario: Skill assigned to a persona
- **WHEN** a board member adds `release-notes` to persona `linus`
- **THEN** the `persona.update` audit entry shows the skill list before and after
