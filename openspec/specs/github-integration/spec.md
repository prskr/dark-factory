# github-integration Specification

## Purpose

The GitHub plugin implements pull requests and issues for GitHub (github.com and GitHub Enterprise Server) behind the forge-neutral `darkfactory:integrations@0.1.0` interfaces, hiding GitHub specifics such as its draft handling, required request headers and rate-limit responses.

## Requirements

### Requirement: Create pull request
`create` SHALL open a pull request from head into base with title and body. With `draft: true` it SHALL mark the pull request as draft in the configured draft mode; the result SHALL have `draft: true` and the title without any marker. An open pull request for the same head and base SHALL yield `conflict`.

#### Scenario: Native draft
- **WHEN** `create` is called with title "DF-1: Fix login" and `draft: true`, and `draft-mode` is not set
- **THEN** GitHub receives the unchanged title with `draft: true`, and the result has `draft: true`

#### Scenario: Draft with title prefix
- **WHEN** `draft-mode` is `title-prefix` and `create` is called with title "DF-1: Fix login" and `draft: true`
- **THEN** GitHub receives the title "WIP: DF-1: Fix login" without the draft flag, and the result has title "DF-1: Fix login" and `draft: true`

#### Scenario: Duplicate
- **WHEN** GitHub answers 422 with "A pull request already exists for o:factory/task/DF-1."
- **THEN** the result is `conflict`

#### Scenario: Drafts unsupported
- **WHEN** `draft-mode` is `native` and GitHub answers 422 with "Draft pull requests are not supported in this repository."
- **THEN** the result is `invalid-input` and its message names `draft-mode: title-prefix`

#### Scenario: Auto mode with draft support
- **WHEN** `draft-mode` is `auto` and `create` is called with `draft: true` for a repository that has draft pull requests
- **THEN** GitHub receives the unchanged title with `draft: true` in one request, and the result has `draft: true`

#### Scenario: Auto mode without draft support
- **WHEN** `draft-mode` is `auto` and GitHub answers the native draft with 422 "Draft pull requests are not supported in this repository."
- **THEN** the plugin sends the pull request once more with the title "WIP: DF-1: Fix login" and without the draft flag, logs a warning, and the result has `draft: true`

### Requirement: Find open pull request
`find-open` SHALL return the open pull request from head into base if one exists, else none. It SHALL ask GitHub with one request filtered by head (`<owner>:<branch>`) and base, and SHALL only return a pull request whose head and base branches match exactly.

#### Scenario: Recover after crash
- **WHEN** a pull request from `factory/task/DF-1` into `main` was created but not recorded
- **THEN** `find-open` returns it with number, URL and head SHA after one request

#### Scenario: No open pull request
- **WHEN** GitHub returns an empty list for head `factory/task/DF-1` and base `main`
- **THEN** the result is none

### Requirement: Update pull request
`update` SHALL change only the given fields. `draft: false` SHALL remove the draft marker in either form (native draft or title prefix), `draft: true` SHALL add it in the configured draft mode (the title prefix in `auto` mode), and a new title SHALL keep the current draft state in its current form.

#### Scenario: Ready for review with title prefix
- **WHEN** a pull request titled "WIP: DF-1: Fix login" is updated with `draft: false`
- **THEN** its title on GitHub becomes "DF-1: Fix login" and the result has `draft: false`

#### Scenario: Ready for review with native draft
- **WHEN** a native draft pull request is updated with `draft: false`
- **THEN** GitHub no longer treats it as a draft and the result has `draft: false`

#### Scenario: Mode switched with an open draft
- **WHEN** a pull request was created as draft in `title-prefix` mode, `draft-mode` is now `native`, and it is updated with `draft: false`
- **THEN** the prefix is removed from its title and no native draft change is sent to GitHub

#### Scenario: Retitle a draft
- **WHEN** a draft pull request gets the new title "DF-1: Fix login redirect"
- **THEN** it remains a draft in the same form with that title

#### Scenario: Already ready
- **WHEN** a pull request that is not a draft is updated with `draft: false`
- **THEN** no draft change is sent to GitHub and the result has `draft: false`

### Requirement: Pull request state
Pull requests SHALL be returned with state `merged` when GitHub reports a merge time, `closed` when closed without one, and `open` otherwise. A body GitHub reports as empty or missing SHALL be returned as an empty string.

#### Scenario: Merged pull request
- **WHEN** GitHub reports `state: closed` with `merged_at` set
- **THEN** the state is `merged`

