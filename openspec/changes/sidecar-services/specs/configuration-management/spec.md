## MODIFIED Requirements

### Requirement: Project settings tab in the URL
The open tab of the project settings page SHALL be part of the URL as `tab=security`, `tab=egress`, `tab=sidecars` or `tab=integrations`, and left out for General. Opening such a URL SHALL show that tab, choosing a tab SHALL update the URL without a page load, and an unknown or non-permitted value SHALL show General.

#### Scenario: Link to a tab
- **WHEN** an admin opens `/projects/DF?tab=integrations`
- **THEN** the page opens with the Integrations tab open

#### Scenario: Link to the Egress tab
- **WHEN** a board member opens `/projects/DF?tab=egress`
- **THEN** the page opens with the Egress tab open

#### Scenario: Tab not permitted
- **WHEN** a user with only `board-member` opens `/projects/DF?tab=integrations`
- **THEN** the page opens with the General tab open and shows no Integrations tab

#### Scenario: Security tab content
- **WHEN** a board member opens the Security tab of `DF`
- **THEN** it shows the push checks and the hidden paths of `DF`

#### Scenario: Choosing a tab updates the URL
- **WHEN** a board member on `/projects/DF` chooses Security
- **THEN** the URL becomes `/projects/DF?tab=security` without a page load

#### Scenario: Link to the Sidecars tab
- **WHEN** an admin opens `/projects/DF?tab=sidecars`
- **THEN** the page opens with the Sidecars tab open

#### Scenario: Old tab value
- **WHEN** a board member opens `/projects/DF?tab=push-checks`
- **THEN** the page opens with the General tab open


## ADDED Requirements

### Requirement: Sidecars tab
For `admin`, the project settings page SHALL have a Sidecars tab after Egress, without the "Save project" button; other users SHALL NOT see it. It SHALL list the project's sidecars in their order with name, image, ports, an "MCP" badge for MCP sidecars and their effective requests and limits (defaults included), and the sums of their CPU and memory requests and limits. Without sidecars it SHALL show an empty state "No sidecars yet" with an "Add sidecar" action.

#### Scenario: Two sidecars
- **WHEN** an admin opens the Sidecars tab of `DF`, which has sidecars `playwright` (requests `500m`/`1Gi`, limits `2`/`2Gi`) and `postgres` (no resources; chart defaults requests `100m`/`128Mi`, limits `1`/`1Gi`)
- **THEN** both are listed with image and ports, `playwright` has the "MCP" badge, `postgres` shows its values with "instance defaults", the totals read "Total for 2 sidecars", "Requests 600m CPU · 1152Mi" and "Limits 3 CPU · 3Gi", and there is no "Save project" button

#### Scenario: Empty state
- **WHEN** an admin opens the Sidecars tab of a project without sidecars
- **THEN** an empty state "No sidecars yet" explains sidecars and offers "Add sidecar"

#### Scenario: Board member without admin
- **WHEN** a user with only `board-member` opens `/projects/DF?tab=sidecars`
- **THEN** the page opens with the General tab open and shows no Sidecars tab

### Requirement: Sidecar page and list actions
For `admin`, "Add sidecar" SHALL open the sidecar page `/projects/<key>/sidecars/new`, and "Edit" or a sidecar's name SHALL open `/projects/<key>/sidecars/<name>`; the page SHALL have a "Sidecars" back link to the tab. Each add, edit, reorder ("Move up", "Move down") or delete ("Delete", confirmed) SHALL save on its own. Other users SHALL get `403` on these pages.

#### Scenario: Edit from the list
- **WHEN** an admin chooses "Edit" on `playwright` in the Sidecars tab of `DF`
- **THEN** `/projects/DF/sidecars/playwright` opens with the stored values and a "Sidecars" back link

#### Scenario: Sidecar page without admin
- **WHEN** a user with only `board-member` opens `/projects/DF/sidecars/new`
- **THEN** the request is refused with `403`

#### Scenario: Reorder
- **WHEN** an admin chooses "Move up" on `postgres`, listed after `playwright`
- **THEN** the order is stored and later runs start `postgres` first

#### Scenario: Delete a sidecar
- **WHEN** an admin chooses "Delete" on `playwright` and confirms "Delete sidecar playwright?"
- **THEN** `playwright` is removed from the list and task runs created afterwards start without it
