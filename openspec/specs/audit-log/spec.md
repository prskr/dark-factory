# audit-log Specification

## Purpose

Records who did what in an instance — humans and agents — in an append-only log. Iteration 1 writes entries; viewing them comes later.

## Requirements

### Requirement: Append-only audit entries
The control plane SHALL write an audit entry for every state-changing action by a human or agent: creating or editing projects, personas, credential references, allowlist entries and event subscriptions, deleting event subscriptions, creating tasks, queueing messages and executing factory tool calls. Each entry SHALL contain time, actor, the actor's roles at that moment, action, resource type, resource id and details.

#### Scenario: Task creation is audited
- **WHEN** board member Peter creates task `DF-1`
- **THEN** an audit entry with action `task.create`, actor Peter, roles `[board-member]` and resource `DF-1` exists

#### Scenario: Agent tool call is audited
- **WHEN** the agent on run R calls `comment_on_issue`
- **THEN** an audit entry with an agent actor (persona, run, task) and action `tool.comment_on_issue` exists

#### Scenario: Subscription change is audited
- **WHEN** admin Peter adds a subscription to project `DF`
- **THEN** an audit entry with action `event_subscription.create`, roles `[board-member, admin]`, resource type `event_subscription` with the subscription ID as resource, and the project key, URL and event types in the details exists

### Requirement: Audit entries never contain secret values
Audit details SHALL reference credentials by their name and secret reference only and SHALL never contain secret values.

#### Scenario: Credential reference edited
- **WHEN** a credential reference is created
- **THEN** the audit entry contains its name and secret reference, and no secret value

### Requirement: Memory changes audited
Every change of a memory by an agent or a human SHALL write one audit entry per effect with resource type `memory`, the memory id as resource and the project key and scope (with persona) in the details, in the same transaction as the change: `memory.create` with summary and content, `memory.update` with summary and content before and after, `memory.delete` with the last summary and content and, for agents, the reason, and `memory.pin` and `memory.unpin`.

#### Scenario: Agent creates a memory
- **WHEN** run 2 of `DF-31` by persona `linus` creates `m57`
- **THEN** an audit entry `memory.create` with an agent actor (persona `linus`, run 2, task `DF-31`), resource `m57` and its summary and content exists

#### Scenario: Board member pins
- **WHEN** board member Peter pins `m55`
- **THEN** an audit entry `memory.pin` with actor Peter and resource `m55` exists

#### Scenario: Edit and pin in one save
- **WHEN** board member Peter changes the content of `m55` and checks "Pinned" in one save
- **THEN** one `memory.update` entry with the content before and after and one `memory.pin` entry exist

### Requirement: Rejected memory writes audited as tool calls only
A memory write rejected by validation, a limit, the secret scan, protection or a project with memory off SHALL leave no `memory.*` entry. The tool call's own entry (action `tool_call.execute`, `details.tool` the tool name) SHALL remain and SHALL NOT contain the secret value.

#### Scenario: Rejected by the secret scan
- **WHEN** a `remember` call is rejected by the secret scan
- **THEN** no `memory.create` entry exists, and the `tool_call.execute` entry with `details.tool` `remember` records the error without the secret value
