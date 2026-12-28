# Design

## Context

See `proposal.md` for the motivation. What exists today:

- Roles come from the ID token (`auth.rolesClaim`) at login and refresh and live in the session (`SessionUser.roles`, `crates/df-web/src/auth/mod.rs`). Long-lived streams end when the token is due for refresh, so a changed role takes effect then.
- `require_board_member` wraps every page router (`crates/df-web/src/lib.rs`). `require_admin` is a route layer in `config_pages/mcp_servers.rs`, `project_subscriptions.rs` and `project_webhook.rs`. `CurrentUser::has_role` decides rendering in `config_pages.rs` (`Editing::of`) and `config_pages/credential_detail.rs`.
- `df_db::requests::decide` says "the caller checked `approval:decide`"; no caller checks anything beyond the login. The roles are written to the audit entry only.
- `credential_fits` (`crates/df-core/src/routing.rs`) accepts a token credential for every forge route. The repository URL of a project therefore decides which host receives the token.
- There is no human entry point other than the session UI: no API, no bearer tokens.

Constraints: ADR-0011 (one vocabulary, one check, defaults in code, override in the instance configuration), ADR-0013 (one tenant, no tenant scoping), ADR-0035 (the inbox and the task page work on a phone).

## Goals / Non-Goals

**Goals:**
- One place answers "may this principal do this", and one place lists which route needs what.
- Forgetting the permission of a new route fails closed.
- The vocabulary can be used for agents without renaming anything.

**Non-Goals:**
- Permission modes, ceiling and grants of agents (Kaneo DF-29, next change of the series), tool grants (Kaneo DF-28).
- Roles per project, a policy engine: rejected for now (ADR-0011, ADR-0013).
- API authentication (Kaneo DF-217).

## Decisions

D1 to D7 were decided by Peter Kurfer between 2026-12-16 and 2026-12-22. D8 to D13 follow from them or are technical choices of this proposal.

### D1: Three independent roles, union of permissions

`controller`, `board-member` and `admin` do not contain each other. A user has the union of the permissions of all their roles. A person who works with tasks and configures the instance gets both `board-member` and `admin`.

- Stacked roles (`admin` ⊃ `board-member` ⊃ `controller`): easier to assign, but no admin who must not decide approvals. Rejected.
- Today's split plus `controller`: least change, but credentials and agent configuration stay with every board member, against ADR-0011. Rejected.

### D2: One permission per area and verb

| Permission | Allows | `controller` | `board-member` | `admin` |
|---|---|---|---|---|
| `task:read` | tasks, chats, transcripts, artifacts, requests, network traffic | x | x | x |
| `config:read` | projects with every tab, image builds, personas, skills, providers, credential references, MCP servers, egress rules, routines, memories, subscriptions | x | x | x |
| `task:create` | create tasks and chats | | x | |
| `task:operate` | messages, title, stop, interrupt, cancel, done, archive, reset workspace | | x | |
| `approval:decide` | answer questions, decide approval requests | | x | |
| `memory:manage` | memories, pinning, undo, the memory switch of a project | | x | |
| `routine:manage` | routines, Run now | | x | |
| `project:manage` | project settings, skills of a project, image builds, egress rules of a project and its tasks | | x | x |
| `project:secure` | create a project; repository URL, forge credential, "Security" tab | | | x |
| `persona:manage` | personas, their skills, signing keys | | | x |
| `skill:manage` | instance skills | | | x |
| `provider:manage` | model providers, factory minion | | | x |
| `credential:manage` | credential references, connect, disconnect | | | x |
| `egress:manage` | allow rules of the instance, deny rules, "Make global" | | | x |
| `mcp:manage` | MCP servers, enablement per project | | | x |
| `subscription:manage` | event subscriptions of a project | | | x |
| `secret:read` | show the incoming webhook secret | | | x |

A `manage` permission does not contain the read permission: a role needs both, and all default roles have both reads. A permission exists only when something checks it: `audit:read` comes with the audit log page (Kaneo DF-30).

