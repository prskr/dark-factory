## ADDED Requirements

### Requirement: Project of a persona
A persona SHALL have an optional project. Without one it SHALL be available in every project; with one (a project persona) only in that project. The persona form SHALL show the field "Project" in the group "Identity" with "All projects" first, then the projects by key; a new persona's form SHALL start on "All projects", and personas that existed before this setting SHALL have no project. Changes SHALL be audited with old and new value.

#### Scenario: Create a project persona
- **WHEN** a board member creates persona `docs-writer` with project `WEB`
- **THEN** `docs-writer` is stored with project `WEB` and the audit entry names `WEB`

#### Scenario: Existing persona after the upgrade
- **WHEN** persona `linus` existed before this setting
- **THEN** its "Project" field shows "All projects"

#### Scenario: Choices of the field
- **WHEN** projects `DF` and `WEB` exist and a board member opens the form of persona `linus`
- **THEN** "Project" offers "All projects", `DF` and `WEB`, in this order

### Requirement: Persona available in a project
Every task, chat and routine SHALL have a persona available in its project. Creating one with a persona that belongs to another project SHALL fail and create nothing, whatever path creates it (task composer, new chat, routine form, routine firing, agent tools).

#### Scenario: Task with a persona of another project refused
- **WHEN** a task in project `DF` is created with persona `docs-writer` of project `WEB` through any path
- **THEN** no task is created

#### Scenario: Instance-wide persona
- **WHEN** a task in project `DF` is created with persona `linus`, which has no project
- **THEN** the task is created

#### Scenario: Purpose persona in every project
- **WHEN** persona `researcher` has no project and board members create tasks of `researcher` in `DF` and in `WEB`
- **THEN** both tasks are created

#### Scenario: Routine with a persona of another project
- **WHEN** a board member saves routine "Nightly docs" in project `DF` with persona `docs-writer` of project `WEB`
- **THEN** the form shows "Choose a persona available in DF." at the persona field and nothing is stored

### Requirement: Persona pickers follow the project
The new-task composer, the new chat dialog, the routine form and the persona choice of a project's Memory tab SHALL offer and accept only the personas available in their project. When the project of the composer or of a new routine changes, the form SHALL offer that project's personas and clear a chosen persona that is not available there. Existing memories SHALL stay listed.

#### Scenario: Composer for DF
- **WHEN** personas `linus` (all projects), `docs-writer` (`WEB`) and `df-ops` (`DF`) exist and a board member opens the composer with project `DF`
- **THEN** the assignee choices are `df-ops` and `linus`, and not `docs-writer`

#### Scenario: Project switched in the composer
- **WHEN** a board member chose project `DF` and persona `df-ops`, then switches the project to `WEB`
- **THEN** the assignee choices are `docs-writer` and `linus`, and no assignee is chosen

#### Scenario: Forged composer submission
- **WHEN** the composer is submitted for project `DF` with the id of `docs-writer`
- **THEN** the composer stays open with "Choose a persona available in DF." at the assignee and the entered values kept, and no task is created

#### Scenario: Project switched in the routine form
- **WHEN** a board member chose project `DF` and persona `df-ops` in the form of a new routine, then switches the project to `WEB`
- **THEN** the persona choices are `docs-writer` and `linus`, and no persona is chosen

#### Scenario: Remembered assignee of another project
- **WHEN** the composer remembers project `DF` and assignee `df-ops`, and opens preselected with project `WEB`
- **THEN** no assignee is preselected, because `df-ops` is not offered in `WEB`

#### Scenario: Memory of a persona
- **WHEN** a board member adds a persona memory on the Memory tab of `DF`
- **THEN** the persona choices are `df-ops` and `linus`, and a submission with the id of `docs-writer` is refused at the field with nothing stored

### Requirement: Changing the project of a persona
Setting a persona's project SHALL be refused while a task, chat or routine of another project has the persona; the form SHALL name those projects and store nothing. Setting it back to "All projects" SHALL always succeed.

#### Scenario: Persona used in another project
- **WHEN** persona `linus` has tasks in `DF` and a chat in `WEB`, and a board member sets its project to `DF`
- **THEN** the form shows "linus has tasks, chats or routines in WEB. Only a persona used in DF alone can belong to DF." at the field "Project" and nothing is stored

#### Scenario: Persona used in one project only
- **WHEN** persona `df-ops` has tasks and a routine in `DF` only and a board member sets its project to `DF`
- **THEN** `df-ops` is stored with project `DF`

#### Scenario: Back to all projects
- **WHEN** a board member sets the project of `docs-writer` (`WEB`) to "All projects"
- **THEN** the change is stored and `docs-writer` is available in every project

### Requirement: Project personas in the persona list
The persona list SHALL show each project persona's card with its project key as a chip next to the handle; instance-wide personas SHALL have no chip.

#### Scenario: Card of a project persona
- **WHEN** a board member opens the persona list and `docs-writer` belongs to `WEB`
- **THEN** the card of `docs-writer` shows the chip `WEB` next to the handle, and the card of `linus` shows none