#### Scenario: Empty body
- **WHEN** GitHub reports `body: null`
- **THEN** the body is empty

### Requirement: Issues
`get` SHALL return an issue's title, body, state, labels and URL; `add-comment` SHALL add a Markdown comment and return its id and URL. Pull request numbers SHALL be accepted as issue numbers.

#### Scenario: Comment on a pull request
- **WHEN** `add-comment` is called with a pull request's number
- **THEN** the comment appears on the pull request

#### Scenario: Issue without body
- **WHEN** the issue has no description
- **THEN** `get` returns an empty body

### Requirement: Draft mode setting
The setting `draft-mode` SHALL accept `native` (default), `title-prefix` and `auto`; any other value SHALL fail every call with `config` naming it. In `auto` mode a draft SHALL be created natively, and with the title prefix when GitHub answers that the repository has no draft pull requests. The setting `wip-prefixes` SHALL list the recognized title prefixes (default `WIP:,[WIP]`), the first one marking new drafts.

#### Scenario: Unknown draft mode
- **WHEN** `draft-mode` is `detect`
- **THEN** every call fails with `config` naming `detect`

#### Scenario: Custom prefix
- **WHEN** `wip-prefixes` is `Draft:` and a draft is created in `title-prefix` mode
- **THEN** GitHub receives the title "Draft: DF-1: Fix login"

### Requirement: Request headers
Every request SHALL carry a `User-Agent` naming the plugin and its version, `Accept: application/vnd.github+json` and `X-GitHub-Api-Version` from the setting `api-version` (default `2026-03-10`). The plugin SHALL NOT set `Authorization`.

#### Scenario: Headers on every request
- **WHEN** the plugin sends any request
- **THEN** it carries the three headers and no `Authorization` header of its own

#### Scenario: API version override
- **WHEN** `api-version` is `2022-11-28`
- **THEN** requests carry `X-GitHub-Api-Version: 2022-11-28`

### Requirement: API base URL
REST requests SHALL go to `base-url` including its path. GraphQL requests SHALL go to `/api/graphql` on the same host when `base-url` ends with `/api/v3`, else to `<base-url>/graphql`. A missing `base-url`, or the web host `https://github.com` as `base-url`, SHALL fail every call with `config`.

#### Scenario: github.com
- **WHEN** `base-url` is `https://api.github.com`
- **THEN** pull requests are read from `https://api.github.com/repos/<owner>/<repo>/pulls/<number>` and GraphQL requests go to `https://api.github.com/graphql`

#### Scenario: GitHub Enterprise Server
- **WHEN** `base-url` is `https://ghe.example.org/api/v3`
- **THEN** REST paths start with `/api/v3/repos/` and GraphQL requests go to `https://ghe.example.org/api/graphql`

#### Scenario: Web host as base URL
- **WHEN** `base-url` is `https://github.com`
- **THEN** every call fails with `config` naming `apiUrl: https://api.github.com`

### Requirement: Error mapping
HTTP 401 and 403 without rate-limit signal SHALL map to `unauthorized`, 404 to `not-found`, 409 and responses saying a pull request already exists to `conflict`, other 422 to `invalid-input` with GitHub's error messages, and other non-2xx to `upstream`. GraphQL errors (HTTP 200 with `errors`) SHALL map by type: `NOT_FOUND` to `not-found`, `FORBIDDEN` to `unauthorized`, `RATE_LIMITED` to `rate-limited`, any other to `upstream`.

#### Scenario: Bad token
- **WHEN** the injected token is invalid
- **THEN** every call returns `unauthorized`

#### Scenario: Missing permission
- **WHEN** GitHub answers 403 with "Resource not accessible by personal access token" and no rate-limit signal
- **THEN** the result is `unauthorized` with GitHub's message

#### Scenario: GraphQL error
- **WHEN** marking a native draft ready returns HTTP 200 with an error of type `NOT_FOUND`
- **THEN** the result is `not-found`

### Requirement: Rate limits
A 403 or 429 response SHALL map to `rate-limited` when `x-ratelimit-remaining` is `0`, a `retry-after` header is present or the message names a rate limit. Its retry-after SHALL be the `retry-after` header, else the seconds until `x-ratelimit-reset`, else 60 s.

#### Scenario: Primary rate limit
- **WHEN** GitHub answers 403 with `x-ratelimit-remaining: 0` and `x-ratelimit-reset` 600 s ahead
- **THEN** the result is `rate-limited` with a retry-after of about 600 s

#### Scenario: Secondary rate limit
- **WHEN** GitHub answers 429 with `retry-after: 30`
- **THEN** the result is `rate-limited` with a retry-after of 30 s

