# Spec Delta

## ADDED Requirements

### Requirement: Board alerts on every page
Every authenticated full page SHALL show the open board alerts in one banner at the top of the main content, on phones and desktops, in the failed tone with an icon and a link to where a board member acts on them. The banner SHALL be announced as an alert, SHALL have no "Dismiss" button, and SHALL disappear only when no alert is open. Without open alerts the page SHALL contain no banner.

#### Scenario: Banner on a phone
- **WHEN** a credential needs authorization and a board member opens the task list at 390 px width
- **THEN** the banner is above the list, inside the viewport without horizontal scrolling, and its link is at least 44 px high

#### Scenario: Banner announced
- **WHEN** a page with an open alert loads
- **THEN** the banner has `role="alert"` and its text names what needs a person

#### Scenario: No alert
- **WHEN** no alert is open
- **THEN** the page has no banner and no empty alert region
