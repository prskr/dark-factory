## ADDED Requirements

### Requirement: Continuation summary strategy of a project
A project SHALL have the setting `continuation_summary` with the values `mechanical` (default) and `minion`, editable by board members in the project form with a one-line explanation of each value and audited like other project edits. When the instance has no factory minion model, the form SHALL offer `minion` only to a project that already stores it, and SHALL then show that the mechanical summary is used until a minion model is set.

#### Scenario: New project
- **WHEN** a board member creates a project without touching the setting
- **THEN** the project has `continuation_summary: mechanical`
- **AND** the select "Continuation summary" showed "Mechanical (default)"

#### Scenario: Opting in
- **WHEN** a minion model is set and a board member sets `continuation_summary` to `minion`
- **THEN** the setting is stored and an audit entry records the old and new value

#### Scenario: Minion not configured
- **WHEN** a board member opens the form of a project with `continuation_summary: mechanical` and no minion model is set
- **THEN** the option "Minion — needs a factory minion model" is disabled
- **AND** the hint ends with "Minion needs a factory minion model under Model providers."

#### Scenario: Minion off
- **WHEN** a board member opens the form of a project with `continuation_summary: minion` and no minion model is set
- **THEN** the option "Minion" stays enabled and selected
- **AND** the form shows below the hint a warning notice with the title "Minion off" and the text "The mechanical summary is used until a factory minion model is set under Model providers."
- **AND** saving the form without changing the select keeps `continuation_summary: minion`

#### Scenario: Minion on
- **WHEN** a board member opens the form of a project and a minion model is set
- **THEN** both options are enabled and the form shows no "Minion off" notice

### Requirement: Continuation summary field in the project form
The project form SHALL show the setting as the select "Continuation summary" in a group "Agent runs", the last group of the General tab (after "Forge events"), with the options "Mechanical (default)" and "Minion" and the hint "Used when a new run cannot resume the agent's session. Mechanical: built from the transcript, no model call. Minion: the factory minion rewrites it after each run and receives the transcript."

#### Scenario: Field on the settings page
- **WHEN** a board member opens the General tab of a project's settings page
- **THEN** the last group is "Agent runs" with the select "Continuation summary", its two options and the hint

#### Scenario: Field in the new-project form
- **WHEN** a board member opens "New project"
- **THEN** the form shows the group "Agent runs" with "Mechanical (default)" selected