#### Scenario: Secondary rate limit without hint
- **WHEN** GitHub answers 403 with a message about a secondary rate limit and no `retry-after` or `x-ratelimit-remaining: 0`
- **THEN** the result is `rate-limited` with a retry-after of 60 s

### Requirement: GitHub webhook signature
`handle-webhook` SHALL strip the `sha256=` prefix of `X-Hub-Signature-256`, hex-decode the rest and check it through the host. A missing header, a missing prefix or bad hex SHALL fail the check.

#### Scenario: Legacy SHA-1 header only
- **WHEN** a request carries only `X-Hub-Signature`
- **THEN** the host answers `401`

### Requirement: GitHub webhook events
`handle-webhook` SHALL map GitHub events, by `X-GitHub-Event` and payload, to the normalized events with the repository URL, the actor's login and, where GitHub provides it, the head branch: `pull_request_review` `submitted`, `pull_request` `closed`, `check_suite` completed with `failure` or `timed_out`, `status` with `failure` or `error`, and `issue_comment` `created` with its mentioned logins. Every other event or action SHALL yield no events.

#### Scenario: Review submitted
- **WHEN** GitHub's documented `pull_request_review` example with action `submitted` and state `approved` arrives
- **THEN** the result is one review submitted event with verdict approved

#### Scenario: Failed check suite
- **WHEN** a `check_suite` event with conclusion `failure` on head branch `factory/task/DF-1` arrives
- **THEN** the result is one CI failed event for head `factory/task/DF-1`

#### Scenario: Merged pull request
- **WHEN** a `pull_request` event with action `closed` and `merged: true` arrives
- **THEN** the result is one pull request closed event with merged set

#### Scenario: Ping
- **WHEN** a `ping` event arrives
- **THEN** the result is an empty list

