# Spec Delta

## ADDED Requirements

### Requirement: Permission by scope of a rule
Creating, editing and deleting an allow rule with project or task scope SHALL need `project:manage`; an allow rule with instance scope, every deny rule and "Make global" SHALL need `egress:manage`. An edit that changes the scope SHALL need the permission of the old and of the new scope. This SHALL hold on every path: the egress rules page, the Egress tab, the traffic page. "Applies to" SHALL offer only the scopes the user may use.

#### Scenario: Board member adds a project rule
- **WHEN** a user with only `board-member` adds `*.crates.io` for project `DF` on its Egress tab
- **THEN** the rule is stored

#### Scenario: Board member opens the rule dialog
- **WHEN** a user with only `board-member` opens "New egress rule"
- **THEN** "Applies to" offers the projects and not the instance, and the dialog has no choice to deny

#### Scenario: Instance rule by a board member
- **WHEN** a user with only `board-member` posts an allow rule with instance scope
- **THEN** the response is 403 naming `egress:manage` and no rule is stored

#### Scenario: Project rule widened
- **WHEN** a user with only `board-member` posts an edit that changes a rule of `DF` to instance scope
- **THEN** the response is 403 naming `egress:manage` and the rule is unchanged

#### Scenario: Instance rule narrowed
- **WHEN** a user with only `board-member` posts an edit that changes an instance rule to project `DF`
- **THEN** the response is 403 naming `egress:manage` and the rule is unchanged

#### Scenario: Make global
- **WHEN** projects `DF` and `OPS` both have rule `registry.npmjs.org:443` and a user with only `board-member` opens the Egress tab of `DF`
- **THEN** the hint "Also allowed for project OPS" is shown without the action "Make global", and a direct request for it answers 403

#### Scenario: Actions on the traffic page
- **WHEN** a user with only `board-member` opens the menu of a denied `files.pythonhosted.org:443` event of `DF-7`
- **THEN** it offers to allow the host for the task and the project, and neither the instance nor "Deny always"