- One permission per action (about 60 names): finest control for agents, but a long list to map and to override. Rejected.
- Four coarse permissions: cannot say "agents may manage skills but not personas". Rejected.

### D3: A role in the configuration replaces its default list

```yaml
# Helm
oidc:
  rolePermissions:
    board-member: [task:read, config:read, task:create, task:operate, approval:decide]
    release-manager: [task:read, approval:decide]   # custom role
```

The chart renders it as `auth.rolePermissions`. A listed role has exactly the listed permissions; roles that are not listed keep the defaults; every other name is a custom role. An unknown permission name stops the startup. The whole rights of a role stand in one place. The price: an overridden role does not get permissions that a later version adds; `docs/content/operations/upgrades.md` lists new permissions.

- Add and remove relative to the defaults: an upgrade could widen a role unnoticed, and nobody can read the result without the defaults. Rejected.
- Built-in roles only: a fourth role would need a code change. Rejected.
- No override now: against ADR-0011. Rejected.

### D4: Decisions with instance-wide effect need a second permission

`approval:decide` is enough for an approval with scope task or project. Scope instance and "Deny always" create a rule for all projects and also need `egress:manage`. Otherwise a board member could change through the inbox what the egress rules page refuses.

`ApprovalType` (`crates/df-db/src/requests.rs`) gets a method that names the additional permission of a scope (default: none); `NetworkAccess` answers `egress:manage` for `Scope::Instance`. The handlers in `crates/df-web/src/requests.rs` check it before `decide`, and the card uses the same method to leave out scopes. The type and scopes of a request never change after it was raised, so checking before the transaction is safe. The later types `tool-access` and `instance-operation` answer with their own permission.

- `approval:decide` for every scope: the role split would have a hole. Rejected.
- `egress:manage` for project scope as well: agents would ask for the same host in every task until an admin decides. Rejected.

Egress rules saved in the UI already settle matching pending requests (`network-access-requests`, "New entries settle pending requests"). An admin without `approval:decide` who adds a rule therefore still settles requests. That is accepted: they may create the rule, and the request asks for nothing else.

### D5: Hide actions, show settings read-only

Buttons, menu entries, message inputs and links to forms are left out when the user lacks the permission. A settings form stays visible with disabled fields and one line that names the permission. A request card says "Waiting for a decision".

- Rendering: `CurrentUser::may(permission)` in the page modules and one component `read_only_note(what, permission)` in `crates/df-web/src/components`. A read-only panel is wrapped in `<fieldset disabled>`, which disables every control in it without touching each field. The wrapper goes around the panel of a tab, never around the tab row: a disabled tab button could not be chosen.
- The Markdown editor (CodeMirror) is not a form control. In a read-only panel the plain `textarea` is rendered without the editor bundle.
- Live updates (`crates/df-web/src/sse.rs`, `requests.rs`) render cards per connection, so they get the user's permissions from the connection's `CurrentUser`.
- The display is never the protection. Every rule of D9 and D11 is enforced on the request.

- Show everything disabled with a tooltip: many grey buttons for a controller, and no tooltips on a phone. Rejected.
- Hide without explanation: a board member who looks for "New persona" does not learn why it is missing. Rejected for settings.

### D6: Which project settings need `admin`

| Part of the project page | Permission |
|---|---|
| General (except the two fields below), Skills, image builds | `project:manage` |
| Egress rules of the project and its tasks | `project:manage` |
| Memory tab | `memory:manage` |
| Repository URL, forge credential | `project:secure` |
| Security (push checks, protected and hidden paths, branch rules, subtask merge) | `project:secure` |
| Integrations | `subscription:manage`, the secret `secret:read` |
| MCP servers | `mcp:manage` |

Peter chose this over leaving Security and the credential with board members (they decide push exceptions anyway) and over moving all project settings to `admin` (this would reverse "every board member edits hooks", ADR-0082).

