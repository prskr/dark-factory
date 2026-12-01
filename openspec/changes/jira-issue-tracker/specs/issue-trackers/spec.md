# Spec Delta

## Purpose

Decides which tracker serves a project's issues (its forge or a separate tracker such as Jira), how a task's linked issue is identified across key changes, and which progress comments Dark Factory posts on linked issues (ADR-0014, ADR-0069).

## ADDED Requirements

### Requirement: Issue tracker of a project
A project's issue tracker SHALL be a separate tracker when its issue tracker URL is set, its host differs from the repository URL's host and a loaded plugin exporting `issues` lists that host in `hosts`. Otherwise it SHALL be the project's forge. The default plugin SHALL never serve an issue tracker URL.

#### Scenario: Jira next to GitHub
- **WHEN** `plugins.jira.hosts` lists `acme.atlassian.net`, and project `WEB` has repository `https://github.com/acme/web.git` and issue tracker URL `https://acme.atlassian.net/browse/KAN`
- **THEN** issue calls of `WEB` go to `jira`, and pull request calls go to `github`

#### Scenario: No issue tracker URL
- **WHEN** project `DF` has no issue tracker URL
- **THEN** its issue calls go to the forge plugin of its repository

#### Scenario: Unclaimed tracker host
- **WHEN** project `DF` has issue tracker URL `https://jira.example.com/browse/DF`, no plugin lists `jira.example.com` and `forgejo` is the default plugin
- **THEN** its issue calls go to the forge plugin of its repository, not to `forgejo` for `jira.example.com`

### Requirement: Claiming tracker plugin not loaded
An issue call of a project whose issue tracker host is listed by a plugin that did not load SHALL fail with a `config` error naming that plugin, and SHALL NOT be sent to the forge.

#### Scenario: Jira plugin missing
- **WHEN** `plugins.jira` lists `acme.atlassian.net` but its component failed to load, and the agent of `WEB-3` calls `comment_on_issue`
- **THEN** the result is an error naming `jira`, and GitHub receives no call

### Requirement: Issue tracker credential
A project SHALL have an optional issue tracker credential reference. Calls to a separate issue tracker SHALL use it; calls to the forge SHALL use the forge credential. Saving a project whose issue tracker is separate SHALL require it.

#### Scenario: Tracker credential used
- **WHEN** project `WEB` has forge credential `github-bot` and issue tracker credential `jira-sa`, and its agent comments on `KAN-1`
- **THEN** the Jira request carries the credential of `jira-sa`, and the GitHub credential is not sent to Jira

#### Scenario: Missing tracker credential
- **WHEN** a board member saves `WEB` with a Jira issue tracker URL and no issue tracker credential
- **THEN** the form shows an error at Issue tracker credential and nothing is stored

### Requirement: Tracker scope from the URL
The plugin serving a separate issue tracker SHALL derive its scope (for Jira, the project key) from the issue tracker URL. Saving a project SHALL reject an issue tracker URL the serving plugin cannot parse, with the plugin's message at the field.

#### Scenario: Jira board URL
- **WHEN** a board member saves `WEB` with issue tracker URL `https://acme.atlassian.net/jira/software/projects/KAN/boards/1`
- **THEN** the project is stored and its issue calls use scope `KAN`

#### Scenario: URL without a project
- **WHEN** a board member saves `WEB` with issue tracker URL `https://acme.atlassian.net/`
- **THEN** the form shows the plugin's error at Issue tracker URL and nothing is stored

### Requirement: Linked issue identity
A linked issue SHALL be stored as the tracker's fixed issue id and its issue key. Links and event routing SHALL match on the id. When a tracker call or event returns a different key for a linked id, the stored key SHALL be replaced. Humans and agents SHALL only see and enter keys.

#### Scenario: Issue moved in Jira
- **WHEN** `WEB-3` is linked to `KAN-1` (id `10000`), the issue is moved and becomes `OPS-7`, and a member mentions the bot on `OPS-7`
- **THEN** the event wakes `WEB-3`, no new task is started, and `WEB-3` shows `OPS-7` as its linked issue

#### Scenario: Forge issue
- **WHEN** a task is linked to issue 7 of a Forgejo repository
- **THEN** its issue key and id are both `7`

### Requirement: Issue link
The task page's issue link SHALL be the URL the serving plugin returned for the issue, and SHALL show the issue key.

#### Scenario: Jira link
- **WHEN** `WEB-3` is linked to `KAN-1` on `acme.atlassian.net`
- **THEN** the task details link to `https://acme.atlassian.net/browse/KAN-1` with the text `KAN-1`

### Requirement: Progress comments
Dark Factory SHALL post a fixed comment on the linked issue when a task started by a mention is created ("picked up by" the persona, with a link to the task), when the task's pull request is opened (with its link), and when the task becomes Done, cancelled or failed. It SHALL post them through the outbox after the transaction that caused them, and SHALL post nothing for Completions or turns.

#### Scenario: Pull request opened
- **WHEN** the draft pull request of `WEB-3`, linked to `KAN-1`, is opened
- **THEN** `KAN-1` gets one comment with the pull request's link

#### Scenario: Task Done
- **WHEN** the pull request of `WEB-3` is merged
- **THEN** `KAN-1` gets one comment saying `WEB-3` is Done

#### Scenario: Completion without comment
- **WHEN** the agent of `WEB-3` calls `complete_task`
- **THEN** no progress comment is posted

#### Scenario: Tracker unavailable
- **WHEN** Jira answers `503` while the Done comment is posted
- **THEN** the task is still Done, and the comment job is retried like other outbox jobs

#### Scenario: Task without linked issue
- **WHEN** a task without a linked issue becomes Done
- **THEN** no progress comment is posted

### Requirement: Task link in progress comments
The pick-up comment SHALL link to the task page under the instance's `publicUrl`. Without `publicUrl` it SHALL name the task key and persona without a link.

#### Scenario: Without publicUrl
- **WHEN** the instance has no `publicUrl` and a mention starts `WEB-4` for `KAN-2`
- **THEN** `KAN-2` gets a comment naming `WEB-4` and the persona, without a link
