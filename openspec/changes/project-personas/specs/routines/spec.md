## MODIFIED Requirements

### Requirement: Routine definition
Board members SHALL create, edit and delete routines. A routine SHALL have a project, a name unique within that project, a persona available in that project (`project-personas`), a non-empty prompt, a schedule (a cron expression with exactly five fields: minute, hour, day of month, month, day of week), an IANA timezone (default `UTC`) and an enabled flag (default on). Deleting a routine SHALL NOT change tasks it created.

#### Scenario: Create a routine
- **WHEN** a board member saves routine "Nightly deps" in project `DF` with persona "CEO", a prompt, schedule `0 2 * * *` and timezone `Europe/Berlin`
- **THEN** the routine is stored enabled and appears on the routines page

#### Scenario: Duplicate name in a project
- **WHEN** project `DF` has routine "Nightly deps" and another routine with that name is saved in `DF`
- **THEN** the form shows a validation error at the name and nothing is stored

#### Scenario: Same name in another project
- **WHEN** project `OPS` gets a routine "Nightly deps" while `DF` has one
- **THEN** both are stored

#### Scenario: Deleted routine
- **WHEN** a board member deletes "Nightly deps", which created `DF-41`, and confirms with Delete in the dialog "Delete Nightly deps?" (actions Keep routine and Delete)
- **THEN** the routine is gone and `DF-41` is unchanged

#### Scenario: Persona picker of the routine form
- **WHEN** a board member chooses project `DF` in the form of a new routine and personas `linus` (all projects), `df-ops` (`DF`) and `docs-writer` (`WEB`) exist
- **THEN** the persona choices are `df-ops` and `linus`, and not `docs-writer`
