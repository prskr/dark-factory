## MODIFIED Requirements

### Requirement: Issues
`get` SHALL return an issue's key and id (both its number as text), title, body, state, labels and URL; `add-comment` SHALL add a Markdown comment and return its id and URL. PR numbers SHALL be accepted as issue keys. The scope SHALL be the repository's `owner/name`, read from the repository URL.

#### Scenario: Comment on a PR
- **WHEN** `add-comment` is called with a PR's number
- **THEN** the comment appears on the PR

#### Scenario: Key and id
- **WHEN** `get` is called with key `7` in scope `peter/dark-factory`
- **THEN** the result has key `7` and id `7`

## ADDED Requirements

### Requirement: Forgejo issue comments
`list-comments` SHALL return an issue's comments, oldest first, each with id, author login, whether the author is the plugin's account, creation and update time and Markdown body, filtered by `since` and limited to the newest `limit` with `truncated`, as in the `issues` contract.

#### Scenario: Comments since a time
- **WHEN** issue 7 has comments at 08:50 and 09:12 and `list-comments` is called with `since` 09:00
- **THEN** only the 09:12 comment is returned

#### Scenario: Own comment flagged
- **WHEN** the bot posted a comment on issue 7
- **THEN** that comment is flagged as posted by Dark Factory