An approved push-check exception stays with `approval:decide`: it lets named commits pass once and changes no setting.

### D7: The repository URL is protected like the credential

A token credential goes to whatever host the repository URL names (see Context). A board member who may not choose the credential could point the URL at their own server and receive the token. So both need `project:secure`, and because a project needs a repository URL, creating a project does too. `admin` has `project:manage` as well, so one person with only `admin` can create and complete a project.

- Board members create projects without a credential, and the URL is locked once a credential is set: the rule would depend on the state of the project. Rejected.
- Protect only the credential: leaves the gap. Rejected.

The issue tracker URL needs only `project:manage`: forge calls are routed by the repository URL, and the tracker URL is only shown as a link.

### D8: The check lives in `df-core`

New module `crates/df-core/src/permission.rs`:

- `Permission`: an enum with the names of D2, parsed and written as `<area>:<verb>`.
- `RolePermissions`: the mapping; the defaults, and the merge with the configuration.
- `Resource`: `Instance` or `Project(key)`.
- `RolePermissions::can(principal, roles, action, resource) -> bool`: the one check of ADR-0011. A human gets the union of their roles; every other principal gets `false`.

For humans the resource does not change the answer, because roles are valid for the whole instance. The parameter stays because the refusal log names it and the agent grants of the next change depend on it; adding it later would touch every call.

`df-core` is the right crate: `df-web` checks routes with it, `df-db` names permissions in `ApprovalType`, and `df-agent-channel` will use it for agents. `docs/architecture.md` needs no new dependency.

### D9: One table of route permissions, closed by default

`crates/df-web/src/auth/route_permissions.rs` maps method and route pattern to a rule: all of a set, or any of a set of permissions. The middleware that loads the session looks the rule up with axum's `MatchedPath` (as `crates/df-telemetry/src/http.rs` does) and calls the check. A route without an entry answers 403 and logs an error. `HEAD` uses the entry of `GET`.

| Routes | Rule |
|---|---|
| GET `/`, `/tasks…`, `/chats…`, `/requests…`, `/egress/log`, `/egress/log/events` | `task:read` |
| GET `/tasks/compose`, `/chats/compose`; POST `/tasks`, `/chats` | `task:create` |
| other POST, PATCH, DELETE below `/tasks/{key}` and `/chats/{key}`; POST `/minion/tasks/{key}/title-suggestion` | `task:operate` |
| POST `/requests/{id}/…` | `approval:decide`; more by D4 |
| GET of the settings lists and detail pages, `/projects/{key}…`, `/routines` | `config:read` |
| GET `/projects/new`, POST `/projects` | `project:manage` and `project:secure` |
| GET `/projects/forge` | `project:manage` |
| POST `/projects/{key}`, builds | `project:manage`; more by D11 |
| GET `/egress/allowlist/…/new`, `/{id}/edit`, `/egress/log/allow`; POST and DELETE `/egress/allowlist/…`, POST `/egress/log/allow` | `project:manage` or `egress:manage`; more by D11 |
| POST `/egress/allowlist/make-global`, `/egress/log/deny` | `egress:manage` |
| changes and `new` forms of personas, skills, providers, credentials, MCP servers, subscriptions, memories, routines | the `manage` permission of the area |
| POST `/minion/description-suggestion`, `/minion/skill-description-suggestion` | `persona:manage`, `skill:manage` |
| GET `/oauth/callback/{id}`; POST `/credentials/{id}/connect`, `/disconnect` | `credential:manage`, also for the credential reference of an MCP server |
| GET `/projects/{key}/webhook-secret` | `secret:read` |
| POST `/markdown/preview` | any permission |

One table-driven test sends every entry with a user who lacks its permission and expects 403. The entry of a route that does not exist would answer 404 and fail the test.

- A guard on each route (`.route_layer(require(…))`): the permission stands next to the handler, but a forgotten guard is open, which is the weakness of today's `require_admin`. Rejected.
- Checks inside the handlers only: nothing shows whether one is missing. Rejected.

