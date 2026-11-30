## ADDED Requirements

### Requirement: Feedback authors with display names
`read_pull_request_feedback` SHALL return, next to each author's login and role, the author's display name when the forge reports one, and `null` otherwise.

#### Scenario: Author with a display name
- **WHEN** a review on the task's pull request comes from login `5f1c…` with display name "Alice Example"
- **THEN** the review's author carries login `5f1c…` and display name "Alice Example"

#### Scenario: Author without a display name
- **WHEN** a Forgejo user without a full name comments on the pull request
- **THEN** the comment's author carries the login and display name `null`
