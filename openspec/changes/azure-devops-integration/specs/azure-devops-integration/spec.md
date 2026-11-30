# Spec Delta

## Purpose

Connects Dark Factory to Azure DevOps Services: pull requests, reviews and merges in Azure Repos, work items as issues, Azure Pipelines as CI and service hooks as webhooks, behind the forge-neutral plugin interfaces.

## ADDED Requirements

### Requirement: Repository and API addressing
The plugin SHALL take the organisation and project from the first and second segment of the repository namespace and send every request to `<base-url>/{organization}/{project}/_apis/...` with `api-version=7.1` (preview versions only where an operation needs one). A namespace without exactly two segments SHALL fail as `invalid-input`.

#### Scenario: Pull request of a project with a space
- **WHEN** the plugin reads PR 7 of namespace `acme/My Project`, repository `api`
- **THEN** it requests `GET https://dev.azure.com/acme/My%20Project/_apis/git/repositories/api/pullrequests/7?api-version=7.1`

#### Scenario: Namespace without a project
- **WHEN** a call names namespace `acme`
- **THEN** it fails as `invalid-input` naming the expected form `organization/project`

### Requirement: Native draft pull requests
The plugin SHALL create pull requests with `isDraft` as requested, read the draft state only from `isDraft`, and change it with a single update of `isDraft`. Titles SHALL never get a draft prefix.

#### Scenario: Create a draft
- **WHEN** the host creates a draft PR from `factory/task/AZ-1` into `main`
- **THEN** Azure DevOps receives `isDraft: true`, `sourceRefName: refs/heads/factory/task/AZ-1`, `targetRefName: refs/heads/main` and the unchanged title

#### Scenario: Mark ready
- **WHEN** the host updates the PR with `draft: false`
- **THEN** Azure DevOps receives one update with `isDraft: false`

### Requirement: Existing pull request on create
`create` SHALL fail as `conflict` when Azure DevOps reports an active pull request for the same source and target branch, so the host falls back to `find-open`.

#### Scenario: Second create
- **WHEN** an active PR from `factory/task/AZ-1` into `main` exists and the host calls `create` for the same branches
- **THEN** the call fails as `conflict`

### Requirement: Pull request comments as closed threads
`pull-requests.add-comment` SHALL create a thread without file context and with status `closed`, so that a comment by Dark Factory never blocks a policy that requires resolved comments.

#### Scenario: Completion summary
- **WHEN** the host posts the completion summary on PR 7
- **THEN** a new thread on PR 7 carries the summary as its comment and has status `closed`

### Requirement: Feedback from threads and votes
`list-feedback` SHALL return threads with file context as review threads (resolved unless status `active` or `pending`), threads without file context and not created by the system as PR comments, one comment per reply, and each reviewer vote as a review: 10 and 5 `approved`, -5 and -10 `changes-requested`, with an empty body. System threads other than votes SHALL be skipped.

#### Scenario: Vote and line comment
- **WHEN** a reviewer voted -10 and commented on `src/lib.rs` line 4
- **THEN** `list-feedback` returns a review with verdict `changes-requested` and a review thread on `src/lib.rs`, line 4, not resolved

#### Scenario: Vote reset
- **WHEN** a reviewer reset the vote to 0
- **THEN** `list-feedback` returns no review for that reviewer

#### Scenario: Status update thread
- **WHEN** the PR has a system thread for a pushed update
- **THEN** it is not in the result

### Requirement: Reply in a thread
`reply` SHALL add a comment to the given thread of the given pull request. A thread id that is not a thread of that pull request SHALL fail as `not-found`.

#### Scenario: Reply
- **WHEN** the host replies "Fixed" in thread 12 of PR 7
- **THEN** thread 12 gets a comment "Fixed" whose parent is the thread's first comment

### Requirement: Merge with the allowed strategy
`merge` SHALL complete the pull request with `lastMergeSourceCommit` set to the given head, using the first strategy the repository's merge-type policy allows in the order no-fast-forward, squash, rebase, without bypassing policies and without deleting the source branch. It SHALL wait up to 30 s for the merge to finish.

#### Scenario: Squash only
- **WHEN** the target branch's policy allows only squash
- **THEN** the completion carries merge strategy `squash`

#### Scenario: Head moved
- **WHEN** the PR's source branch has a newer commit than the given head
- **THEN** `merge` fails as `conflict`

#### Scenario: Blocked by policy
- **WHEN** a required reviewer policy is not met
- **THEN** `merge` fails as `conflict` naming the blocking policy, and the PR stays active

#### Scenario: Already merged
- **WHEN** the PR is completed with the given head as its last source commit
- **THEN** `merge` succeeds without a request that changes it

### Requirement: Work items as issues
`issues` SHALL serve the work items of the repository's project (organisation and project from the namespace), with the work item id as issue number. Tags SHALL be labels; work items whose state category is Completed or Removed SHALL be closed. Descriptions SHALL be returned as Markdown; HTML descriptions SHALL be returned as text without tags.