### D10: Other specs keep "board member" as the actor

About 40 requirements say "a board member" for things an admin does now. This change modifies only those that name a role, a refusal or a hidden tab. For the rest, the requirement "Permissions decide over actor words" gives the permission precedence. Rewriting all of them would hide the real changes in this review and conflict with every open change.

### D11: Checks that depend on the content

The route rule is the minimum. Three handlers check more, with the same `can`:

- **Project save** (`save_project`, `crates/df-web/src/config_pages.rs`): compares the submitted repository URL, forge credential, push policy and branch settings with the stored project. A difference without `project:secure` answers 403 and stores nothing. Fields that the form left out (disabled fields are not submitted) keep their stored values, as `keep_stored_branch_settings` does today. A missing value must not be read as "empty": an absent forge credential would otherwise remove it.
- **Egress rules** (`crates/df-web/src/egress/`): the scope of the submitted rule, and for an edit or delete the scope of the stored rule, decides between `project:manage` and `egress:manage`.
- **Request decisions**: D4.

### D12: How the later changes use this

- Agent instance operations: a persona gets a mode (deny, requires approval, allow) per permission name of D2. `can` gets a second branch for `Principal::Agent`. `approval:decide`, `credential:manage`, `secret:read` and `project:secure` are candidates for "never grantable" (ADR-0011 names credential management). That change decides it.
- `tool-access`: `ApprovalType` answers `mcp:manage` for decisions beyond the task or project.
- `harness-permission`: decided with `approval:decide`; no new permission.
- `repository-mcp-server`: activates an entry for one project, so `approval:decide` like a project-scoped approval, unless its change decides otherwise.
- An API (Kaneo DF-217): a token has roles in the same claim and passes the same check.

### D13: Open changes

| Change | What the change archived second does |
|---|---|
| `task-retention` | Its delta modifies "Board-member role required", which this change removes. It drops that delta; the retention period needs `project:secure`, deleting and holding a task `task:operate`, the export `task:read`. |
| `sidecar-services` | Sidecars tab: `project:secure` to save, read-only for everyone else. |
| `project-hooks`, `project-links-read-only-repos`, `project-links-delegation` | Tabs: `project:manage`. |
| `run-job-tool` | No new permission: stopping a run is `task:operate`. |

Until a route of these changes has its entry in the table of D9, it answers 403. So a forgotten entry is found by the first test of that route.

## Risks / Trade-offs

- [Users with only `board-member` lose configuration rights at the upgrade] → `Breaking:` trailer, upgrade note, and the read-only line names the missing permission. Nobody is locked out for good: the operator assigns `admin` at the identity provider.
- [An overridden role misses permissions of later versions] → accepted with D3; new permissions are listed in the upgrade notes.
- [A custom role with a `manage` permission but no read permission sees 403 on the page of the form] → documented; the docs show complete examples.
- [A controller reads every transcript, and a transcript can contain what an agent printed] → documented: `controller` is read-only, not harmless. Secret values that Dark Factory holds are never shown.
- [The path or query of a subscription URL can be a secret] → without `subscription:manage` only scheme and host are shown.
- [A board member can still open a cluster service to a project] → unchanged from today and limited by `clusterTargets`; the rule is audited.
- [Hidden actions and enforced rules drift apart] → both use `can` with the same permission names; the tests of the read-only pages use a real `controller` session.

## Migration Plan

1. Assign the role `admin` at the identity provider to everyone who manages personas, skills, model providers, credential references or instance egress rules, or who creates projects.
2. Optionally assign `controller`, and set `oidc.rolePermissions`.
3. Upgrade. No database migration. Sessions stay valid; the roles in them are mapped at the next request.

Rollback: install the previous version. Users with only `admin` or `controller` then get 403 until they have `board-member` again, and the values schema of the previous chart rejects `oidc.rolePermissions`.
