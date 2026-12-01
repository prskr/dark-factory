## MODIFIED Requirements

### Requirement: Issues
`get` SHALL return an issue's key and id (both its number as text), title, body, state, labels and URL; `add-comment` SHALL add a Markdown comment and return its id and URL. Pull request numbers SHALL be accepted as issue keys. The scope SHALL be the repository's `owner/name`, read from the repository URL.

#### Scenario: Comment on a pull request
- **WHEN** `add-comment` is called with a pull request's number
- **THEN** the comment appears on the pull request

#### Scenario: Issue without body
- **WHEN** the issue has no description
- **THEN** `get` returns an empty body

#### Scenario: Key and id
- **WHEN** `get` is called with key `42` in scope `acme/web`
- **THEN** the result has key `42` and id `42`

## ADDED Requirements

### Requirement: GitHub issue comments
`list-comments` SHALL return an issue's comments, oldest first, each with id, author login, whether the author is the plugin's account, creation and update time and Markdown body, filtered by `since` and limited to the newest `limit` with `truncated`, as in the `issues` contract.

#### Scenario: Comments since a time
- **WHEN** issue 42 has comments at 08:50 and 09:12 and `list-comments` is called with `since` 09:00
- **THEN** only the 09:12 comment is returned

#### Scenario: Own comment flagged
- **WHEN** the bot posted a comment on issue 42
- **THEN** that comment is flagged as posted by Dark Factory
