# Proposal

## Why

Every page and action of the UI needs the same role, `board-member`; `admin` guards only MCP servers, event subscriptions and the webhook secret. So nobody can look without being able to change everything, and everybody who works with tasks can also change credentials, personas and instance-wide egress rules. ADR-0011 decided roles that map to permissions and one check `can(principal, action, resource)`. This change builds the human side of it. It is part 1 of Kaneo DF-29 ("Full permission model") and gives the later parts (agent instance operations, tool grants, harness permissions) their vocabulary.

## What Changes

- **Three independent roles** with the union of their permissions: `controller` reads everything, `board-member` works with tasks, chats, requests, memories, routines and most project settings, `admin` manages the instance configuration and the security-relevant project settings.
- **17 permissions** named `<area>:<verb>` (for example `task:create`, `approval:decide`, `credential:manage`), defined in code with a default mapping from roles.
- **One check** for every page, action and live stream. A route without a declared permission is refused. It replaces `require_board_member` as role check, `require_admin` and the `has_role` checks.
- **Override in the instance configuration:** `auth.rolePermissions` (Helm `oidc.rolePermissions`). A listed role replaces its default list; a new name defines a custom role; an unknown permission stops the startup.
- **Egress decisions by reach:** a rule or approval for a task or a project needs `project:manage` or `approval:decide`; everything instance-wide, "Deny always" and "Make global" included, also needs `egress:manage`.
- **Project settings split:** `project:manage` covers most of them. Creating a project, its repository URL, its forge credential and the "Security" tab need `project:secure`. This closes a gap: a token credential is sent to whatever host the repository URL names, so whoever may change the URL can obtain the token.
- **Read-only UI:** actions a user may not use are not shown; settings forms are shown disabled with one line that names the missing permission.
- **BREAKING:** `board-member` alone no longer manages personas, skills, model providers, credential references or instance egress rules, and no longer creates projects. These users need `admin` in addition. `admin` works without `board-member`.
- **BREAKING:** a refusal names the missing permission, not the missing role.

## Capabilities

### New Capabilities
- `permissions`: the permission vocabulary, the default roles, the override in the instance configuration, the one check, and how the UI shows what a user may not do.

### Modified Capabilities
- `human-auth`: roles come from the token as before; access is decided by permissions instead of the role `board-member`.
- `configuration-management`: every tab of the project settings page can be read by everyone who may open the page.
- `egress-allowlist`: the permission follows the scope of a rule.
- `agent-requests`: deciding needs `approval:decide`; decisions with instance-wide effect need a second permission.
- `request-inbox`: scopes and "Deny always" offered by permission; cards for users who cannot decide.
- `mcp-servers`, `event-subscriptions`, `forge-webhooks`: `mcp:manage`, `subscription:manage` and `secret:read` instead of the role `admin`; the pages and tabs are read-only for everyone else.
- `oauth-connect`: the board alert is shown only to users who can connect a credential.
- `markdown-editor`: the preview is open to every user with a permission.
- `artifact-ui`: images are open to every user with `task:read`.

The other specs keep "board member" as the actor. The requirement "Permissions decide over actor words" says how to read them (design D10).

## Out of Scope

- Instance operations of agents with deny, requires approval and allow, the ceiling and `instance-operation` approvals: Kaneo DF-29, the next change of the series.
- MCP tool review, filters, persona grants and `tool-access`: Kaneo DF-28.
- `harness-permission` approvals: Kaneo DF-29.
- Repository MCP servers (`repository-mcp-server` approval): Kaneo DF-28.
- Agents deciding approvals: Kaneo DF-44.
- The audit log page and its permission `audit:read`: Kaneo DF-30. No page shows the audit log today, so the permission would guard nothing.
- Bearer tokens and service accounts for an API: Kaneo DF-217. They will use the same check.
- Roles per project (a user is board member of `DF` only): rejected for now. An instance has a handful of users and one tenant (ADR-0013). The check already takes the resource, so the call sites would stay.
- Editing roles in the UI: rejected. Roles belong to the identity provider, the mapping to the instance configuration.

## Impact

- **Code:** `crates/df-core` (new module `permission`, `AuthConfig` in `crates/df-core/src/config.rs`), `crates/df-web` (`src/auth/mod.rs`, `src/lib.rs`, every page module that shows actions), `crates/df-db/src/requests.rs` and `crates/df-db/src/network_access.rs` (which permission an approval needs in addition).
- **Configuration:** `auth.rolePermissions`, Helm `oidc.rolePermissions` with schema and template. No database change, no protobuf change.
- **Identity provider:** operators assign `admin` to the people who configure the instance, and may assign `controller`.
- **Docs:** `docs/content/authentication/` (all four pages), `docs/content/using/setup.md`, `docs/content/using/requests.md`, `docs/content/using/network-access.md`, `docs/content/security/_index.md`, `docs/content/getting-started.md`, `docs/content/_index.md`, `docs/content/operations/upgrades.md`, `docs/authorization.md`.
- **Open changes:** `task-retention` modifies the requirement "Board-member role required" that this change removes; the change archived second is adapted (design, "Open changes"). `sidecar-services`, `project-hooks`, the two `project-links` changes and `run-job-tool` add routes that need an entry in the permission table.
- **Tech debt:** all reported entries stay, out of scope: this change adds checks and read-only states and does not touch the defects.
  - TD-97 ("Deny always" copies a wildcard host, `crates/df-db/src/network_access.rs`): "Deny always" now needs `egress:manage`, so fewer users can trigger it; the wildcard case is unchanged.
  - TD-128 (scope values built with string operations, `crates/df-web/src/egress/`): the new check reads the already parsed scope.
  - TD-131 (untested `verify-key` error statuses): the route only gets another permission.
  - TD-20 (client CA file depends on the issuer) and TD-127 (default `extraHosts` of the GitHub plugin), both `deploy/helm/dark-factory/values.yaml`: this change only adds `oidc.rolePermissions` there.
  - TD-98, TD-115, TD-120, TD-122, TD-132, TD-134, TD-145, TD-148 (`crates/df-web/`) and TD-153 (`crates/df-core/`): match by directory only.
- **Domain model:** new glossary terms **Role**, **Permission**, **Board member**, **Admin** and **Controller**; **Skill**, **Credential reference**, **Connect**, **Factory minion**, **Egress rule** and **Board alert** name who acts on them now. ADR-0011 is amended.
