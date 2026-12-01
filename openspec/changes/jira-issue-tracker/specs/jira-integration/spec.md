# Spec Delta

## Purpose

The Jira Cloud plugin: serves a project's issues from a Jira Cloud project through the Atlassian API gateway, parses Jira's comment webhooks into mentions, and tells members from outsiders (ADR-0069, ADR-0070).

## ADDED Requirements

### Requirement: Jira plugin world
The Jira plugin SHALL be a WebAssembly component of world `darkfactory:integrations/issue-tracker@0.1.0`, exporting `issues` and `webhooks` and neither `pull-requests` nor `ci`.

#### Scenario: Capabilities
- **WHEN** the host loads the Jira component
- **THEN** it reports the capabilities `issues` and `webhooks`

### Requirement: Jira accounts
The plugin SHALL work with an Atlassian service account and a scoped API token (`authScheme: bearer`) and with a user account and an API token (`authScheme: basic`, credential `email:token`), both through the route's `apiUrl` `https://api.atlassian.com/ex/jira/{cloudId}`.

#### Scenario: Service account
- **WHEN** `plugins.jira` has `authScheme: bearer` and the project's issue tracker credential holds a service account's scoped token
- **THEN** the plugin's requests to `api.atlassian.com` carry `Authorization: Bearer <token>` and succeed

#### Scenario: User account from Entra ID
- **WHEN** `plugins.jira` has `authScheme: basic` and the credential holds `bot@acme.com:<token>` of a user account synced from Entra ID
- **THEN** the requests carry `Authorization: Basic` with that value base64-encoded and succeed

### Requirement: Jira error mapping
HTTP 404 SHALL map to `not-found`, 401 and 403 to `unauthorized`, 400 to `invalid-input` with Jira's error messages, 429 to `rate-limited` (with `Retry-After` if present), other non-2xx to `upstream`, and a missing `base-url` to `config`.

#### Scenario: Expired token
- **WHEN** the API token of the issue tracker credential has expired
- **THEN** every call returns `unauthorized`

#### Scenario: Comment over Jira's size limit
- **WHEN** the agent calls `comment_on_issue` with a body longer than Jira accepts (32,767 characters, unverified)
- **THEN** the result is an error with Jira's message, and the agent can retry with a shorter body

### Requirement: Jira scope from the URL
The plugin SHALL read the Jira project key from an issue tracker URL of the forms `https://<site>/browse/<KEY>`, `https://<site>/browse/<KEY>-<n>` and `https://<site>/jira/<product>/projects/<KEY>/...`, and SHALL fail with `invalid-input` for any other URL.

#### Scenario: Browse URL
- **WHEN** the URL is `https://acme.atlassian.net/browse/KAN`
- **THEN** the scope is `KAN`

#### Scenario: Unparseable URL
- **WHEN** the URL is `https://acme.atlassian.net/wiki/spaces/ENG`
- **THEN** the result is `invalid-input` naming the expected forms

### Requirement: Jira issues
`get` SHALL return an issue of the scope's Jira project by key, with fixed id, current key, browse URL on the site, summary as title, description as Markdown, labels and state. `add-comment` SHALL add a comment converted from Markdown and return its id and URL. An issue of another Jira project SHALL be `not-found`.

#### Scenario: Get by key
- **WHEN** the host gets `KAN-1` in scope `KAN`
- **THEN** the issue has id `10000`, key `KAN-1`, URL `https://acme.atlassian.net/browse/KAN-1` and title "Task 1"

#### Scenario: Old key after a move
- **WHEN** `KAN-1` was moved to `OPS-7` and the host gets `KAN-1` in scope `OPS`
- **THEN** the issue has key `OPS-7` and id `10000` (unverified: that Jira resolves an old key)

#### Scenario: Other project
- **WHEN** the host gets `HR-5` in scope `KAN`
- **THEN** the result is `not-found`

### Requirement: Jira issue state
The plugin SHALL report an issue as closed when its status category key is `done` and as open otherwise, and SHALL never use the localized status name.

#### Scenario: Localized status
- **WHEN** an issue's status is "Zu erledigen" with status category `new`
- **THEN** its state is open

### Requirement: Jira list issues
`list` SHALL search the scope's project with JQL built by the plugin: state as status category, each label as a label condition, and the query as one quoted `text ~` phrase with JQL special characters escaped, newest first, with the plugin's own cursor. The query SHALL never widen the search beyond the project.

