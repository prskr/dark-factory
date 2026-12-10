# Spec Delta

## ADDED Requirements

### Requirement: Persona skills
The persona page SHALL have a "Skills" tab (`?tab=skills`, after "Commits") listing every instance skill as a checkbox and every built-in skill that applies to every run as checked and disabled with the hint "every run". "Save persona" SHALL store the checked instance skills as the persona's skills.

#### Scenario: Assign a skill to a persona
- **WHEN** a board member checks `release-notes` in the "Skills" tab of persona `linus` and saves
- **THEN** `linus` has skill `release-notes` and the next run of `linus` gets it

#### Scenario: Basics cannot be removed
- **WHEN** a board member opens the "Skills" tab of a persona
- **THEN** the tab says "Every run of this persona gets the checked skills, together with the skills of the task's project.", and `dark-factory-basics` is shown checked with the hint "every run" and cannot be unchecked

### Requirement: Project skills
The project settings page SHALL have a "Skills" tab (`?tab=skills`, after "MCP servers") listing every instance skill as a checkbox with its description, below the text "Every run of a task in this project gets the checked skills, whatever its persona. Built-in skills reach every run." Saving the page SHALL store the checked skills as the project's skills.

#### Scenario: Assign a skill to a project
- **WHEN** a board member checks `deploy-checks` in the "Skills" tab of project `DF` and saves
- **THEN** every following run of a `DF` task, whatever its persona, gets `deploy-checks`

## MODIFIED Requirements

### Requirement: Optional system prompt
A persona's system prompt SHALL be optional: saving a persona with an empty system prompt SHALL succeed, on create and on the settings page. A run of such a persona SHALL start without a system prompt file of the persona, so its harness runs with its defaults (the Skills section and the sandbox section of the instructions file still apply where there is one).

#### Scenario: Create without a prompt
- **WHEN** a board member creates persona `linus` in the "New persona" modal with display name, handle, commit email, harness, model provider and model only
- **THEN** the persona is stored with an empty system prompt and no validation error is shown

#### Scenario: Prompt cleared
- **WHEN** a board member clears the system prompt of `linus` on the settings page and saves
- **THEN** the persona is saved with an empty system prompt
