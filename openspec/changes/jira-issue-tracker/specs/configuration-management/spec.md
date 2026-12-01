## MODIFIED Requirements

### Requirement: Grouped project form
The General tab of the project settings page and the new-project form SHALL show their fields in the groups "Project", "Repository", "Sandbox" and "Forge events", in this order, as on the approved PenPot boards ("Projects · settings page, general", "Projects · new project"). Each group SHALL have a heading and SHALL be a region named by it, with a horizontal separator between consecutive groups. Grouping SHALL NOT change field names, validation or what saving stores.

#### Scenario: Groups on the settings page
- **WHEN** a board member opens the settings page of project `DF` on the General tab
- **THEN** "Project" holds Key and Name, "Repository" holds Repository URL, Base branch, Forge credential, Issue tracker URL and Issue tracker credential (in this order), "Sandbox" holds Sandbox image and Adapter command, and "Forge events" holds Wake tasks on reviews and mentions and Persona for tasks from mentions, with a separator between consecutive groups and none above the first

#### Scenario: Groups in the new-project form
- **WHEN** a board member opens "New project"
- **THEN** the form shows the same groups, and Key is editable

#### Scenario: Validation error inside a group
- **WHEN** a project is submitted with an `ssh://` repository URL
- **THEN** the error is shown at Repository URL inside the "Repository" group and the other values are kept

#### Scenario: Groups are labelled regions
- **WHEN** the General tab is rendered
- **THEN** each group is a region whose accessible name is its heading

## ADDED Requirements

### Requirement: Persona for tasks from mentions
The project form SHALL offer "Persona for tasks from mentions": none (the default for new and existing projects) or one persona. Its hint SHALL say that a mention on an issue without an open task starts a task with this persona, gated by "Wake tasks on reviews and mentions". Changes SHALL be audited like other project changes.

#### Scenario: Existing project after the migration
- **WHEN** project `DF` existed before this change
- **THEN** its persona for tasks from mentions is none

#### Scenario: Persona chosen
- **WHEN** a board member sets it to `linus` on `WEB`
- **THEN** it is stored, audited and shown on the next edit

#### Scenario: Create a project with Jira
- **WHEN** a board member submits project `WEB` with repo `https://github.com/acme/web.git`, issue tracker URL `https://acme.atlassian.net/browse/KAN`, issue tracker credential `jira-sa` and persona for tasks from mentions `linus`
- **THEN** the project is stored with all three and the edit form shows them

### Requirement: Issue tracker feedback in the project form
While a board member types the issue tracker URL, the form SHALL show by icon and a one-line hint which integration serves the project's issues (`issue-trackers`, "Issue tracker of a project"): a separate tracker's plugin with the scope it read from the URL, or the forge's issues with the URL used only as a link. When the plugin listing the host did not load, the hint SHALL name that plugin.

#### Scenario: Typing a Jira URL
- **WHEN** a board member enters issue tracker URL `https://acme.atlassian.net/browse/KAN` and `jira` lists `acme.atlassian.net`
- **THEN** the field shows the Jira icon and the hint names the jira integration and Jira project `KAN`

#### Scenario: Tracker URL on an unclaimed host
- **WHEN** a board member enters issue tracker URL `https://jira.example.com/browse/DF` and no plugin lists `jira.example.com`
- **THEN** the hint says the forge's issues are used and the URL only serves as a link

#### Scenario: Jira plugin not loaded
- **WHEN** a board member enters `https://acme.atlassian.net/browse/KAN`, and `jira` lists the host but failed to load
- **THEN** the field shows the generic icon and the hint names `jira` as not loaded
