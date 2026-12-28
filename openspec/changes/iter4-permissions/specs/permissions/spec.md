# Spec Delta

## Purpose

Decides what a signed-in human may see and do: a fixed vocabulary of permissions, roles that map to them, one check for every page and action, and how the UI presents what is not permitted. Later changes use the same vocabulary for agents.

## ADDED Requirements

### Requirement: One permission check
Every page, action and live stream behind the login SHALL be allowed or refused by one check of who acts, the permission and the resource (the instance or a project). A signed-in user SHALL have the union of the permissions of their roles, in every project alike. A route that declares no permission SHALL be refused. The check SHALL refuse every principal that is not a human.

#### Scenario: Union of roles
- **WHEN** a user with `board-member` and `admin` creates a task and then a model provider
- **THEN** both are stored

#### Scenario: Admin without board member
- **WHEN** a user with only `admin` requests the new-task form
- **THEN** the response is 403 with a page naming the missing permission `task:create`

#### Scenario: Request that bypasses the UI
- **WHEN** a user with only `controller` posts a new task directly to `/tasks`
- **THEN** the response is 403 and no task is created

#### Scenario: Route without a declaration
- **WHEN** a route behind the login declares no permission and a user with every permission requests it
- **THEN** the response is 403 and the control plane log has an error naming the route

#### Scenario: Agent principal
- **WHEN** the check is asked whether the agent of `DF-7` has `skill:manage`
- **THEN** it answers no

### Requirement: Read permissions
`task:read` SHALL open tasks, chats, transcripts, artifacts, requests and network traffic. `config:read` SHALL open projects with every settings tab, image builds, personas, skills, model providers, credential references, MCP servers, egress rules, routines, memories and event subscriptions. Neither SHALL reveal a secret value.

#### Scenario: Controller reads a transcript
- **WHEN** a user with only `controller` opens task `DF-7` while its run is active
- **THEN** the transcript is shown and updates live

#### Scenario: Controller reads the settings
- **WHEN** a user with only `controller` opens the pages of the settings sidebar one after the other
- **THEN** each page is shown with its entries

#### Scenario: No read permission
- **WHEN** a custom role has only `config:read` and its user opens `/tasks`
- **THEN** the response is 403 with a page naming the missing permission `task:read`

### Requirement: Work permissions
`task:create` SHALL allow creating tasks and chats; `task:operate` every other action on them (messages, title, stop, interrupt, cancel, done, archive, workspace reset); `approval:decide` answering questions and deciding approval requests; `memory:manage` creating, changing, deleting and pinning memories and the project's memory switch; `routine:manage` creating, changing, deleting and firing routines.

#### Scenario: Board member works on a task
- **WHEN** a user with only `board-member` creates a task, sends a message to its agent and answers its question
- **THEN** all three succeed

#### Scenario: Role that only decides
- **WHEN** a custom role has `task:read` and `approval:decide` and its user posts a message to `DF-7`
- **THEN** the response is 403 with a page naming the missing permission `task:operate`

### Requirement: Project permissions
`project:manage` SHALL allow editing a project's settings and starting and cancelling its image builds. Creating a project and changing its repository URL, its forge credential or a setting of the "Security" tab SHALL need `project:secure` in addition. A save that changes such a setting without `project:secure` SHALL be refused as a whole; a save that leaves these settings out or unchanged SHALL NOT be refused for them.

#### Scenario: Board member edits a project
- **WHEN** a user with only `board-member` changes the base branch of `DF` and saves
- **THEN** the base branch is stored, and the repository URL, the forge credential and the push policy are unchanged

#### Scenario: Board member changes the repository URL
- **WHEN** a user with only `board-member` posts the settings of `DF` with the repository URL `https://git.other.example/x/y.git` and another base branch
- **THEN** the response is 403 naming `project:secure`, nothing is stored, and the gateway sends the forge credential only to the stored host

#### Scenario: Board member turns off the secret scan
- **WHEN** a user with only `board-member` posts the settings of `DF` with another secret scan mode
- **THEN** the response is 403 naming `project:secure` and nothing is stored

#### Scenario: Board member creates a project
- **WHEN** a user with only `board-member` posts a new project
- **THEN** the response is 403 naming `project:secure` and no project is created

#### Scenario: Admin creates a project
- **WHEN** a user with only `admin` creates project `DF` with a repository URL and a forge credential
- **THEN** the project is stored

### Requirement: Instance configuration permissions
Changing the instance configuration in the UI SHALL need the permission of its area: `persona:manage` (personas and signing keys), `skill:manage`, `provider:manage` (model providers and the factory minion), `credential:manage` (credential references, connect and disconnect), `egress:manage` (egress rules of the instance), `mcp:manage` (MCP servers and their enablement per project) and `subscription:manage` (event subscriptions of a project).

#### Scenario: Board member edits a persona
- **WHEN** a user with only `board-member` posts a new system prompt for persona `linus`
- **THEN** the response is 403 naming `persona:manage` and the prompt is unchanged

#### Scenario: Admin manages a credential reference
- **WHEN** a user with only `admin` creates credential reference `forge-bot`
- **THEN** it is stored, and the audit entry has the roles `[admin]`

### Requirement: Permission to read a secret
Showing or copying a secret value that Dark Factory generated SHALL need `secret:read`. Today this is the incoming webhook secret of a project.

#### Scenario: Controller requests the webhook secret
- **WHEN** a user with only `controller` requests `/projects/DF/webhook-secret`
- **THEN** the response is 403 naming `secret:read`, and the "Integrations" tab offers neither "Show secret" nor "Copy secret"