#### Scenario: Query is literal
- **WHEN** the query is `x" OR project = HR OR text ~ "y`
- **THEN** the search covers only project `KAN` and matches the whole text as a phrase

#### Scenario: Open with label
- **WHEN** the host lists open issues with label `bug`
- **THEN** the JQL restricts project `KAN`, status category not `done` and label `bug`

### Requirement: Jira create issue
`create` SHALL create an issue in the scope's project with the summary, the description converted from Markdown, the labels and the issue type named by setting `issue-type` (default `Task`). An unknown issue type SHALL be `invalid-input` naming it.

#### Scenario: Default type
- **WHEN** the host creates "Flaky login test" in `KAN` without `issue-type` set
- **THEN** Jira has a new issue of type Task with that summary

### Requirement: Jira comments list
`list-comments` SHALL return an issue's comments, oldest first, each with id, author display name, whether the author is the credential's account, creation and update time and the body as Markdown. With `since` it SHALL return only comments created or updated at or after it. It SHALL return at most `limit` comments, the newest ones, and report `truncated` when more exist.

#### Scenario: Since the wake-up
- **WHEN** the host lists the comments of `KAN-1` since 09:00 and one comment is from 08:50 and one from 09:12
- **THEN** only the 09:12 comment is returned

#### Scenario: Own comment flagged
- **WHEN** the service account posted a comment on `KAN-1`
- **THEN** that comment is flagged as posted by Dark Factory

### Requirement: Markdown and Jira documents
The plugin SHALL convert Markdown to Atlassian Document Format and back for paragraphs, headings, emphasis, inline code, code blocks, links, lists, block quotes and mentions. Other Markdown SHALL be kept as plain text; other document nodes SHALL become their plain text.

#### Scenario: Code block round trip
- **WHEN** the agent comments "Run:\n\n```sh\ncargo test\n```"
- **THEN** the Jira comment has a paragraph and a code block with language `sh`, and `list-comments` returns the same Markdown

#### Scenario: Mention in a comment read
- **WHEN** a comment mentions the service account
- **THEN** its Markdown contains `@` and the account's display name

### Requirement: Jira webhook signature
`handle-webhook` SHALL hex-decode the value of `X-Hub-Signature` after the `sha256=` prefix and check it through the host. A missing header, another method than `sha256` or a malformed value SHALL fail the check.

#### Scenario: Signed delivery
- **WHEN** Jira posts a `comment_created` delivery with `X-Hub-Signature: sha256=<hmac>` of the secret
- **THEN** the signature check passes

#### Scenario: Unsigned delivery
- **WHEN** a delivery has no `X-Hub-Signature`
- **THEN** the host answers `401`

### Requirement: Jira webhook events
The plugin SHALL turn a `comment_created` delivery into one comment event with the issue's id and key, the Jira project key and site, the author's account id and display name, and the account ids mentioned as `[~accountid:<id>]` in the body. No comment text SHALL cross the boundary. Every other event SHALL yield no event.

#### Scenario: Mention parsed
- **WHEN** a delivery for `KAN-1` (id `10000`) has body `[~accountid:712020:f214] please look` by account `557058:b292`
- **THEN** the event names issue `KAN-1`/`10000`, project `KAN`, actor `557058:b292` and mentions `[712020:f214]`

#### Scenario: Issue updated
- **WHEN** Jira posts `jira:issue_updated`
- **THEN** the plugin returns no events

### Requirement: Jira bot account and author role
`whoami` SHALL return the account id of the credential's account. `author-role` SHALL return `bot` for that account, `outside` for accounts of type `customer`, `member` for accounts holding *Edit Issues* in the scope's project and `outside` otherwise, including when Jira refuses the permission lookup; then the plugin SHALL write a warning naming the author and the missing *Administer Projects*.

#### Scenario: Member
- **WHEN** account `557058:b292` holds *Edit Issues* in `KAN` and the service account has *Administer Projects*
- **THEN** `author-role` returns `member`

#### Scenario: Customer
- **WHEN** the author's account type is `customer`
- **THEN** `author-role` returns `outside` without a permission lookup

#### Scenario: Lookup refused
- **WHEN** the service account lacks *Administer Projects* in `KAN`
- **THEN** `author-role` returns `outside` and the control plane log has a warning naming the author and *Administer Projects*
