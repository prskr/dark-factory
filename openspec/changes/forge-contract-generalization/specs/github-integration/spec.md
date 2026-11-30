## ADDED Requirements

### Requirement: GitHub pull request comments
`pull-requests.add-comment` SHALL post a Markdown comment on the pull request through GitHub's issue comment endpoint and return its id and URL.

#### Scenario: Summary on a pull request
- **WHEN** the host calls `add-comment` for PR #12 with "Fixed login"
- **THEN** GitHub receives `POST /repos/{owner}/{repo}/issues/12/comments` with that body, and the result carries the comment's id and URL

### Requirement: GitHub display names
The plugin SHALL report the user's `name` as the display name of authors in `list-feedback`. Webhook actors SHALL carry no display name, because GitHub's webhook payloads don't include it (`sender` in the `octokit/webhooks` fixtures has no `name`).

#### Scenario: Feedback author with a name
- **WHEN** `alice` with name "Alice Example" comments on the pull request
- **THEN** `list-feedback` returns the comment with display name "Alice Example"

#### Scenario: Webhook actor
- **WHEN** `alice` submits a review and GitHub sends the webhook
- **THEN** the event's actor is `alice` without a display name
