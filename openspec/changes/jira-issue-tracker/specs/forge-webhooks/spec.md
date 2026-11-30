## MODIFIED Requirements

### Requirement: Bot authored events dropped
Reviews and comments whose author is the account that owns the credential of the plugin that sent the event (the forge credential, or the issue tracker credential for a separate tracker) SHALL be dropped. Closed, merged and CI failure events SHALL apply whoever the actor is.

#### Scenario: Agent replies on its own PR
- **WHEN** the agent of `DF-1` posts a PR comment through the bot account
- **THEN** `DF-1` is not woken

#### Scenario: Bot merges a PR
- **WHEN** the bot account merges the PR of `DF-4`
- **THEN** `DF-4` is completed

#### Scenario: Agent comments on its Jira issue
- **WHEN** the agent of `WEB-3` comments on `KAN-1` through the Jira service account
- **THEN** `WEB-3` is not woken and no task is started

### Requirement: Wake policy per project
Reviews and mentions from authors other than the bot SHALL pass the project's `webhook_wake` setting: `none` drops them, `members` accepts only authors the plugin that sent the event reports as `member`, and `anyone` accepts every author. A comment SHALL count as a mention only if it mentions the bot account. With `members`, an author whose role the plugin refuses to look up SHALL count as not a member; the event SHALL be dropped, not fail.

#### Scenario: Outside review with members policy
- **WHEN** a user without write access submits a review on the PR of `DF-1` and the project's setting is `members`
- **THEN** `DF-1` is not woken

#### Scenario: Outside review with anyone policy
- **WHEN** the same review arrives and the setting is `anyone`
- **THEN** the review is accepted for `DF-1`

#### Scenario: Merge with none policy
- **WHEN** the PR of `DF-1` is merged and the setting is `none`
- **THEN** `DF-1` is completed

#### Scenario: Comment without mention
- **WHEN** a member comments on the PR of `DF-1` without mentioning the bot
- **THEN** `DF-1` is not woken

#### Scenario: Role lookup refused with members policy
- **WHEN** a member submits a review on the PR of `DF-1`, the setting is `members`, and the Forgejo bot account is not repository admin
- **THEN** `DF-1` is not woken, the event is acknowledged, and the control plane log has the plugin's warning naming the author

#### Scenario: Jira customer with members policy
- **WHEN** a Jira Service Management customer mentions the service account on `KAN-1` and the setting of `WEB` is `members`
- **THEN** no task of `WEB` is woken or started

### Requirement: Structured event fields
The wake-up message SHALL carry the event's structured fields (kind, actor, PR number or issue key, review verdict or check name, URL) for display.

#### Scenario: Review fields stored
- **WHEN** `alice` submits a review requesting changes on PR #12 of `DF-1`
- **THEN** the queued message carries kind review, actor `alice`, verdict changes requested, number 12 and the PR's URL

#### Scenario: Jira mention fields stored
- **WHEN** Timo Surmann mentions the service account on `KAN-1`, linked to `WEB-3`
- **THEN** the queued message carries kind mention, actor "Timo Surmann", issue key `KAN-1` and its browse URL

#### Scenario: Forge issue comment link
- **WHEN** `alice` mentions the bot on Forgejo issue 7, linked to `DF-3`
- **THEN** the queued message carries issue key `7` and the issue's web URL

### Requirement: Message content
The wake-up message SHALL name, per event, its kind, the actor, the review verdict or the CI check name, and the PR number or issue key, and SHALL point to `read_pull_request_feedback` for reviews and pull request comments and to `read_issue` and `comment_on_issue` for issue comments. It SHALL NOT contain review, comment or CI log text from the payload. Its text SHALL be a hidden content block: delivered to the agent, not shown in the transcript.

#### Scenario: Review message
- **WHEN** `alice` submits a review requesting changes on PR #12 of `DF-1`
- **THEN** the message says that `alice` requested changes on PR #12 and to read the feedback with `read_pull_request_feedback`, and contains no part of the review body

#### Scenario: Issue mention message
- **WHEN** Timo Surmann mentions the service account on `KAN-1`, linked to `WEB-3`
- **THEN** the message says that Timo Surmann mentioned the agent on `KAN-1`, to read it with `read_issue` and to answer with `comment_on_issue`, and contains no part of the comment

#### Scenario: Forge issue mention message
- **WHEN** `alice` mentions the bot on Forgejo issue 7, linked to `DF-3`
- **THEN** the message points to `read_issue` and `comment_on_issue`, not to `read_pull_request_feedback`

#### Scenario: Text hidden in the transcript
- **WHEN** the message is delivered and `web.showHiddenBlocks` is `false`
- **THEN** the agent receives the text and the transcript shows no message bubble for it

### Requirement: Webhook secret endpoint
"Show secret" and "Copy secret" SHALL fetch the secret on demand from `GET /projects/{key}/webhook-secret?plugin=<name>`, where `<name>` is the project's forge plugin or its separate issue tracker plugin. The endpoint SHALL require `admin`, answer `text/plain` with `Cache-Control: no-store`, answer `404` for any other plugin, and write an audit entry with actor, project and plugin, without the secret, per successful fetch.

