## MODIFIED Requirements

### Requirement: Grouped persona form
The persona's fields SHALL be shown in the groups "Identity", "Agent" and "Commits". The "New persona" modal (and phone sheet) SHALL show all three in this order; on the persona settings page the General tab SHALL show "Identity" and "Agent" and the Commits tab "Commits". Each group SHALL have a heading and SHALL be a region named by it, with a separator between consecutive groups. Grouping SHALL NOT change field names, validation or what saving stores.

#### Scenario: Groups of the New persona modal
- **WHEN** a board member opens "New persona"
- **THEN** "Identity" holds the avatar preview, Display name, Handle, Description and Project, "Agent" holds Harness, Model provider and Model, and "Commits" holds Commit email and "No signing key yet. Save the persona to create it.", with a separator between consecutive groups and none above the first

#### Scenario: Groups of the persona form
- **WHEN** a board member opens the settings page of persona `linus`
- **THEN** General holds "Identity" (avatar preview, Display name, Handle, Description, Project) and "Agent" (Harness, Model provider, Model) with a separator between them, and the Commits tab holds the group "Commits" (requirement "Public key on the persona page" of `commit-signing`)

#### Scenario: Groups are labelled regions
- **WHEN** the persona form is rendered
- **THEN** each group is a region whose accessible name is its heading
