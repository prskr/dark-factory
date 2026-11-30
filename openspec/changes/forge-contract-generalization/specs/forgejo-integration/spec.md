## ADDED Requirements

### Requirement: Forgejo pull request comments
`pull-requests.add-comment` SHALL post a Markdown comment on the pull request through Forgejo's issue comment endpoint and return its id and URL.

#### Scenario: Summary on a pull request
- **WHEN** the host calls `add-comment` for PR #12 with "Fixed login"
- **THEN** Forgejo receives `POST /api/v1/repos/{owner}/{repo}/issues/12/comments` with that body, and the result carries the comment's id and URL

### Requirement: Forgejo display names
The plugin SHALL report a user's `full_name` as the display name of authors and webhook actors, and none when it is empty.

#### Scenario: User with a full name
- **WHEN** `alice` with full name "Alice Example" submits a review
- **THEN** the review's author and the webhook actor carry display name "Alice Example"
