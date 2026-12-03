# Spec Delta

## MODIFIED Requirements

### Requirement: GitHub bot login and author role
`whoami` SHALL return the setting `bot-login` when the host sets it, and otherwise the login of the account owning the plugin's credential. `author-role` SHALL return `bot` for that account, `member` for write, maintain or admin permission on the repository, and `outside` otherwise.

#### Scenario: Triage permission
- **WHEN** `author-role` is called for a user with triage permission
- **THEN** the result is `outside`

#### Scenario: GitHub App bot
- **WHEN** the host sets `bot-login` to `dark-factory-acme[bot]`
- **THEN** `whoami` returns `dark-factory-acme[bot]` without a request to GitHub, and `author-role` for `dark-factory-acme[bot]` returns `bot`

## ADDED Requirements

### Requirement: GitHub App bot in feedback
When the bot login ends with `[bot]`, an author in the pull request feedback whose actor type is `Bot` and whose login is the bot login without `[bot]` SHALL get role `bot`. An author of another actor type with that login SHALL NOT.

#### Scenario: App bot in feedback
- **WHEN** `bot-login` is `dark-factory-acme[bot]` and the feedback has a PR comment whose author has actor type `Bot` and login `dark-factory-acme`
- **THEN** the comment's author role is `bot`

#### Scenario: User with the slug as login
- **WHEN** `bot-login` is `dark-factory-acme[bot]` and a PR comment's author has actor type `User` and login `dark-factory-acme`
- **THEN** the comment's author role is not `bot`
