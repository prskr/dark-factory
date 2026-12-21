## MODIFIED Requirements

### Requirement: Grouped project form
The General tab of the project settings page and the new-project form SHALL show their fields in the groups "Project", "Repository", "Sandbox" and "Forge events", in this order, as on the approved PenPot boards ("Projects · settings page, general", "Projects · new project"). Each group SHALL have a heading and SHALL be a region named by it, with a horizontal separator between consecutive groups. Grouping SHALL NOT change field names, validation or what saving stores.

#### Scenario: Groups on the settings page
- **WHEN** a board member opens the settings page of project `DF` on the General tab
- **THEN** "Project" holds Key and Name, "Repository" holds Repository URL, Base branch, Forge credential and Issue tracker URL (in this order), "Sandbox" holds Sandbox image, Adapter command and, when shown ("Sandbox profile of a project"), Sandbox profile, and "Forge events" holds Wake tasks on reviews and mentions, with a separator between consecutive groups and none above the first

#### Scenario: Groups in the new-project form
- **WHEN** a board member opens "New project"
- **THEN** the form shows the same groups, and Key is editable

#### Scenario: Validation error inside a group
- **WHEN** a project is submitted with an `ssh://` repository URL
- **THEN** the error is shown at Repository URL inside the "Repository" group and the other values are kept

#### Scenario: Groups are labelled regions
- **WHEN** the General tab is rendered
- **THEN** each group is a region whose accessible name is its heading

### Requirement: Grouped persona form
The persona's fields SHALL be shown in the groups "Identity", "Agent", "Sandbox" (only while "Sandbox profile" is shown) and "Commits". The "New persona" modal (and phone sheet) SHALL show them in this order; on the persona settings page the General tab SHALL show "Identity", "Agent" and "Sandbox", the Commits tab "Commits". Each group SHALL be a region named by its heading, with a separator between consecutive groups. Grouping SHALL NOT change field names, validation or what saving stores.

#### Scenario: Groups of the New persona modal
- **WHEN** a board member opens "New persona" on an instance that configures no sandbox profile
- **THEN** "Identity" holds the avatar preview, Display name, Handle and Description, "Agent" holds Harness, Model provider and Model, and "Commits" holds Commit email and "No signing key yet. Save the persona to create it.", with a separator between consecutive groups and none above the first

#### Scenario: Groups of the persona form
- **WHEN** a board member opens the settings page of persona `linus`, the instance configures no sandbox profile and `linus` stores none
- **THEN** General holds "Identity" (avatar preview, Display name, Handle, Description) and "Agent" (Harness, Model provider, Model) with a separator between them, and the Commits tab holds the group "Commits" (requirement "Public key on the persona page" of `commit-signing`)

#### Scenario: Sandbox group with profiles
- **WHEN** the instance configures sandbox profiles and a board member opens "New persona" or the settings page of `linus`
- **THEN** a group "Sandbox" holding Sandbox profile follows "Agent", in the modal before "Commits" and on the General tab as its last group

#### Scenario: Groups are labelled regions
- **WHEN** the persona form is rendered
- **THEN** each group is a region whose accessible name is its heading

## ADDED Requirements

### Requirement: Sandbox profile of a project
While the instance configures a sandbox profile or the project stores one, the project form SHALL show "Sandbox profile": the row "Instance default" first, then one row per configured profile with name, description and tags, in name order. A new project SHALL use "Instance default". Saving SHALL store the chosen name, or none, audited with old and new value like other project edits.

#### Scenario: Choices shown
- **WHEN** the instance configures `large` (description "x86 pool for builds") and `light` (description "Small arm64 nodes", tags `arm64`, `low-cost`), and a board member opens the form of project `DF`
- **THEN** "Sandbox profile" shows the radio rows "Instance default", `large` with "x86 pool for builds", and `light` with "Small arm64 nodes" and the tags `arm64` and `low-cost`, in this order

