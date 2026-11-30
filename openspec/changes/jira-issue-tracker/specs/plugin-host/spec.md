## MODIFIED Requirements

### Requirement: Outgoing HTTP restricted to allowed hosts
The host SHALL allow outgoing requests only to the host of the plugin instance's API base URL (the route's `apiUrl`, by default scheme and host of the project's repository URL, or of its issue tracker URL for calls to a separate issue tracker), over HTTPS, and SHALL fail other requests with a transport error before any connection is made.

#### Scenario: Request to another host
- **WHEN** the Forgejo plugin for `git.example.org` requests `https://evil.example.com/`
- **THEN** the request fails with a transport error and no connection is opened

#### Scenario: Separate API host
- **WHEN** the route for `github.com` sets `apiUrl: https://api.github.com` and the plugin requests `https://api.github.com/repos/b/y/pulls`
- **THEN** the request is allowed, and a request to `https://github.com/` fails with a transport error

#### Scenario: Jira through the API gateway
- **WHEN** the route for `acme.atlassian.net` sets `apiUrl: https://api.atlassian.com/ex/jira/<cloudId>` and the Jira plugin requests `https://acme.atlassian.net/rest/api/3/myself`
- **THEN** the request fails with a transport error, and requests to `https://api.atlassian.com/ex/jira/<cloudId>/...` are allowed

### Requirement: Credentials injected by the host
The host SHALL set the `Authorization` header on every allowed request from the project's credential for the call (the forge credential, or the issue tracker credential for a separate issue tracker), in the plugin's configured scheme (`authScheme`: `token` → `token <credential>`, the default; `bearer` → `Bearer <credential>`; `basic` → `Basic <base64 of the credential>`), replacing any `Authorization` header set by the plugin. The plugin SHALL never receive the credential value.

#### Scenario: Plugin sets its own header
- **WHEN** a plugin sends `Authorization: Bearer fake`
- **THEN** the upstream receives the host-injected credential instead

#### Scenario: Bearer scheme
- **WHEN** `plugins.github.authScheme` is `bearer`
- **THEN** the upstream receives `Authorization: Bearer <credential>`

#### Scenario: Basic scheme
- **WHEN** `plugins.jira.authScheme` is `basic` and the credential is `bot@acme.com:tok`
- **THEN** the upstream receives `Authorization: Basic Ym90QGFjbWUuY29tOnRvaw==`

#### Scenario: Unknown scheme
- **WHEN** `authScheme` is `digest`
- **THEN** `serve` exits at startup with an error naming the plugin and the value

### Requirement: Capability detection
At load time the host SHALL detect which capability interfaces (`pull-requests`, `issues`, `webhooks`, `ci`) a component exports and SHALL refuse to load components whose imports go beyond world `plugin-base`. World `plugin-base` includes the host interface `webhook-signature`. Every import of world `plugin-base`, including the interfaces it pulls in transitively, SHALL be accepted.

#### Scenario: Forge plugin
- **WHEN** the Forgejo component is loaded
- **THEN** the host reports the capabilities `pull-requests`, `issues`, `webhooks` and `ci`

#### Scenario: Issue tracker plugin
- **WHEN** the Jira component is loaded
- **THEN** the host reports the capabilities `issues` and `webhooks`, and it does not count as a forge plugin for startup

#### Scenario: Plugin importing filesystem
- **WHEN** a component imports `wasi:filesystem/preopens`
- **THEN** loading fails naming the import

#### Scenario: Plugin importing the signature check
- **WHEN** a component imports `webhook-signature`
- **THEN** it loads

#### Scenario: Contract gains an import
- **WHEN** world `plugin-base` imports an interface the host does not accept
- **THEN** the host's test suite fails naming that interface

#### Scenario: Plugin without CI
- **WHEN** a component exports `pull-requests` and `issues` but not `ci`
- **THEN** it loads, and CI tool calls for its projects fail as not supported

### Requirement: Webhook parsing without a project
The host SHALL call `handle-webhook` on an instance without project, credential or allowed hosts, so that every outgoing request fails with a transport error. `whoami` and `author-role` SHALL run on the instance of the event's project for the plugin that sent the event, with that plugin's credential (the forge credential, or the issue tracker credential), like other calls of that plugin.

#### Scenario: Plugin requests the API while parsing
- **WHEN** a plugin sends an HTTP request inside `handle-webhook`
- **THEN** the request fails with a transport error and no connection is opened

#### Scenario: Role lookup of a Jira author
- **WHEN** a Jira mention for project `WEB` is checked against `webhook_wake: members`
- **THEN** `author-role` runs on the Jira plugin with `WEB`'s issue tracker credential, and the GitHub plugin is not called