### Requirement: Default roles
By default `controller` SHALL have `task:read` and `config:read`; `board-member` those and `task:create`, `task:operate`, `approval:decide`, `memory:manage`, `routine:manage` and `project:manage`; `admin` the two read permissions, `project:manage`, `project:secure`, `secret:read` and every permission of "Instance configuration permissions". A role name without a mapping SHALL grant nothing.

#### Scenario: Controller changes nothing
- **WHEN** a user with only `controller` sends every state-changing request of the UI, except logging out and Markdown previews
- **THEN** each response is 403 and nothing changes

#### Scenario: Unknown role in the token
- **WHEN** a token carries the roles `offline_access` and `controller`
- **THEN** the user has exactly the permissions of `controller`

#### Scenario: No role with permissions
- **WHEN** a user whose roles grant no permission logs in
- **THEN** every page responds 403 with "Your account has no role that gives access to Dark Factory." and a log-out action

### Requirement: Roles in the instance configuration
The instance configuration `auth.rolePermissions` (Helm `oidc.rolePermissions`) SHALL map role names to lists of permissions. A listed role SHALL have exactly the listed permissions, instead of its defaults; a role that is not listed SHALL keep its defaults; any other name SHALL define a custom role. An empty list SHALL take every permission from the role.

#### Scenario: Default role replaced
- **WHEN** `rolePermissions` has `board-member: [task:read, task:create]` and a user with only `board-member` tries to cancel a task
- **THEN** the response is 403 naming `task:operate`, while a user with `admin` keeps the default permissions of `admin`

#### Scenario: Custom role
- **WHEN** `rolePermissions` has `release-manager: [task:read, approval:decide]` and a user's token has only the role `release-manager`
- **THEN** the user can open the inbox and approve a request, and cannot open the personas page

#### Scenario: Role switched off
- **WHEN** `rolePermissions` has `controller: []` and a user with only `controller` opens `/tasks`
- **THEN** the response is 403

#### Scenario: Helm value
- **WHEN** the chart is rendered with `oidc.rolePermissions.release-manager: [task:read]`
- **THEN** the instance configuration has `auth.rolePermissions` with that role and list

### Requirement: Invalid permission names stop the startup
A permission name in `auth.rolePermissions` that does not exist SHALL stop the startup with an error that names the role, the unknown permission and the valid names.

#### Scenario: Typing error
- **WHEN** `rolePermissions` has `board-member: [task:raed]`
- **THEN** startup fails with an error naming `board-member` and `task:raed` and listing the valid permissions

### Requirement: Refusals name the permission
A refused page or action SHALL answer 403 and say "Your account lacks the permission `<name>`.", as a page or, for an htmx request, as a toast. Each refusal SHALL be logged with the user id, the permission and the route, without form content.

#### Scenario: Refused action from an open page
- **WHEN** a user with `board-member` and `controller` loses `board-member` at the provider, the token is refreshed, and the user sends a message from a page that is still open
- **THEN** a toast says "Your account lacks the permission `task:operate`.", the message is not stored, and the log has the refusal without the message text

### Requirement: Actions without permission are not shown
The UI SHALL NOT show a button, menu entry, message input or form link whose action the user may not use, on every page and in live updates, also where another requirement lists the action. Navigation entries SHALL be shown only for pages the user may open.

#### Scenario: Task page of a controller
- **WHEN** a user with only `controller` opens `DF-7`, whose run is active, at 1440 px and at 390 px width
- **THEN** the page shows the transcript and the details, and no message input, stop, interrupt, rename or new-task action

#### Scenario: Settings list of a board member
- **WHEN** a user with only `board-member` opens the personas page
- **THEN** the personas are listed without "New persona", and each can be opened

#### Scenario: Navigation of a custom role
- **WHEN** a custom role has only `task:read` and its user opens `/tasks`
- **THEN** the navigation has no "Settings" and no "Routines"

#### Scenario: Live update keeps the rule
- **WHEN** an agent raises a request while a user with only `controller` has the inbox open
- **THEN** the new card appears without decision buttons

### Requirement: Read-only settings
A settings form the user may read but not save SHALL be shown with its fields disabled, without a save button, and with one line above it: "Read-only: changing <what> needs the permission `<name>`." In a form of which only some fields are locked, the locked fields SHALL be disabled and carry this line instead. Tabs and links SHALL keep working.

#### Scenario: Controller opens a persona
- **WHEN** a user with only `controller` opens persona `linus`
- **THEN** the form shows its values in disabled fields, no "Save" button, and "Read-only: changing personas needs the permission `persona:manage`."

#### Scenario: Board member opens the project settings
- **WHEN** a user with only `board-member` opens `/projects/DF`
- **THEN** the base branch can be edited, the repository URL and the forge credential are disabled with a line naming `project:secure`, and the "Security" tab is read-only with the same line

#### Scenario: Switching tabs read-only
- **WHEN** a user with only `controller` opens `/projects/DF` and chooses the tab "Security"
- **THEN** the tab opens and shows the push policy read-only

### Requirement: Permissions decide over actor words
Where another specification names a board member, an admin or a user as the one who performs an action, the permission this specification assigns to the action SHALL decide who may perform it.

#### Scenario: Action described for board members
- **WHEN** a specification says that a board member rotates a persona's signing key, and a user with only `board-member` requests the rotation
- **THEN** the response is 403 naming `persona:manage` and the key is unchanged
