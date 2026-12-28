# Spec Delta

## ADDED Requirements

### Requirement: Integrations tab
The project settings page SHALL have the tab "Integrations" after "General", "Security" and "Egress". It SHALL hold two groups, each with a heading and separated by a horizontal line: "Lifecycle events" first (the project subscriptions and the public key), then "Incoming webhook" (`forge-webhooks`). Without `subscription:manage` the tab SHALL be read-only and SHALL show only the scheme and host of a subscription URL, because its path or query can hold a token.

#### Scenario: Groups of the Integrations tab
- **WHEN** an admin opens the "Integrations" tab of project `DF`
- **THEN** the tab shows the heading "Lifecycle events" with the subscriptions, a horizontal separator, and the heading "Incoming webhook"

#### Scenario: Integrations tab of a board member
- **WHEN** a user with only `board-member` opens the "Integrations" tab of `DF`, which has a subscription to `https://hooks.example.org/df/s3cr3t`
- **THEN** the tab shows `https://hooks.example.org` with its event types, no action to create, edit or delete a subscription, and the response does not contain `s3cr3t`

## MODIFIED Requirements

### Requirement: Project subscriptions
A user with `subscription:manage` (an admin) SHALL be able to create, edit and delete subscriptions of a project in the "Lifecycle events" group of the "Integrations" tab on the project's settings page, each with a URL and a list of event types. A project subscription SHALL receive only events of its project.

#### Scenario: Project receiver is scoped
- **WHEN** project `DF` has a subscription and a sandbox is provisioned in project `WEB`
- **THEN** the `DF` subscription receives no event for it

#### Scenario: Board member without admin
- **WHEN** a user with only `board-member` requests the edit form of a subscription of project `DF` or posts a change of one
- **THEN** the answer is 403 naming `subscription:manage` and nothing changes

## REMOVED Requirements

### Requirement: Lifecycle events tab position
**Reason**: The tab "Integrations" is shown to every user who may read the project settings, read-only without `subscription:manage`; the requirement hid it from users without `admin`.
**Migration**: "Integrations tab" holds the groups and the order of the tab.
