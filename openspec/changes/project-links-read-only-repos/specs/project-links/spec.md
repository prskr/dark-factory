# Spec Delta

## Purpose

Project links let a project use other projects of the same instance: a board member links them on the project settings page, and the flags of a link say what the linking project's runs get. This capability covers the `read` flag: read-only clones of the linked projects' repositories in every run.

## ADDED Requirements

### Requirement: Project links
A project SHALL link only to other projects of the same instance, never to itself and never to a repository URL. A link SHALL belong to the linking project, SHALL name one linked project at most once and SHALL carry the flag `read`. A link without a set flag SHALL NOT be stored.

#### Scenario: Link to another project
- **WHEN** a board member links project `DF` to project `WEB` with `read`
- **THEN** `DF` has one link, to `WEB`, with `read` set, and `WEB` has no link

#### Scenario: Link to itself
- **WHEN** a link from `DF` to `DF` is stored
- **THEN** the database refuses it and no link exists

#### Scenario: Flag cleared
- **WHEN** a board member clears `read` on the link from `DF` to `WEB` and saves
- **THEN** no link from `DF` to `WEB` is stored

### Requirement: Links are not transitive
A run SHALL get the read-only repositories of the direct links of its task's project only. Links of a linked project SHALL NOT apply.

#### Scenario: Chain of links
- **WHEN** `DF` links `WEB` with `read`, `WEB` links `OPS` with `read`, and a run of `DF-7` starts
- **THEN** the run gets the repository of `WEB` and not the one of `OPS`

### Requirement: Linked projects tab
The project settings page SHALL have a tab "Linked projects" (`?tab=links`, after "Skills") for every user who may edit the project. It SHALL list every other project of the instance by name and key with a checkbox "Read repository", the linked ones checked, below the text "Every run of this project gets a read-only clone of each checked project's repository." Saving the page SHALL store the checked projects as the links with `read`.

#### Scenario: Link a project in the tab
- **WHEN** a board member opens `/projects/DF?tab=links`, checks "Read repository" for `WEB` and saves
- **THEN** the page stays on the tab with `WEB` checked and "Project saved" is shown, and `DF` links `WEB` with `read`

#### Scenario: Own project not listed
- **WHEN** a board member opens the "Linked projects" tab of `DF` in an instance with projects `DF`, `WEB` and `OPS`
- **THEN** the tab lists `WEB` and `OPS` and not `DF`

#### Scenario: Only project of the instance
- **WHEN** a board member opens the "Linked projects" tab of `DF` and `DF` is the only project
- **THEN** the tab says "No other projects to link." and shows no checkbox

#### Scenario: Post without the tab
- **WHEN** the project form of `DF` is posted without the fields of the "Linked projects" tab
- **THEN** the stored links of `DF` stay unchanged

#### Scenario: Validation error elsewhere keeps the choice
- **WHEN** a board member checks `WEB`, enters an `ssh://` repository URL on General and saves
- **THEN** the page shows the error on General, `WEB` stays checked in the "Linked projects" tab, and no link is stored

### Requirement: Link changes are audited
Saving changed links SHALL be part of the project's `project.update` audit entry, with the linked project keys and their flags before and after.

#### Scenario: Link added
- **WHEN** a board member adds the link from `DF` to `WEB` with `read` and saves
- **THEN** the `project.update` audit entry of the save holds no links before and `WEB` with `read` after

### Requirement: Read-only repositories of every run
Every run of a project, whatever the task kind (tasks, read-only subtasks, chats), SHALL get one read-only repository per linked project with `read`, as linked when the run's assignment is built. Links changed during a run SHALL apply from the next run on.

#### Scenario: Chat gets the linked repository
- **WHEN** `DF` links `WEB` with `read` and a run of `DF-12-CHAT` starts
- **THEN** the run's assignment lists the read-only repository of `WEB`

#### Scenario: Link added during a run
- **WHEN** a board member links `WEB` while run 1 of `DF-7` is running
- **THEN** run 1 gets no clone of `WEB` and run 2 of `DF-7` gets one

#### Scenario: Project without links
- **WHEN** a run of a project without links starts
- **THEN** its assignment lists no read-only repository and `/data/repos` holds no clone
