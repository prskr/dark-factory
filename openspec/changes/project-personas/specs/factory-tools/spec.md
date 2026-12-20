## ADDED Requirements

### Requirement: create_task with a project persona
`create_task` SHALL treat a persona that is not available in the run's project (a project persona of another project, `project-personas`) like an unknown persona: an error result with the same text, and no task created. This SHALL hold also when the persona's project changes while the call runs.

#### Scenario: Persona of another project
- **WHEN** the agent of `DF-19` calls `create_task` with persona `docs-writer`, which belongs to project `WEB`
- **THEN** the result has `is_error: true` with the same text as for an unknown persona, and no task is created

#### Scenario: Persona of the run's project
- **WHEN** the agent of `DF-19` calls `create_task` with persona `df-ops`, which belongs to project `DF`
- **THEN** the task is created in `DF` with persona `df-ops`

## MODIFIED Requirements

### Requirement: list_personas
`list_personas` SHALL return every persona available in the run's project (personas without a project and the personas of that project) with its handle, display name and description, ordered by handle.

#### Scenario: Choosing a reviewer
- **WHEN** personas `linus` ("Linus", description "Rust implementation") and `reviewer` ("Reviewer", empty description) exist and the agent calls `list_personas`
- **THEN** the result lists `linus` with display name "Linus" and its description, then `reviewer` with display name "Reviewer" and an empty description

#### Scenario: Project personas of other projects left out
- **WHEN** personas `linus` (all projects), `df-ops` (`DF`) and `docs-writer` (`WEB`) exist and the agent of a run in `DF` calls `list_personas`
- **THEN** the result lists `df-ops` and `linus`, and not `docs-writer`
