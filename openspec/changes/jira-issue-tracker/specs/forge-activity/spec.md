## ADDED Requirements

### Requirement: Issue comment activity
The forge activity event of a delivered issue comment SHALL carry the issue key, the author's display name when the tracker has one, and the issue's web URL, for forge issues and separate issue trackers alike. Events stored before this change SHALL keep showing their issue number without a link.

#### Scenario: Jira mention delivered
- **WHEN** the webhook message for Timo Surmann mentioning the service account on `KAN-1` is delivered to run R of `WEB-3`
- **THEN** run R's transcript has one forge activity event with kind comment, actor name "Timo Surmann", issue key `KAN-1` and URL `https://acme.atlassian.net/browse/KAN-1`

#### Scenario: Forge issue comment delivered
- **WHEN** the webhook message for `alice` mentioning the bot on Forgejo issue 7 is delivered to a run of `DF-3`
- **THEN** the forge activity event has issue key `7` and the issue's web URL

#### Scenario: Event stored before the change
- **WHEN** a transcript holds an issue comment event written before this change, with number 7 and no URL
- **THEN** its row reads "issue #7" and has no link