#### Scenario: Reading the secret is audited
- **WHEN** an admin fetches `/projects/DF/webhook-secret?plugin=forgejo`
- **THEN** the response is the secret as `text/plain` with `Cache-Control: no-store`, and the audit log records the read with actor, `DF` and `forgejo` and without the secret

#### Scenario: Secret endpoint without admin
- **WHEN** a user with only `board-member` requests `/projects/DF/webhook-secret?plugin=forgejo`
- **THEN** the response is `403` and nothing is audited

#### Scenario: Plugin of another project
- **WHEN** an admin requests `/projects/DF/webhook-secret?plugin=jira` and `DF` has no Jira issue tracker
- **THEN** the response is `404` and nothing is audited

## ADDED Requirements

### Requirement: Issue tracker match
A comment event from a separate issue tracker SHALL only apply to projects whose issue tracker has the event's site host and scope.

#### Scenario: Jira project of no Dark Factory project
- **WHEN** a signed `comment_created` delivery for `HR-5` on `acme.atlassian.net` arrives and no project's issue tracker has scope `HR` on that site
- **THEN** the response is `202` and no task is woken or started

### Requirement: Forge issue comments with a separate tracker
A comment on a forge issue (not a pull request) SHALL NOT wake or start tasks of a project whose issue tracker is separate. Comments on its pull requests SHALL route as before.

#### Scenario: GitHub issue of a Jira project
- **WHEN** a member mentions the bot on GitHub issue 9 of `acme/web`, whose project `WEB` uses Jira, and a `WEB` task happens to be linked to an issue with id `9`
- **THEN** no task is woken or started

#### Scenario: Pull request comment of a Jira project
- **WHEN** a member mentions the bot on the pull request of `WEB-3`
- **THEN** `WEB-3` is woken as before

### Requirement: Issue events match by issue id
A comment on an issue SHALL match a task's linked issue by the tracker's fixed issue id, not by its key.

#### Scenario: Mention on a linked Jira issue
- **WHEN** a member mentions the service account on `KAN-1` (id `10000`), and `WEB-3` is a non-final task linked to id `10000`
- **THEN** the event is routed to `WEB-3`

### Requirement: Incoming webhook of a separate issue tracker
When a project's issue tracker is separate, the "Incoming webhook" group SHALL show a second entry for the tracker's plugin, with its webhook URL, masked secret and copy controls as for the forge plugin, and the events to register (for Jira, "Comment created").

#### Scenario: Project with Jira
- **WHEN** an admin opens the "Integrations" tab of `WEB`, served by `github` with issue tracker `jira`
- **THEN** the group shows `/webhooks/github` and `/webhooks/jira`, each with its own masked secret, and the Jira entry says to register it for event "Comment created"

### Requirement: Task from a mention
An accepted mention on an issue with no non-final linked task SHALL create a task in the project when the project's persona for tasks from mentions is set: linked to the issue, assigned to that persona, created by the system principal (reason `issue.mention`), with the issue key and title as its title. With the setting unset, the mention SHALL be dropped.

#### Scenario: Mention starts a task
- **WHEN** a member mentions the service account on `KAN-2`, which no task of `WEB` is linked to, and `WEB`'s persona for tasks from mentions is `linus`
- **THEN** a new task of `WEB` assigned to `linus`, linked to `KAN-2` and titled "KAN-2: <summary>" is `queued`

#### Scenario: Setting unset
- **WHEN** the same mention arrives and `WEB` has no persona for tasks from mentions
- **THEN** no task is created and a debug event is logged

#### Scenario: Only final linked tasks
- **WHEN** a member mentions the bot on issue 7 of `DF`, whose only linked task `DF-3` is Done, and `DF` has a persona for tasks from mentions
- **THEN** a new task linked to 7 is created and `DF-3` stays Done

#### Scenario: Outsider cannot start compute
- **WHEN** a user the plugin reports as `outside` mentions the bot on `KAN-2` and `WEB`'s setting is `members`
- **THEN** no task is created

#### Scenario: Redelivered mention
- **WHEN** Jira delivers the same mention twice and the first created `WEB-4`
- **THEN** the second delivery wakes `WEB-4` instead of creating another task

#### Scenario: Mention added by an edit
- **WHEN** a member edits an existing comment on `KAN-2` to add a mention of the service account
- **THEN** no task is created or woken

### Requirement: First message of a task from a mention
The assignment prompt of a task from a mention SHALL name the author, the issue key and its URL, and SHALL tell the agent to read the issue with `read_issue` and to answer on it with `comment_on_issue`. It SHALL NOT contain issue or comment text.

#### Scenario: Prompt without comment text
- **WHEN** a mention by Timo Surmann with the text "please fix the login" starts `WEB-4` for `KAN-2`
- **THEN** the prompt names Timo Surmann, `KAN-2` and its URL, points to `read_issue` and `comment_on_issue`, and does not contain "please fix the login"
