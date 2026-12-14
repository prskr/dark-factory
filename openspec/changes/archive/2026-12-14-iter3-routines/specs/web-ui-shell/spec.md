# Spec Delta

## MODIFIED Requirements

### Requirement: Desktop navigation rail
At widths of 768 px and more, every authenticated page SHALL show a navigation rail with the logo, a new-task action, links to Chats, Tasks, Requests, Routines and Network traffic, and at its bottom a Settings link above the signed-in board member's avatar that opens the profile menu. The links SHALL show icons only; each section's name SHALL be its accessible name and its tooltip. The current section SHALL be marked visually with a bar at the rail's edge and with `aria-current`.

#### Scenario: Rail on the task page
- **WHEN** a board member opens `/tasks` at 1440 px width
- **THEN** the rail shows the new-task action, Chats, Tasks marked as current, Requests, Routines, Network traffic, Settings and the avatar, and no links to Projects, Personas, Credentials, Model providers or Egress rules and no separate log-out button

#### Scenario: Settings current on a settings page
- **WHEN** a board member opens `/credentials` at 1440 px width
- **THEN** the rail marks Settings as current

#### Scenario: Settings current on the projects page
- **WHEN** a board member opens `/projects` at 1440 px width
- **THEN** the rail marks Settings as current

#### Scenario: Rail on the chat page
- **WHEN** a board member opens `/chats` at 1440 px width
- **THEN** the rail shows Chats above Tasks, marked as current

#### Scenario: Rail on the routines page
- **WHEN** a board member opens `/routines` at 1440 px width
- **THEN** the rail shows Routines below Requests, marked as current

#### Scenario: Section names as tooltips
- **WHEN** the rail is rendered
- **THEN** no section name is shown as visible text, and each section link has its name as accessible name and title

#### Scenario: Rail in a split-screen window
- **WHEN** a board member opens `/tasks` at 900 px width
- **THEN** the rail is shown and no bottom bar

#### Scenario: Log out from the rail
- **WHEN** a board member at 1440 px width activates the avatar on the rail and chooses Log out
- **THEN** the session ends and the browser leaves the UI

### Requirement: Phone bottom bar
Below 768 px, every authenticated page SHALL show a bottom bar instead of the rail. The bar SHALL hold only navigation entries across its full width, in this order: Requests (with the pending count), Tasks, Chats, Routines and Projects. Chats SHALL sit in the middle and be slightly larger than the other entries, which SHALL have equal widths. Neither the bottom bar nor the floating create button SHALL appear while a task's or a chat's transcript is shown; its message input takes the place.

#### Scenario: Task list on a phone
- **WHEN** the task list is opened at 390 px width
- **THEN** a bottom bar with Requests, Tasks, Chats, Routines and Projects, in this order, is shown, a floating button "New task" sits above it at the bottom right, and no rail is shown

#### Scenario: Chat list on a phone
- **WHEN** the chat list is opened at 390 px width
- **THEN** the bottom bar marks Chats as current and the floating button is "New chat"

#### Scenario: Entries evenly distributed
- **WHEN** the bottom bar is rendered at 390 px width
- **THEN** Chats is wider than the other entries, the others have equal widths, and the bar contains no create action

#### Scenario: Routines on a phone
- **WHEN** `/routines` is opened at 390 px width
- **THEN** the bottom bar marks Routines as current

#### Scenario: Transcript on a phone
- **WHEN** a task is opened at 390 px width
- **THEN** neither the bottom bar nor the floating button is shown and the message input sits at the bottom of the screen

### Requirement: Phone create button
The create action SHALL be a round floating button above the bottom bar at the bottom right, with an icon and the accessible name of what it creates: it SHALL create what the current screen lists, a chat on the Chats screen ("New chat"), a project on the Projects screen ("New project"), a routine on the Routines screen ("New routine") and a task everywhere else ("New task"). The floating button SHALL NOT cover the last item of a list scrolled to its end, and sheets and dialogs SHALL cover it.

#### Scenario: Projects on a phone
- **WHEN** the Projects screen is opened at 390 px width
- **THEN** the bottom bar marks Projects as current and the floating button reads "New project"

#### Scenario: New routine on a phone
- **WHEN** the Routines screen is opened at 390 px width
- **THEN** the floating button reads "New routine", opens the routine form as a full-height sheet, and the page header shows no second New routine button

#### Scenario: Last row stays reachable
- **WHEN** a list taller than the screen is scrolled to its end at 390 px width
- **THEN** the bottom edge of its last row sits above the floating button, and every part of that row, including its actions, can be scrolled into view without the button or the bar covering it (a row taller than the screen, such as a long request card, is not required to fit at once)