#### Scenario: Pull request from a fork
- **WHEN** a `pull_request_review` or `pull_request` `closed` event arrives whose `pull_request.head.repo.id` differs from `repository.id` or is null, or a `check_suite` event without `head_branch` (GitHub's value for a fork)
- **THEN** the result is an empty list

### Requirement: GitHub bot login and author role
`whoami` SHALL return the setting `bot-login` when the host sets it, and otherwise the login of the account owning the plugin's credential. `author-role` SHALL return `bot` for that account, `member` for write, maintain or admin permission on the repository, and `outside` otherwise.

#### Scenario: Triage permission
- **WHEN** `author-role` is called for a user with triage permission
- **THEN** the result is `outside`

#### Scenario: GitHub App bot
- **WHEN** the host sets `bot-login` to `dark-factory-acme[bot]`
- **THEN** `whoami` returns `dark-factory-acme[bot]` without a request to GitHub, and `author-role` for `dark-factory-acme[bot]` returns `bot`

### Requirement: List pull request feedback
`list-feedback` SHALL return the pull request's PR comments, its submitted reviews (pending reviews excluded) and its review threads with GitHub's resolved state. With `since`, it SHALL apply the time filter of the `pull-requests` contract.

#### Scenario: Resolved thread
- **WHEN** a reviewer resolved a review thread
- **THEN** that thread is returned with `resolved: true`

#### Scenario: Replies kept in their thread
- **WHEN** a reviewer comments on a line and the bot replies to that comment
- **THEN** both review comments are in one review thread

### Requirement: Author roles
Every author SHALL get role `bot` if it is the account that owns the plugin's credential, `member` if GitHub reports its association as owner, member or collaborator and its repository permission is write or admin, and `outside` otherwise, including a deleted author. When GitHub refuses the permission lookup, the author SHALL get role `outside` and the plugin SHALL write a warning that names the author; the call SHALL NOT fail.

#### Scenario: First-time contributor
- **WHEN** a user with association `FIRST_TIME_CONTRIBUTOR` comments
- **THEN** the comment's author role is `outside`

#### Scenario: Collaborator without write access
- **WHEN** a user with association `MEMBER` and repository permission `read` reviews
- **THEN** the review's author role is `outside`

#### Scenario: Permission lookup refused
- **WHEN** GitHub answers the permission lookup for a user with association `COLLABORATOR` with 403
- **THEN** the call succeeds, the user's role is `outside` and the control plane log has a warning naming the user

### Requirement: Reply in a review thread
`reply` SHALL add a reply to the review thread on GitHub. A thread id the plugin didn't issue for that pull request SHALL yield `invalid-input` or `not-found`.

#### Scenario: Reply joins the thread
- **WHEN** `reply` is called with a thread id from `list-feedback`
- **THEN** the next `list-feedback` returns the reply as the last review comment of that thread

### Requirement: Review updated-at
Every review returned by `list-feedback` SHALL carry `updated-at`, the time of its last change as GitHub reports it.

#### Scenario: Edited review body
- **WHEN** a reviewer edits the body of a submitted review
- **THEN** the review's `updated-at` is the time of the edit and its `submitted-at` is unchanged

### Requirement: List open pull requests by head
`list-open` SHALL return every open pull request of the repository whose head branch in that repository equals the filter's head branch, following GitHub's pagination. Pull requests from forks SHALL NOT match.

#### Scenario: One open PR
- **WHEN** `list-open` is called with head `renovate/serde-1.x` and PR #40 `renovate/serde-1.x → main` is open
- **THEN** the result contains only PR #40

#### Scenario: Closed PR
- **WHEN** the only PR from `fix/login` is closed
- **THEN** `list-open` with head `fix/login` returns an empty list

#### Scenario: Several bases
- **WHEN** PRs #42 `fix/shared → main` and #43 `fix/shared → release/1.2` are open
- **THEN** `list-open` with head `fix/shared` returns both

### Requirement: List open pull requests with filters
`list-open` SHALL additionally filter by `head-prefix`, `author`, `label` and `base`, all optional and combined with AND. `base` SHALL be passed to the API; the head prefix, author and label SHALL be matched on the plugin side.

#### Scenario: Author filter
- **WHEN** `list-open` is called with author `renovate[bot]`, and #40 by `renovate[bot]` and #44 by `alice` are open
- **THEN** the result contains only #40

### Requirement: CI status from checks and statuses
`ci.status` SHALL combine the check runs of the ref (latest per name) and the legacy commit statuses into one list of checks. A check run of GitHub Actions SHALL carry its job id. The combined state SHALL be `failure` if any check failed, `pending` if any is still running, `success` if all succeeded, and `none` without checks.

#### Scenario: Actions and an external status
- **WHEN** the ref has the Actions check run "test" failed and an external commit status "deploy-preview" succeeded
- **THEN** `ci.status` returns state `failure`, "test" with its job id and "deploy-preview" without one

### Requirement: CI job logs
`ci.job-log` SHALL return the log of the given Actions job, at most its last 4 MiB, with the leading timestamp of every line and a leading byte order mark removed.

#### Scenario: Timestamps removed
- **WHEN** the log line is `2026-11-03T10:00:00.1234567Z error[E0425]: cannot find value`
- **THEN** the returned line is `error[E0425]: cannot find value`

### Requirement: Merge a pull request
`merge` SHALL merge an open pull request only if its head is still the given head SHA, using the repository's merge style: `merge` if the repository allows merge commits, else `squash`, else `rebase`. A moved head, a merge conflict or a failed required check SHALL be returned as `conflict` or `invalid-input` with GitHub's message; an already merged pull request with the same head SHALL count as success.

#### Scenario: Merged
- **WHEN** `merge` is called for open PR #12 with its current head SHA
- **THEN** PR #12 is merged and the call succeeds

#### Scenario: Head moved
- **WHEN** `merge` is called with a head SHA that is no longer PR #12's head
- **THEN** the call fails and PR #12 stays open

#### Scenario: Already merged
- **WHEN** `merge` is called again for PR #12 after it was merged with that head
- **THEN** the call succeeds

### Requirement: Create a branch
`create-branch` SHALL create the branch `name` at the tip of the branch `from`. If `name` already exists, it SHALL return `conflict` and leave the branch unchanged; an unknown `from` SHALL return `not-found` or `invalid-input`.

#### Scenario: Feature branch
- **WHEN** `create-branch` is called with name `factory/task/DF-30` and from `main`
- **THEN** `factory/task/DF-30` exists at the tip of `main`

#### Scenario: Branch exists
- **WHEN** `create-branch` is called for an existing `factory/task/DF-30`
- **THEN** the call fails with `conflict` and the branch is unchanged

### Requirement: List issues
`issues.list` SHALL return the repository's issues filtered by state, labels and free-text query, newest first, and SHALL NOT return pull requests. The `query` SHALL be literal text, never search syntax; double quotes in it SHALL be replaced by spaces. A `limit` of 0 SHALL yield `invalid-input`.

#### Scenario: Pull requests dropped
- **WHEN** the forge's issue list contains items with a `pull_request` key
- **THEN** those items are not in the result and the page is filled from the following forge page up to `limit`

#### Scenario: Text query
- **WHEN** `query` is "timeout"
- **THEN** the plugin searches with `is:issue repo:<owner>/<repo>` and the phrase "timeout" and returns issues only

#### Scenario: Quotes in the query
- **WHEN** `query` is `foo "bar"`
- **THEN** the plugin searches for the phrase `foo bar`

#### Scenario: Qualifier in the query
- **WHEN** `query` is `repo:other/private is:pr`
- **THEN** it is searched as literal text and every returned issue belongs to the project's repository

### Requirement: List issues paging
`issues.list` SHALL return at most `limit` issues and an opaque `next-cursor` whenever a further page can be read. The cursor SHALL resume after the last returned item, also inside a forge page; concurrent changes to the issues MAY make it skip or repeat one. `truncated` SHALL be `true` if more matching issues exist than were returned (`limit`, page limit of 5, search cap of 1,000, `incomplete_results`) and `false` otherwise.

#### Scenario: Limit reached
- **WHEN** 100 issues match and `limit` is 30
- **THEN** 30 issues are returned with `truncated: true` and a `next-cursor`

#### Scenario: Everything fits
- **WHEN** 20 issues match and `limit` is 30
- **THEN** 20 issues are returned with `truncated: false` and no `next-cursor`

#### Scenario: Incomplete results
- **WHEN** GitHub reports `incomplete_results: true` and a further page is readable
- **THEN** the result has `truncated: true` and a `next-cursor`

#### Scenario: Search cap
- **WHEN** more than 1,000 issues match
- **THEN** the result has `truncated: true` and, once the 1,000th result is returned, no `next-cursor`

#### Scenario: Cursor inside a page
- **WHEN** a call returns 10 of the 30 issues left on a forge page after PR filtering
- **THEN** the next call with its cursor starts at the 11th and repeats none

#### Scenario: Page limit
- **WHEN** more than 5 forge pages are needed to fill `limit`
- **THEN** the result has `truncated: true` and a `next-cursor` that continues after the last returned issue

### Requirement: Create issue
`issues.create` SHALL create an issue with the given title, Markdown body and labels and return it with its number and URL. A label that does not exist SHALL yield `invalid-input` naming the label, and no issue SHALL be created.

#### Scenario: Issue with labels
- **WHEN** `create` is called with labels `bug` and `ui`
- **THEN** the issue exists with both labels and the result has its URL

#### Scenario: Unknown label
- **WHEN** a label does not exist in the repository
- **THEN** `create` returns `invalid-input` naming the label

### Requirement: Pull request flag on issues
`issues.get` SHALL set `pull-request` to true if the number belongs to a pull request and to false otherwise; `list` and `create` SHALL return `false`.

#### Scenario: Pull request number
- **WHEN** `get` is called with the number of a pull request
- **THEN** the result has `pull-request: true`

#### Scenario: Issue number
- **WHEN** `get` is called with the number of an issue
- **THEN** the result has `pull-request: false`

### Requirement: GitHub App bot in feedback
When the bot login ends with `[bot]`, an author in the pull request feedback whose actor type is `Bot` and whose login is the bot login without `[bot]` SHALL get role `bot`. An author of another actor type with that login SHALL NOT.

#### Scenario: App bot in feedback
- **WHEN** `bot-login` is `dark-factory-acme[bot]` and the feedback has a PR comment whose author has actor type `Bot` and login `dark-factory-acme`
- **THEN** the comment's author role is `bot`

#### Scenario: User with the slug as login
- **WHEN** `bot-login` is `dark-factory-acme[bot]` and a PR comment's author has actor type `User` and login `dark-factory-acme`
- **THEN** the comment's author role is not `bot`

### Requirement: Repository contents
The plugin SHALL export `contents`. It SHALL first resolve the revision to a commit, then read the directory or file at that commit through GitHub's contents API, so both the content and the named commit come from the same snapshot. Git LFS pointer files SHALL be returned as stored, not resolved.

#### Scenario: List at a branch
- **WHEN** `list` is called for path `.dark-factory` at branch `main`
- **THEN** the plugin returns the directory's entries and the commit `main` pointed to

#### Scenario: Directory above GitHub's listing limit
- **WHEN** `list` is called for a directory and GitHub returns exactly 1,000 entries, its listing limit
- **THEN** the plugin returns those entries marked truncated

#### Scenario: Large file not decoded
- **WHEN** `get-file` is called for a file of 2 MiB
- **THEN** the plugin returns `too-large` with size 2,097,152
