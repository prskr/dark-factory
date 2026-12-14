# Spec Delta

## MODIFIED Requirements

### Requirement: Related tasks
An agent SHALL read artifacts of its own task, its ancestors (parent, its parent and so on, chats included), its descendants (all levels), the tasks its task depends on (`depends_on`) and its `base_task`. Ancestors and descendants SHALL include tasks in other projects reached through delegated tasks. Every other task SHALL be refused, regardless of its status or archive state.

#### Scenario: Parent reads a child's findings
- **WHEN** `DF-20` reads `findings.md` of its child `DF-22`
- **THEN** the content is returned

#### Scenario: Subtask reads the chat's brief
- **WHEN** `DF-21`, whose parent `DF-20` was created by `DF-12-CHAT`, reads `brief.md` of `DF-12-CHAT`
- **THEN** the content is returned

#### Scenario: Reviewer reads a dependency
- **WHEN** `DF-21` depends on `DF-20` and reads `plan.md` of `DF-20`
- **THEN** the content is returned

#### Scenario: Dependency in the other direction
- **WHEN** `DF-20` reads an artifact of `DF-21`, which depends on `DF-20` but is not its descendant
- **THEN** the read is refused

#### Scenario: Sibling
- **WHEN** `DF-21` reads an artifact of its sibling `DF-22` without depending on it
- **THEN** the read is refused

#### Scenario: Home task reads a delegated task's report
- **WHEN** `HOME-12` reads `report.md` of its delegated task `WEB-7`
- **THEN** the content is returned

#### Scenario: Delegated task reads the home brief
- **WHEN** `WEB-7`, delegated by `HOME-12`, reads `brief.md` of `HOME-12`
- **THEN** the content is returned

#### Scenario: Other task of the linked project
- **WHEN** `HOME-12` reads an artifact of `WEB-3`, which is not related to it
- **THEN** the read is refused