#### Scenario: Read a work item
- **WHEN** the host reads work item 42 with state "Done", tags `bug; ui` and a Markdown description
- **THEN** the issue has number 42, state closed, labels `bug` and `ui`, and the description as written

#### Scenario: HTML description
- **WHEN** work item 43's description is `<div>Fix <b>login</b></div>`
- **THEN** the body is `Fix login`

### Requirement: Create work items
`create` SHALL create a work item of the type in setting `work-item-type` (default `Issue`) with the title, the body as Markdown description and the labels as tags. An unknown tag or work item type SHALL fail as `invalid-input` naming it, and nothing is created.

#### Scenario: Agile project
- **WHEN** `work-item-type` is `User Story` and the host creates "Add export"
- **THEN** a User Story "Add export" exists with a Markdown description

#### Scenario: Unknown tag
- **WHEN** the host creates a work item with label `nope`, which no work item in the project has
- **THEN** the call fails as `invalid-input` naming `nope`

### Requirement: List work items
`list` SHALL query work items of the project's configured type with WIQL, newest first, filtered by state category, by all given tags and, with a query, by `Contains Words` on title and description. The cursor SHALL be an offset into the query result; `truncated` SHALL be set when more matches exist.

#### Scenario: Open bugs
- **WHEN** the host lists open work items with label `bug`, limit 10
- **THEN** the result holds at most 10 open work items tagged `bug`, newest first, with a cursor when more exist

### Requirement: Work item comments
`add-comment` SHALL use the work item comments API with format Markdown.

#### Scenario: Progress comment
- **WHEN** the host comments "Pull request opened" on work item 42
- **THEN** work item 42 has that comment in Markdown format

### Requirement: CI checks of a ref
`ci.status` SHALL resolve the ref to a commit, return one check per job of the newest build of each pipeline for that commit (name `<pipeline> / <job>`, job id `{buildId}/{logId}`, URL of the build), and add the commit statuses without job id. A failed, cancelled or partially succeeded job SHALL be `failure`, an unfinished one `pending`.

#### Scenario: Failed job
- **WHEN** build 900 of pipeline `ci` for the commit has job `test` failed with log 17
- **THEN** `ci.status` returns `failure` and the check `ci / test` with job id `900/17`

### Requirement: CI checks of a pull request
With a pull request number, `ci.status` SHALL also return the jobs of the newest build of each pipeline on `refs/pull/<number>/merge` and the pull request's statuses, because policy builds run on that ref and not on the head commit.

#### Scenario: Failed policy build
- **WHEN** the policy build 619899 on `refs/pull/70374/merge` failed and the host asks for PR 70374
- **THEN** `ci.status` returns `failure` with the failed job of build 619899

### Requirement: CI job logs
`ci.job-log` SHALL return at most the last 4 MiB of the timeline log named by the job id, without the leading timestamp of each line. A malformed id SHALL fail as `invalid-input`, an unknown or deleted one as `not-found`.

#### Scenario: Log of a job
- **WHEN** the host reads job `900/17`
- **THEN** the plugin requests log 17 of build 900 and returns its end without timestamps

#### Scenario: Malformed id
- **WHEN** the host reads job `900`
- **THEN** the call fails as `invalid-input`

### Requirement: Service hook subscriptions
`ensure-subscriptions` SHALL keep one `webHooks`/`httpRequest` subscription per kind: PR updated filtered to reviewer votes, PR updated filtered to status changes, PR commented, failed build, work item commented. Each SHALL be filtered to the repository or project, recognized by the webhook URL, carry the secret only as the `{{webhook-secret}}` placeholder in `basicAuthCredentials`, and send `X-DF-Event` and `X-DF-Repository`.

#### Scenario: First registration
- **WHEN** the project has no subscriptions and `ensure-subscriptions` runs
- **THEN** the five subscriptions exist with the control plane's URL, each with `X-DF-Event` naming its kind and `X-DF-Repository` naming the project's repository URL, and the report says 5 created

#### Scenario: No merge-attempt subscription
- **WHEN** `ensure-subscriptions` runs
- **THEN** no subscription for `git.pullrequest.merged` exists, because Azure DevOps sends it for every merge preview of an active pull request (recorded 2026-11-30)

#### Scenario: Other subscriptions untouched
- **WHEN** the project has a subscription to another URL
- **THEN** it is neither changed nor deleted

#### Scenario: Missing permission
- **WHEN** the identity behind the credential may not edit subscriptions
- **THEN** the call fails as `unauthorized` naming the permission

### Requirement: Webhook authentication
`handle-webhook` SHALL take the password of the Basic `Authorization` header and accept the delivery only if `verify-secret` returns true. A missing or malformed header or another password SHALL be `unauthorized`. `X-DF-Event` and `X-DF-Repository` SHALL be read only after the secret was verified; a verified delivery without them SHALL be `invalid-input`.

#### Scenario: Delivery without credentials
- **WHEN** a delivery has no `Authorization` header
- **THEN** `handle-webhook` fails as `unauthorized`

#### Scenario: Subscription created by hand
- **WHEN** a delivery carries the right Basic password but no `X-DF-Event`
- **THEN** `handle-webhook` fails as `invalid-input` naming the header

