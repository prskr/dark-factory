# Spec Delta

## ADDED Requirements

### Requirement: Hidden paths of a linked project
The hidden globs of a linked project SHALL apply to its read-only clone in every run of a linking project, as they apply to the linked project's own workspaces: they are left out of the checkout, existing files below them are removed at every run start, and the system prompt names them for that clone.

#### Scenario: Linked project with a hidden path
- **WHEN** `DF` links `WEB` with `read`, `WEB` has hidden glob `secrets/**`, and a run of `DF-7` starts
- **THEN** `/data/repos/WEB/secrets/` does not exist and the system prompt names `secrets/**` for `/data/repos/WEB`

#### Scenario: Linking project's hidden paths don't apply
- **WHEN** `DF` has hidden glob `talos/**`, `WEB` has none, and a run of `DF-7` starts
- **THEN** files below `/data/repos/WEB/talos/` are checked out