#### Scenario: No profiles configured
- **WHEN** the instance configures no sandbox profile and project `DF` stores none
- **THEN** the project form shows no "Sandbox profile" field

#### Scenario: Profile chosen
- **WHEN** a board member saves project `DF` with sandbox profile `light`
- **THEN** `DF` stores `light` and an audit entry records the old value (none) and the new value `light`

#### Scenario: Forged profile name
- **WHEN** the project form of `DF` is submitted with sandbox profile `gpu`, which the instance does not configure and `DF` does not store
- **THEN** the form shows "Choose one of the offered sandbox profiles." at the field and nothing is stored

### Requirement: Sandbox profile of a persona
While the instance configures a sandbox profile or the persona stores one, the persona form SHALL show "Sandbox profile": the row "Project setting" first, then the configured profiles as in "Sandbox profile of a project". The field SHALL say that the persona's profile wins over the project's. Saving SHALL store the chosen name, or none, audited like other persona edits.

#### Scenario: Choices shown
- **WHEN** the instance configures `large` and `light`, and a board member opens the settings page of persona `reviewer`
- **THEN** "Sandbox profile" shows the radio rows "Project setting", `large` and `light`, in this order, with the hint "Wins over the project's sandbox profile."

#### Scenario: Profile chosen
- **WHEN** a board member saves persona `reviewer` with sandbox profile `light`
- **THEN** `reviewer` stores `light` and an audit entry records the old and the new value

#### Scenario: Selection kept when the harness changes
- **WHEN** a board member on the settings page of `reviewer` chooses sandbox profile `light`, then changes the harness, and saves
- **THEN** the "Sandbox profile" row `light` stays selected after the harness change and `reviewer` stores `light`

#### Scenario: Field on a phone
- **WHEN** a board member opens the settings page of `reviewer` at 390 px width on an instance with profiles `large` and `light`
- **THEN** the radio rows with name, description and tags fit without horizontal page scrolling, and each row can be chosen with the keyboard

#### Scenario: Forged profile name
- **WHEN** the persona form of `reviewer` is submitted with sandbox profile `gpu`, which the instance does not configure and `reviewer` does not store
- **THEN** the form shows "Choose one of the offered sandbox profiles." at the field and nothing is stored

### Requirement: Selected sandbox profile not configured
When a project or persona stores a sandbox profile that the instance does not configure, its settings page SHALL show the notice "Sandbox profile not configured" naming the profile and saying that its tasks do not start, and the stored profile SHALL stay selected as a row described as not configured. Saving with that row still selected SHALL keep it and succeed.

#### Scenario: Notice on the project page
- **WHEN** project `DF` stores `large` and the instance no longer configures `large`
- **THEN** the settings page of `DF` shows the notice "Sandbox profile not configured" with "DF uses the sandbox profile large, but the instance configuration does not define it. Tasks of DF whose persona sets no sandbox profile do not start. Choose another sandbox profile and save.", and the row `large` stays selected, described as "Not configured: the instance defines no sandbox profile large."

#### Scenario: Notice on the persona page
- **WHEN** persona `reviewer` stores `light` and the instance no longer configures `light`
- **THEN** the settings page of `reviewer` shows the notice "Sandbox profile not configured" with "Reviewer uses the sandbox profile light, but the instance configuration does not define it. Tasks of Reviewer do not start. Choose another sandbox profile and save.", and the row `light` stays selected, described as not configured

#### Scenario: Other edits saved
- **WHEN** project `DF` stores the removed profile `large` and a board member changes the base branch of `DF` and saves without touching the sandbox profile
- **THEN** the save succeeds, `DF` still stores `large`, and the notice stays

#### Scenario: Unconfigured profile not offered elsewhere
- **WHEN** project `DF` stores the removed profile `large` and a board member opens the form of project `WEB`, which stores none
- **THEN** the "Sandbox profile" field of `WEB` does not offer `large`