### Requirement: Events parsed from the payload
`handle-webhook` SHALL return without lookups: for kind `status`, `pull-request-closed` when `status` is `completed` (merged) or `abandoned` (not merged), nothing for other status changes; for kind `build`, `ci-failed` for result `failed`, with the head from `sourceBranch`, or for a pull request build from `system.pullRequest.sourceBranch` in `parameters`. The repository SHALL be `X-DF-Repository`.

#### Scenario: Failed CI build
- **WHEN** build 619898 of `refs/heads/main` completes with result `failed`
- **THEN** the event is `ci-failed` with head `main` and the build's `_links.web.href`

#### Scenario: Failed pull request build
- **WHEN** build 619899 of `refs/pull/70374/merge` fails and `parameters` names source branch `refs/heads/feat/test`
- **THEN** the event is `ci-failed` with head `feat/test`

#### Scenario: Pull request completed
- **WHEN** a status delivery has `status: completed`
- **THEN** the event is `pull-request-closed` with merged true

#### Scenario: Draft toggled
- **WHEN** a status delivery says the pull request was marked as draft and has `status: active`
- **THEN** no event is returned

#### Scenario: Pull request build of a fork
- **WHEN** a failed build has `triggerInfo` `pr.isFork: True`
- **THEN** no event is returned

### Requirement: Events resolved through the API
For kinds `vote`, `comment` and `wi-comment`, `handle-webhook` SHALL return an unresolved event, and `resolve` SHALL complete it: the voter and verdict from the pull request's reviewers and vote threads; for a new PR comment, its thread's file context (with file: `review-submitted(commented)`, else `comment-created`) and the mention GUIDs of its raw text; for a work item comment, its author and `mentions`.

#### Scenario: Vote
- **WHEN** a member approves PR 70374 and the delivery only names "Surmann, Timo" in its message
- **THEN** `resolve` returns `review-submitted` with verdict approved, the member's GUID as actor and "Surmann, Timo" as actor name

#### Scenario: Comment mentioning the bot
- **WHEN** a member writes a top-level PR comment mentioning the service principal, and the delivery's content shows the mention as `@<display name>`
- **THEN** `resolve` reads the comment through the API and returns `comment-created` with `is-pull-request` and the service principal's GUID as mention

#### Scenario: Comment on a file
- **WHEN** a member starts a thread on `src/lib.rs`
- **THEN** `resolve` returns `review-submitted` with verdict `commented`

#### Scenario: Edited or deleted comment
- **WHEN** a comment delivery has `isDeleted: true`, or `lastContentUpdatedDate` after `publishedDate`
- **THEN** `handle-webhook` returns no event

#### Scenario: Work item mention
- **WHEN** a member mentions the service principal on work item 240757 and `System.ChangedBy` only carries a name and e-mail
- **THEN** `resolve` reads comment `commentVersionRef.commentId` and returns `comment-created` with the author's GUID and the mention GUID

### Requirement: Identities and roles
Logins SHALL be identity GUIDs and display names the identity's display name. `whoami` SHALL return the GUID of the authenticated identity: the service principal, or the user who owns the PAT. `author-role` SHALL be `bot` for that GUID, `member` for a direct or indirect member of a group in setting `member-groups` (`[Project]\` meaning the repository's project), else `outside`.

#### Scenario: Contributor
- **WHEN** a user is in an Entra group that is a member of `[Platform]\Contributors`
- **THEN** `author-role` returns `member`

#### Scenario: Bot behind a PAT
- **WHEN** the plugin entry uses `basic-token` with the PAT of user `df-bot`
- **THEN** `whoami` returns `df-bot`'s GUID and comments by `df-bot` have role `bot`

#### Scenario: Custom groups
- **WHEN** `member-groups` is `[acme]\Release Managers` and the user is only in `[Platform]\Contributors`
- **THEN** `author-role` returns `outside`

#### Scenario: Empty group list
- **WHEN** `member-groups` is set to an empty list
- **THEN** every call fails as `config` naming `member-groups`

### Requirement: Error mapping
The plugin SHALL map 401 and 403 to `unauthorized`, 404 to `not-found`, 409 to `conflict`, 400 to `invalid-input`, 429 and 503 with `Retry-After` to `rate-limited`, other non-2xx to `upstream`, and an unparsable response to `internal`. Messages SHALL carry Azure DevOps' `message` and the request method and path.

#### Scenario: Throttled
- **WHEN** Azure DevOps answers 429 with `Retry-After: 20`
- **THEN** the call fails as `rate-limited` with 20 seconds

### Requirement: Only Azure DevOps Services
The plugin SHALL serve only repositories on `dev.azure.com`. Saving a project with a repository URL on `*.visualstudio.com` SHALL be rejected with a message showing the matching `https://dev.azure.com/<organization>/...` URL.

#### Scenario: Old URL
- **WHEN** a board member saves `https://acme.visualstudio.com/Platform/_git/api`
- **THEN** the form shows an error suggesting `https://dev.azure.com/acme/Platform/_git/api` and nothing is stored
