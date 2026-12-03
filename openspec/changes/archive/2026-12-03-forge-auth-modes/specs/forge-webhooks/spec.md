# Spec Delta

## ADDED Requirements

### Requirement: Mentions of a GitHub App bot
When the bot login ends with `[bot]` (a GitHub App), a mention of that login without `[bot]` SHALL count as a mention of the bot account, and events authored by the bot login SHALL be dropped as bot-authored.

#### Scenario: Mention of a GitHub App
- **WHEN** the bot login is `dark-factory-acme[bot]` and a member comments `@dark-factory-acme please rebase` on the PR of `DF-1`
- **THEN** the comment counts as a mention and `DF-1` is woken

#### Scenario: Comment by the GitHub App
- **WHEN** the bot login is `dark-factory-acme[bot]` and a comment by `dark-factory-acme[bot]` arrives
- **THEN** the event is dropped as authored by the bot

#### Scenario: Bot of a token credential
- **WHEN** the bot login is `factory-bot` and a member comments `@factory-bot-x hello`
- **THEN** the comment does not count as a mention
