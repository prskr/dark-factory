# Spec Delta

## ADDED Requirements

### Requirement: Settings tab of a project in the URL
The open tab of the project settings page SHALL be part of the URL as `tab=<name>` (for example `tab=security`, `tab=egress`, `tab=integrations`), and left out for General. Opening such a URL SHALL show that tab, read-only when the user may not change it; choosing a tab SHALL update the URL without a page load, and an unknown value SHALL show General.

#### Scenario: Link to a tab
- **WHEN** an admin opens `/projects/DF?tab=integrations`
- **THEN** the page opens with the Integrations tab open

#### Scenario: Link to the Egress tab
- **WHEN** a board member opens `/projects/DF?tab=egress`
- **THEN** the page opens with the Egress tab open

#### Scenario: Link to a tab the user may only read
- **WHEN** a user with only `board-member` opens `/projects/DF?tab=integrations`
- **THEN** the page opens with the Integrations tab open and read-only

#### Scenario: Security tab content
- **WHEN** a board member opens the Security tab of `DF`
- **THEN** it shows the push checks and the hidden paths of `DF`

#### Scenario: Choosing a tab updates the URL
- **WHEN** a board member on `/projects/DF` chooses Security
- **THEN** the URL becomes `/projects/DF?tab=security` without a page load

#### Scenario: Old tab value
- **WHEN** a board member opens `/projects/DF?tab=push-checks`
- **THEN** the page opens with the General tab open

## REMOVED Requirements

### Requirement: Project settings tab in the URL
**Reason**: Every tab of the page can be read by everyone who may open the page, so no tab value is "not permitted" any more.
**Migration**: "Settings tab of a project in the URL" keeps all other behavior.

## MODIFIED Requirements

### Requirement: Project settings page
Each project SHALL have a settings page at `/projects/{key}` (settings area from 768 px, full page below) with a back link to the project list, name, key, forge icon and the tabs General, Security, Egress (see `egress-allowlist`) and Integrations, as on the approved PenPot board. General and Security share one "Save project" button, shown with `project:manage`; the Egress tab SHALL NOT show it. The project list's name and edit action SHALL link to the page; an unknown key SHALL answer `404`.

#### Scenario: Open a project from the list
- **WHEN** a board member at 1440 px width chooses the edit action of project `DF` on `/projects`
- **THEN** `/projects/DF` opens as a page with the settings sidebar marking Projects, the header "Dark Factory" with key `DF`, and the General tab open

#### Scenario: Unknown project
- **WHEN** `/projects/NOPE` is opened
- **THEN** the response is `404`

#### Scenario: Page on a phone
- **WHEN** a board member opens `/projects/DF` at 390 px width
- **THEN** the page shows the back link, the header and the tabs without a settings sidebar and without horizontal page scrolling

#### Scenario: Egress tab without save button
- **WHEN** a board member opens the Egress tab of `DF`
- **THEN** the project's egress rules are shown and no "Save project" button

#### Scenario: Page of a controller
- **WHEN** a user with only `controller` opens `/projects/DF`
- **THEN** every tab can be opened, no tab shows a save button, and the General tab says "Read-only: changing project settings needs the permission `project:manage`."
