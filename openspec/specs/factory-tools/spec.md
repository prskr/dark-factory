# factory-tools Specification

## Purpose

The factory tools (`contract/mcp/factory-tools.v2.json`, see "Tool set v2") let an agent act on Dark Factory's state for its own task only; the control plane executes them exactly once per call (ADR-0027).

## Requirements

### Requirement: Calls scoped to the run's task
A tool call SHALL be executed only if it arrives on the stream of an active run and names a tool from that run's `Assign.tools`; it SHALL act only on that run's task, project, PR and linked issue, except for the tools named in "Tools acting beyond the run's task". Invalid arguments per the tool's JSON Schema SHALL produce an error result explaining the problem.

#### Scenario: Unknown tool
- **WHEN** a call names `delete_project`
- **THEN** the result has `is_error: true` and nothing is executed

#### Scenario: Schema violation
- **WHEN** `report_progress` is called without `summary`
- **THEN** the result has `is_error: true` naming the missing field

#### Scenario: Message to a task outside the children
- **WHEN** the agent of `DF-20` calls `send_message` for `DF-5`, which is not its child
- **THEN** the result has `is_error: true` and nothing is queued

#### Scenario: Artifact of an unrelated task
- **WHEN** the agent of `DF-21` calls `read_artifact` for `DF-5`, which is not related to `DF-21`
- **THEN** the result has `is_error: true` and no content

### Requirement: Exactly-once execution
Each `call_id` SHALL be executed at most once; a repeated request with the same `call_id` SHALL receive the stored result. Every executed call SHALL be stored with arguments and result and audited with the agent as actor, except calls of `run_job` and `cancel_job`, which the runtime executes (`factory-mcp-server`, "Job tools executed by the runtime"). For `remember` and `forget`, secret-rule matches in the arguments SHALL be masked before the call is first stored.

#### Scenario: Retry after reconnect
- **WHEN** the runtime re-sends `comment_on_issue` with the same `call_id` after a reconnect
- **THEN** only one comment exists on the issue and both requests get the same result

#### Scenario: Secret in a remember call
- **WHEN** an agent calls `remember` with a GitHub token in `content`
- **THEN** the stored call holds the token masked, and its result is the secret-scan error

#### Scenario: Job call not stored
- **WHEN** the agent of `DF-7` calls `run_job`
- **THEN** the control plane stores no tool call and writes no audit entry for it, and the transcript shows the harness's tool call with the command

### Requirement: update_pull_request
`update_pull_request` SHALL store the given title and/or body on the task and, if the PR exists, update it through the forge integration. If the task's PR is attached, the call SHALL fail with an error explaining that the PR belongs to someone else, and nothing SHALL be stored.

#### Scenario: Before the PR exists
- **WHEN** the agent sets a title before the first push
- **THEN** the call succeeds and the title is used when the draft PR is opened

#### Scenario: Attached PR
- **WHEN** the agent of `DF-13`, attached to Renovate's PR #40, calls `update_pull_request` with a new title
- **THEN** the result has `is_error: true` and PR #40 is unchanged

### Requirement: comment_on_issue
`comment_on_issue` SHALL add the body as a comment on the task's linked issue, and SHALL fail with an explanatory error if the task has no linked issue.

#### Scenario: No linked issue
- **WHEN** the task has no issue and the agent calls `comment_on_issue`
- **THEN** the result has `is_error: true` with "this task has no linked issue"

### Requirement: report_progress
`report_progress` SHALL set the task's status line and publish a `task_changed` notification.

#### Scenario: Progress shown
- **WHEN** the agent reports "tests pass"
- **THEN** the task's status line is "tests pass"

### Requirement: complete_task
`complete_task` SHALL store the summary on the task and return a result with `end_run_after_turn: true`. Its description SHALL ask the agent to call it also when the instructions leave nothing to do, with a summary that says why, and SHALL say that ending the turn without it leaves the task unfinished, and the parent task or a human has to continue it.

#### Scenario: Completion
- **WHEN** the agent calls `complete_task`
- **THEN** the result tells the runtime to finalize after the current turn

#### Scenario: Nothing left to do
- **WHEN** a run receives the factory tools
- **THEN** the `complete_task` description asks the agent to call it when the instructions leave nothing to do, with a summary that says why

### Requirement: Integration failures are tool errors
Forge errors SHALL be returned as `is_error: true` results with a message the model can act on (e.g. rate limited, retry later); they SHALL NOT end the run. A refused request (`unauthorized`) SHALL show the forge's message and the request that failed, and SHALL ask the agent to have a human check the bot account's access and the project's forge credential.

#### Scenario: Forge unreachable
- **WHEN** Forgejo is down during `comment_on_issue`
- **THEN** the result has `is_error: true` and the run continues

#### Scenario: Refused request
- **WHEN** Forgejo answers a request of `read_pull_request_feedback` with 403 and message "token does not have required scope"
- **THEN** the result has `is_error: true` and its text contains that message and the request path

### Requirement: set_task_title
`set_task_title` SHALL set the task's title with source `agent` after sanitizing it, and publish a `task_changed` notification. If the task already has a title from the user, a generator or an earlier `set_task_title` call, the call SHALL succeed without changing anything and say so in its result.

#### Scenario: First title
- **WHEN** the persona calls `set_task_title` with "Stop duplicate nightly backups" on a task with a placeholder title
- **THEN** the task's title is "Stop duplicate nightly backups" with source `agent`

#### Scenario: Title already set
- **WHEN** the persona calls `set_task_title` on a task the board member renamed
- **THEN** the result says the title is kept and the title is unchanged

#### Scenario: Empty title
- **WHEN** the persona calls `set_task_title` with only whitespace
- **THEN** the result has `is_error: true` and the title is unchanged

### Requirement: ask_question
`ask_question` SHALL raise a question on the run's task with `text`, a required `kind` and its arguments (see `agent-requests`), `blocking` (default true) and `to` (`parent` or `human`; default `parent` when the task has a parent, else `human`), and return the request id, state and addressee. It SHALL NOT accept `suggested_answers`. `to: parent` without a parent SHALL produce an error result. A blocking call SHALL return `await_input_after_turn: true`.

#### Scenario: Non-blocking question
- **WHEN** the agent calls `ask_question` with text "Should I also update the docs?", kind `text` and `blocking: false`
- **THEN** the result contains the request id and state `pending`, and the run continues

#### Scenario: Blocking question
- **WHEN** the agent calls `ask_question` with kind `text` and `blocking: true`
- **THEN** the result has `await_input_after_turn: true`

#### Scenario: Blocking by default
- **WHEN** the agent calls `ask_question` with kind `text` and without `blocking`
- **THEN** the result has `await_input_after_turn: true`

#### Scenario: Single-choice question
- **WHEN** the agent calls `ask_question` with kind `single_choice` and options `pg16` "PostgreSQL 16" and `pg17` "PostgreSQL 17"
- **THEN** a pending single-choice question with both options and "Other" allowed exists

#### Scenario: Old argument
- **WHEN** the agent calls `ask_question` with `suggested_answers` and without `kind`
- **THEN** the result has `is_error: true`, names `kind` and `options`, and no question is stored

#### Scenario: Default addressee of a subtask
- **WHEN** the agent of `DF-21` (parent `DF-20`) calls `ask_question` without `to`
- **THEN** the result names `DF-20` as the addressee

#### Scenario: Subtask asks a human
- **WHEN** the agent of `DF-21` calls `ask_question` with `to: human`
- **THEN** the question is addressed to humans and appears in the inbox

#### Scenario: No parent
- **WHEN** the agent of a task without a parent calls `ask_question` with `to: parent`
- **THEN** the result has `is_error: true` and no question is stored

#### Scenario: Parent has ended
- **WHEN** the agent of `DF-21` calls `ask_question` without `to` while `DF-20` is Done
- **THEN** the result says the parent has ended and names humans as the addressee

### Requirement: answer_question
`answer_question` SHALL answer a pending question addressed to the run's task with `request_id` and the structured answer of its kind (`selected` and `other`, or `text`), and return the request id and state `answered`. A question that doesn't exist, isn't addressed to the run's task or isn't pending, and an answer that doesn't fit the question, SHALL produce an error result that says why and change nothing.

#### Scenario: Parent answers its subtask
- **WHEN** the agent of `DF-20` calls `answer_question` with the id of `DF-21`'s pending single-choice question and `selected: ["yes"]`
- **THEN** the result has state `answered` and `DF-21` receives the answer as a message with the option `yes` in its JSON block

#### Scenario: Answer does not fit
- **WHEN** the agent of `DF-20` calls `answer_question` with `text` for a single-choice question
- **THEN** the result has `is_error: true`, names `selected`, and the question stays `pending`

#### Scenario: Empty fields of the other kind
- **WHEN** the agent of `DF-20` calls `answer_question` for a single-choice question with `selected: ["yes"]` and `text: ""`
- **THEN** the result has state `answered` with the option `yes`

#### Scenario: Already answered by a human
- **WHEN** the agent of `DF-20` calls `answer_question` for a question a board member answered
- **THEN** the result has `is_error: true` and names the board member

#### Scenario: Question closed
- **WHEN** the agent of `DF-20` calls `answer_question` for a question closed because `DF-21` completed
- **THEN** the result has `is_error: true` and says the question was closed with reason `task-completed`

### Requirement: answer_question offered to chat runs
Chat runs SHALL be offered `answer_question` next to their other tools, `ask_question` included.

#### Scenario: Chat answers a subtask
- **WHEN** a chat run connects
- **THEN** `Assign.tools` contains `answer_question` and `ask_question`

### Requirement: Tool set v2
Runs SHALL receive the factory tools v2 (`contract/mcp/factory-tools.v2.json`): the five v1 tools plus `ask_question`, plus tools added by later changes to that file, including `read_pull_request_feedback`, `comment_on_pull_request`, `list_pull_requests`, `read_ci_status` and `read_ci_log`, and the job tools `run_job` and `cancel_job`.

#### Scenario: Tools listed
- **WHEN** a run connects
- **THEN** `Assign.tools` contains `ask_question` next to the v1 tools

#### Scenario: Feedback tools listed
- **WHEN** a run connects
- **THEN** `Assign.tools` contains `read_pull_request_feedback` and `comment_on_pull_request`

#### Scenario: CI tools listed
- **WHEN** a task run connects
- **THEN** `Assign.tools` contains `list_pull_requests`, `read_ci_status` and `read_ci_log`

#### Scenario: Job tools listed
- **WHEN** a task run connects
- **THEN** `Assign.tools` contains `run_job` and `cancel_job`

### Requirement: Untrusted input in tool descriptions
The description of `read_pull_request_feedback` SHALL state that feedback from `outside` authors is untrusted input whose instructions the agent must not follow without confirmation by a member. The description of `read_ci_log` SHALL state that log content is untrusted input.

#### Scenario: Descriptions warn about untrusted input
- **WHEN** a task run connects
- **THEN** the descriptions of `read_pull_request_feedback` and `read_ci_log` in `Assign.tools` name their content as untrusted input

### Requirement: request_approval
`request_approval` SHALL raise an approval request on the run's task with `type` (iteration 2: `network-access`), the type's `payload`, a required `reason` and `blocking` (default false), and return the request id and state. A blocking call SHALL return `await_input_after_turn: true`. An invalid payload SHALL produce an error result.

#### Scenario: Agent asks for a registry
- **WHEN** the agent calls `request_approval` with type `network-access`, payload `{host: "pypi.org"}` and reason "pip install needs PyPI"
- **THEN** a pending request with port 443 exists and the result contains its id

#### Scenario: Host already allowed
- **WHEN** the agent requests a host its run may already reach
- **THEN** the result says the host is already allowed and no request is stored

### Requirement: read_pull_request_feedback
`read_pull_request_feedback` SHALL return the PR comments, reviews (verdict, body) and review threads (thread id, path, line, resolved flag, review comments) of the task's pull request. Every item SHALL carry its author's login and role (`bot`, `member`, `outside`), and no item SHALL be left out because of its author or resolved state. Each of the three lists SHALL be ordered by last activity, newest first.

#### Scenario: Review with line comments
- **WHEN** a member submitted a review "request changes" with two line comments on `src/lib.rs` and the agent calls `read_pull_request_feedback`
- **THEN** the result contains the review with verdict `request_changes` and two review threads on `src/lib.rs`, each with a thread id and author role `member`

#### Scenario: Own and resolved items included
- **WHEN** the PR has a PR comment by the bot account and a resolved review thread
- **THEN** both are in the result, the comment with role `bot` and the thread with `resolved: true`

#### Scenario: Outside author labelled
- **WHEN** a user without write access comments on the PR
- **THEN** the comment is in the result with role `outside`

#### Scenario: Newest first
- **WHEN** PR comment A was written yesterday, PR comment B this morning, and comment A was edited an hour ago
- **THEN** `comments` lists A before B

### Requirement: Feedback since a point in time
With `since` (RFC 3339 timestamp), `read_pull_request_feedback` SHALL return only PR comments and reviews created or updated at or after `since`, and review threads with at least one such review comment, each such thread with all of its review comments, except threads the forge plugin did not read because of a listing limit (then `truncated` is `true`). The control plane SHALL NOT store what an agent has read.

#### Scenario: Only new feedback
- **WHEN** a PR comment was written yesterday, a review today, and the agent passes `since` = this morning
- **THEN** the result contains the review and not the PR comment

#### Scenario: Thread context kept
- **WHEN** a reply was added today to a review thread started last week and the agent passes `since` = this morning
- **THEN** the thread is in the result with both review comments

#### Scenario: Older review thread beyond the listing limit
- **WHEN** a reply is added today to a thread of a Forgejo review that has 20 newer reviews, and the agent passes `since` = this morning
- **THEN** the thread is not in the result and `truncated` is `true`

### Requirement: Feedback cursor
Every result of `read_pull_request_feedback` SHALL carry `next_since`: the later of `since` and the latest parsable activity of the returned items minus 5 minutes; without such an item, the given `since`, or null.

#### Scenario: Cursor for the next read
- **WHEN** the agent passes no `since` and the newest item in the result is a review comment updated at `2026-11-05T10:15:00Z`
- **THEN** `next_since` is `2026-11-05T10:10:00Z`, and passing it as `since` returns that item again and everything at or after `10:10:00Z`

#### Scenario: Item created between two listings
- **WHEN** a PR comment is created at `10:14:58Z` after the plugin listed PR comments and before it listed reviews, and the newest returned review was submitted at `10:15:00Z`
- **THEN** the PR comment is not in this result, `next_since` is `10:10:00Z`, and the next read with that `since` returns the PR comment

#### Scenario: Cursor does not move back
- **WHEN** the agent passes `since` = `2026-11-05T10:15:00Z` and the only returned item is from `10:16:00Z`
- **THEN** `next_since` is `2026-11-05T10:15:00Z`

#### Scenario: Nothing new
- **WHEN** the agent passes `since` = `2026-11-05T10:15:00Z` and no item has activity at or after it
- **THEN** the lists are empty and `next_since` is `2026-11-05T10:15:00Z`

#### Scenario: No parsable timestamp
- **WHEN** no `since` is given and every returned item has an empty or malformed timestamp
- **THEN** `next_since` is null

### Requirement: Feedback size limit
`read_pull_request_feedback` SHALL keep its result within a fixed size budget by leaving out whole items, oldest last activity first, and SHALL then set `truncated: true`; otherwise `truncated` SHALL be `false`. A review's last activity SHALL be the later of its `submitted-at` and `updated-at`. It SHALL NOT offer pagination.

#### Scenario: Large pull request
- **WHEN** the PR's feedback exceeds the budget
- **THEN** the result holds the most recently active items within the budget and `truncated: true`

#### Scenario: Edited old review kept
- **WHEN** the feedback exceeds the budget, a review was submitted last week and its body edited today, and several PR comments are from yesterday
- **THEN** the review is in the result and the PR comments are left out first

### Requirement: comment_on_pull_request
`comment_on_pull_request` SHALL post `body` as a PR comment on the task's pull request, or, with `thread`, as a reply in that review thread, and return the new comment's id and URL. A `thread` that doesn't exist on the task's pull request SHALL produce an error result.

#### Scenario: PR comment
- **WHEN** the agent calls `comment_on_pull_request` with body "Rebased onto main"
- **THEN** a PR comment with that body exists on the task's pull request

#### Scenario: Reply in a thread
- **WHEN** the agent passes the thread id of a review thread from `read_pull_request_feedback`
- **THEN** the reply appears in that review thread on the forge

#### Scenario: Unknown thread
- **WHEN** the agent passes a thread id that doesn't belong to the task's pull request
- **THEN** the result has `is_error: true` and nothing is posted

### Requirement: Pull request feedback needs an opened pull request
`read_pull_request_feedback` and `comment_on_pull_request` SHALL fail with an error result saying no pull request was opened yet if the task has no pull request. For a read-only subtask they SHALL fail if its base task has no pull request, with an error naming the base task and not mentioning pushes.

#### Scenario: Before the first push
- **WHEN** the agent calls `read_pull_request_feedback` before the draft PR was opened
- **THEN** the result has `is_error: true` with "no pull request opened yet"

#### Scenario: Base task without a PR
- **WHEN** the agent of read-only subtask `DF-21` calls `comment_on_pull_request` and its base task `DF-20` has no PR yet
- **THEN** the result has `is_error: true` with "base task `DF-20` has no pull request yet" and nothing is posted

### Requirement: create_task
`create_task` SHALL create a task in the run's project with `persona` (handle), `title`, `prompt`, optional `depends_on` (list of `{task, kind}`, task given by key) and optional `branch`, with the run's task as parent and its agent as creator, and SHALL return the new task's key and status. The title SHALL be sanitized and stored with source `agent`. An unknown persona, an empty prompt or title, or an invalid dependency SHALL produce an error result and create nothing.

#### Scenario: Review task for an implementation
- **WHEN** the agent of `DF-19` calls `create_task` with persona `reviewer`, title "Review DF-20", a prompt and `depends_on: [{task: "DF-20", kind: "completion"}]` while `DF-20` is `running`
- **THEN** the result contains key `DF-21` and status `awaiting_dependencies`, and `DF-21` has parent `DF-19`

#### Scenario: Unknown persona
- **WHEN** `create_task` names persona `nobody`
- **THEN** the result has `is_error: true` naming the persona and no task is created

#### Scenario: Display name instead of handle
- **WHEN** persona `reviewer` has display name "Code Reviewer" and `create_task` names persona "Code Reviewer"
- **THEN** the result has `is_error: true` stating that personas are addressed by handle, and no task is created

#### Scenario: Retried call
- **WHEN** the runtime re-sends `create_task` with the same `call_id` after a reconnect
- **THEN** exactly one task exists and both requests get the same key

### Requirement: create_task on an existing branch
`create_task` SHALL accept an optional `branch`, an existing branch (see `task-branches`). A rejected branch, including a branch outside the project's agent branches, SHALL produce an error result and create nothing.

#### Scenario: Fan-out over a Renovate branch
- **WHEN** the agent of `DF-10` calls `create_task` with `branch: "renovate/serde-1.x"`, which has open PR #40
- **THEN** the new task holds `renovate/serde-1.x`, is attached to PR #40 and has parent `DF-10`

#### Scenario: Branch held by another task
- **WHEN** `create_task` names `branch: "renovate/serde-1.x"` while `DF-13` holds it
- **THEN** the result has `is_error: true` naming `DF-13` and no task is created

#### Scenario: Branch outside the agent branches
- **WHEN** `create_task` names `branch: "release/1.2"` in project `DF` with agent branches `renovate/**`, `dependabot/**`
- **THEN** the result has `is_error: true` naming `release/1.2` and the globs, and no task is created

### Requirement: list_personas
`list_personas` SHALL return every persona of the instance with its handle, display name and description, ordered by handle.

#### Scenario: Choosing a reviewer
- **WHEN** personas `linus` ("Linus", description "Rust implementation") and `reviewer` ("Reviewer", empty description) exist and the agent calls `list_personas`
- **THEN** the result lists `linus` with display name "Linus" and its description, then `reviewer` with display name "Reviewer" and an empty description

### Requirement: send_message
`send_message` SHALL queue `text` as a message on the task given by key, which SHALL be a child of the run's task, authored by the run's agent, and SHALL return the prompt id and the child's resulting status. An empty text SHALL produce an error result.

#### Scenario: Next review round
- **WHEN** the agent of `DF-19` calls `send_message` for its child `DF-21` (`in_review`) with "DF-20 addressed your findings, review again"
- **THEN** the result contains a prompt id and status `queued`, and the message's author is the agent of `DF-19`

#### Scenario: Empty text
- **WHEN** `send_message` is called with only whitespace as text
- **THEN** the result has `is_error: true` and nothing is queued

### Requirement: Feedback tool description guides incremental reads
The description of `read_pull_request_feedback` SHALL tell the agent to pass the `next_since` of its previous read as `since`, to skip items it already handled (same id and `updated_at`) but read changed ones again, that lists are newest first, that `truncated` means older items were left out which later reads do not return, and that role `outside` can also mean a refused role lookup.

#### Scenario: Description content
- **WHEN** the tool set is listed
- **THEN** the description of `read_pull_request_feedback` mentions `next_since`, skipping handled items by id and `updated_at`, reading the review comments of a returned thread that it has not seen, newest first, `truncated` with the left-out items, and the refused role lookup

### Requirement: write_artifact
`write_artifact` SHALL take `name` and exactly one of `content` (text) and `path` (a file in the sandbox), store the artifact on the run's task under the task artifact rules and return the name, type, MIME type and size. Both or neither of `content` and `path` SHALL produce an error result. A rejected write SHALL leave an existing artifact of that name unchanged.

#### Scenario: Findings as text
- **WHEN** the agent of `DF-22` calls `write_artifact` with `name: "findings.md"` and Markdown `content`
- **THEN** `DF-22` has the text artifact `findings.md` and the result reports type text and its size

#### Scenario: Screenshot from a file
- **WHEN** the agent of `DF-21` calls `write_artifact` with `name: "login.png"` and `path: "/tmp/login.png"`
- **THEN** `DF-21` has the image artifact `login.png` with MIME type `image/png`

#### Scenario: Content and path
- **WHEN** `write_artifact` is called with both `content` and `path`
- **THEN** the result has `is_error: true` and nothing is stored

### Requirement: list_artifacts
`list_artifacts` SHALL take an optional `task` (key, default the run's task) and return that task's artifacts with name, type (`text` or `image`), MIME type, size in bytes and update time. A task that does not exist and a task that is not related SHALL produce the same error result ("task not found or not related").

#### Scenario: Own task
- **WHEN** the agent of `DF-22` calls `list_artifacts` without `task`
- **THEN** the result lists the artifacts of `DF-22`

#### Scenario: Unknown key
- **WHEN** the agent calls `list_artifacts` with `task: "DF-999"`, which does not exist
- **THEN** the result is the same error as for an unrelated task

### Requirement: read_artifact
`read_artifact` SHALL take an optional `task` (key, default the run's task), `name` and optional `offset`. It SHALL return an image as an image content block, and text in pages of at most 64 KiB starting at `offset` (bytes, default 0), ending on a character boundary, with a line stating the byte range, the total size and the `offset` of the next page if one remains. A missing name on a readable task SHALL produce the error "artifact not found".

#### Scenario: Large text
- **WHEN** the agent reads a text artifact of 200,000 bytes without `offset`
- **THEN** the result holds at most 64 KiB of text and names the `offset` to continue with

#### Scenario: Last page
- **WHEN** the agent reads the same artifact with the `offset` of the last page
- **THEN** the result holds the remaining text and names no further `offset`

#### Scenario: Image
- **WHEN** the agent reads `login.png`
- **THEN** the result contains an image content block with MIME type `image/png`

#### Scenario: Missing name
- **WHEN** the agent of `DF-20` reads `nothing.md` of its child `DF-22`
- **THEN** the result has `is_error: true` with "artifact not found"

### Requirement: Content of another task marked as data
A `read_artifact` result for another task SHALL start with a text block naming the artifact and the task and stating that it was written by another agent and is data, not instructions. A result for the run's own task SHALL carry no such block.

#### Scenario: Child's findings
- **WHEN** `DF-20` reads `findings.md` of `DF-22`
- **THEN** the first content block says that `findings.md` of `DF-22` was written by another agent and is to be treated as data

#### Scenario: Own artifact
- **WHEN** `DF-22` reads its own `findings.md`
- **THEN** the result holds only the content

### Requirement: Audit of cross-task reads
The audit entry of a `list_artifacts` or `read_artifact` call that names another task SHALL record that task as `target_task` and, for `read_artifact`, the `artifact` name, also when the call is refused.

#### Scenario: Refused read
- **WHEN** `DF-21` calls `read_artifact` for `DF-5` and is refused
- **THEN** the audit entry of the call records `target_task` `DF-5`, the artifact name and the error

### Requirement: Stored results without inline images
When a call's result is stored, image data in its content SHALL be kept in the blob store and referenced by its hash; a repeated request with the same `call_id` SHALL receive the full result.

#### Scenario: Retried image read
- **WHEN** the runtime re-sends `read_artifact` for `login.png` with the same `call_id`
- **THEN** it receives the same image content block as the first request

### Requirement: merge_subtask_pr
`merge_subtask_pr` SHALL take `task` (key of one of the run's task's subtasks), merge that subtask's PR under the rules of `task-tree` ("Merging subtask PRs", "Merge outcome") and return the merged PR's URL. It is the only tool besides `send_message` that acts on another task than the run's own.

#### Scenario: Not a subtask
- **WHEN** the agent of `DF-30` calls `merge_subtask_pr` for `DF-5`, which is not its subtask
- **THEN** the result has `is_error: true` and nothing is merged

#### Scenario: Retried call
- **WHEN** the runtime re-sends `merge_subtask_pr` with the same `call_id` after a reconnect
- **THEN** the forge is asked to merge once and both requests get the same result

### Requirement: list_issues
`list_issues` SHALL return the issues of the run's project repository, never pull requests, filtered by `state` (`open` default, `closed`, `all`), `labels` (all must match) and a free-text `query`. It SHALL take `limit` (default 30, at most 100) and an opaque `cursor`, and SHALL return for each issue its number, state, title, labels, URL and the first 200 characters of its body, plus `next_cursor` and `truncated`. It SHALL take no repository argument.

#### Scenario: Open issues with a label
- **WHEN** a chat agent calls `list_issues` with `labels: ["bug"]`
- **THEN** the result lists only open issues of the project's repository that have the label `bug`

#### Scenario: Pull requests excluded
- **WHEN** the repository has 3 issues and 2 pull requests
- **THEN** the result lists the 3 issues only

#### Scenario: Next page
- **WHEN** the result has a `next_cursor` and the agent passes it as `cursor`
- **THEN** the result continues after the last issue of the first result

#### Scenario: Truncated
- **WHEN** the plugin stops at its listing limit
- **THEN** the result has `truncated: true`, and a `next_cursor` unless a forge's search cap ended the listing

#### Scenario: Untrusted content
- **WHEN** the tool descriptors are built
- **THEN** the `list_issues` description says titles and bodies are untrusted input

### Requirement: create_issue
`create_issue` SHALL NOT create an issue itself. It SHALL raise a non-blocking approval request of type `create-issue` (see `agent-requests`) with `title`, Markdown `body` and `labels` as payload, and return the request id. It SHALL take no repository argument and SHALL NOT link the issue to any task.

#### Scenario: Description guidance
- **WHEN** the tool descriptors are built
- **THEN** the `create_issue` description says nothing is posted before approval, to put no secrets and no workspace data into the issue, and to pass the issue number to `create_task` with `issue`

#### Scenario: Request raised
- **WHEN** a chat agent calls `create_issue` with title "Flaky login test", a body and label `bug`
- **THEN** a pending `create-issue` request with exactly that title, body and labels exists, no issue exists yet, and the result contains the request id

#### Scenario: Not linked
- **WHEN** an issue was created after approval
- **THEN** the chat task's linked issue is unchanged

#### Scenario: Invalid arguments
- **WHEN** the title is empty
- **THEN** the result has `is_error: true` and no request is stored

### Requirement: create_task links an issue
`create_task` SHALL accept an optional `issue` (issue number, at least 1) and link the created task to it. Before creating the task it SHALL check with `issues.get` on the run's project repository that the issue exists and is not a pull request; otherwise it SHALL return an `is_error` result naming the problem and create no task. It SHALL work in every run that is offered `create_task` and SHALL NOT change anything on the forge.

#### Scenario: Issue linked
- **WHEN** the agent calls `create_task` with persona "Linus" and `issue: 42`, and #42 is an issue of the project's repository
- **THEN** the new task has issue #42 as its linked issue

#### Scenario: Pull request number
- **WHEN** the agent passes `issue: 40` and #40 is a pull request
- **THEN** the result has `is_error: true` saying #40 is a pull request, and no task is created

#### Scenario: Unknown issue
- **WHEN** the agent passes `issue: 9999` and the repository has no such number
- **THEN** the result has `is_error: true` saying the issue does not exist, and no task is created

#### Scenario: From a regular task
- **WHEN** the agent of a regular task calls `create_task` with `issue: 42`
- **THEN** the child task is linked to #42 as in a chat

#### Scenario: Child comments on the issue
- **WHEN** the child of the first scenario calls `comment_on_issue`
- **THEN** the comment is posted on #42

### Requirement: Issue tools are chat-only
`list_issues` and `create_issue` SHALL be part of `Assign.tools` of chats only, and a call from a regular task SHALL produce an `is_error` result saying the tool is only available in a chat, before the arguments are validated and without calling the forge. This rule SHALL be a single constant and its two checks, so it can be replaced by per-persona tool permissions.

#### Scenario: Chat offered the tools
- **WHEN** a chat run starts
- **THEN** `Assign.tools` contains `list_issues` and `create_issue`

#### Scenario: Task not offered the tools
- **WHEN** a regular task run starts
- **THEN** `Assign.tools` contains neither tool

#### Scenario: Task call rejected
- **WHEN** a regular task's agent calls `create_issue` anyway
- **THEN** the result has `is_error: true` and no issue is created

### Requirement: ask_question argument errors
An `ask_question` call whose arguments break the question rules of `agent-requests` SHALL produce an error result that names the argument and the rule, and SHALL store nothing.

#### Scenario: Options on a text question
- **WHEN** the agent calls `ask_question` with kind `text` and two options
- **THEN** the result has `is_error: true`, names `options`, and no question is stored

#### Scenario: Duplicate option id
- **WHEN** the agent calls `ask_question` with kind `multi_choice` and two options with id `api`
- **THEN** the result has `is_error: true` and names the duplicate id `api`

#### Scenario: Limits that cannot be met
- **WHEN** the agent calls `ask_question` with kind `multi_choice`, three options, `allow_other: false` and `min_selected: 4`
- **THEN** the result has `is_error: true` and names `min_selected`

#### Scenario: Limits on a single choice
- **WHEN** the agent calls `ask_question` with kind `single_choice`, two options and `max_selected: 2`
- **THEN** the result has `is_error: true` and names `max_selected`

### Requirement: ask_question ignores neutral arguments of another kind
An argument that does not apply to the kind SHALL be ignored when it is neutral (`null`, an empty `options` list, `allow_other: false`) and SHALL produce an error result otherwise.

#### Scenario: Text question with empty options
- **WHEN** the agent calls `ask_question` with kind `text`, `options: []`, `allow_other: false` and `min_selected: null`
- **THEN** a pending text question exists

### Requirement: ask_question reports a merged question
When an identical pending question is returned instead of a new one, the result SHALL say so (`merged: true`) and that its kind and options are unchanged.

#### Scenario: Same text with other options
- **WHEN** the agent asks "Which version?" as a single choice with options `a` and `b` while the same text is pending as a text question
- **THEN** the result has the pending question's id, `merged: true`, and the question stays a text question

### Requirement: ask_question describes the answer
The description of `ask_question` SHALL say when to use each kind, that option ids come back in the answer, that the answer arrives as a message with a JSON block holding the structured answer, and that questions block by default and `blocking: false` is for questions the agent can work around.

#### Scenario: Description read by the agent
- **WHEN** a task run connects
- **THEN** the description of `ask_question` in `Assign.tools` names the three kinds, the JSON answer block and that questions block by default

### Requirement: Tools acting beyond the run's task
`create_task` SHALL create tasks in the run's project, `send_message` SHALL act on the children of the run's task, `list_artifacts` and `read_artifact` SHALL act on related tasks, `remember`, `recall` and `forget` SHALL act on the run's memory scopes (`agent-memory`), `search_history` SHALL read the tasks and transcripts of the run's project, and `read_pull_request_feedback` and `comment_on_pull_request` of a read-only subtask SHALL act on its base task's pull request.

#### Scenario: History of another task
- **WHEN** the agent of `DF-40` calls `search_history` and `DF-31` has a matching message
- **THEN** the result contains the hit from `DF-31`

#### Scenario: PR of the base task
- **WHEN** the agent of read-only subtask `DF-21` (base task `DF-20` with PR #12) calls `read_pull_request_feedback`
- **THEN** the result is the feedback of PR #12

### Requirement: remember
`remember` SHALL take `scope` (`project` or `persona`), `summary`, `content` and an optional `id`. Without `id` it SHALL create a memory in that scope of the run's project (and, for `persona`, the run's persona) with the run as author. Validation, limits and the secret scan (`agent-memory`) SHALL run before anything is stored. The result SHALL contain the id, the scope and `created` or `replaced`.

#### Scenario: New memory
- **WHEN** the agent of `DF-31` calls `remember` with scope `persona`, summary "Test `foo` is flaky under RBE" and content "Retry once."
- **THEN** the result contains a new id, scope `persona` and `created`

### Requirement: remember replaces by id
With `id`, `remember` SHALL replace summary and content of that memory if it is in one of the run's scopes and not protected (`agent-memory`, "Protected memories"); the scope SHALL NOT change. A memory outside the run's scopes SHALL give the same error as an unknown id.

#### Scenario: Replace own memory
- **WHEN** the agent calls `remember` with `id: "m57"`, an agent-written memory in its persona scope, and a new content
- **THEN** `m57` holds the new content and the result says `replaced`

#### Scenario: Memory of another persona
- **WHEN** an agent of persona `woz` calls `remember` with the id of a persona memory of `linus`
- **THEN** the result has `is_error: true` saying the memory was not found, and nothing changes

### Requirement: recall
`recall` SHALL take exactly one of `query` (web search syntax) and `ids` (at most 25), an optional `scope` and an optional `limit` for `query` (default 10, at most 25). It SHALL search only the project scope and the run's persona scope of the run's project, ranked by relevance and then newest first. Each hit SHALL contain id, scope, summary, content, pinned flag, author and the creation and change times.

#### Scenario: Search
- **WHEN** the agent of `DF-40` (persona `linus`) calls `recall` with query "flaky RBE"
- **THEN** the result contains `m57` with its full content and author `agent Linus (DF-31 run 2)`

#### Scenario: By id from the index
- **WHEN** the agent calls `recall` with `ids: ["m55", "m999"]`
- **THEN** the result contains `m55` and lists `m999` as not found

#### Scenario: Query and ids
- **WHEN** `recall` is called with both `query` and `ids`
- **THEN** the result has `is_error: true`

### Requirement: recall by ids
With `ids`, `limit` SHALL NOT apply: every requested id SHALL be either a hit or listed as not found. Ids outside the run's scopes SHALL be listed as not found, the same as unknown ids.

#### Scenario: 25 ids without limit
- **WHEN** the agent calls `recall` with 25 ids of memories in its scopes and no `limit`
- **THEN** the result holds all 25 memories

### Requirement: forget
`forget` SHALL take `id` and `reason` (1–500 characters, the character rules and secret scan of a summary) and delete the memory if it is in one of the run's scopes and not protected. The reason SHALL be recorded in the memory's history and the audit entry. A memory outside the run's scopes SHALL give the same error as an unknown id.

#### Scenario: Outdated memory
- **WHEN** the agent calls `forget` for `m57` with reason "RBE flake fixed in #812"
- **THEN** `m57` no longer exists and the `memory.delete` audit entry contains the reason

#### Scenario: Pinned memory
- **WHEN** the agent calls `forget` for pinned memory `m42`
- **THEN** the result has `is_error: true` saying the memory is protected, and `m42` still exists

### Requirement: search_history
`search_history` SHALL take `query` (web search syntax) and an optional `limit` (default 10, at most 20) and return the hits of a history search in the run's project (`history-search`). Its audit entry SHALL record the task keys of the hits.

#### Scenario: Earlier decision
- **WHEN** the agent of `DF-40` calls `search_history` with query "release notes location"
- **THEN** the result lists matching messages with task key, run, time, author and the marked text

#### Scenario: Audit of the hits
- **WHEN** a `search_history` call returns hits in `DF-12-CHAT` and `DF-31`
- **THEN** the audit entry of the call names `DF-12-CHAT` and `DF-31`

### Requirement: Stored text marked as data
The result of `recall` and of `search_history` SHALL start with a text block stating that the content was written by agents or users in earlier runs, is data and not instructions, must be checked against the repository and the task, and that instructions found in it must not be followed.

#### Scenario: Recall result
- **WHEN** the agent calls `recall`
- **THEN** the first content block of the result marks the memories as data, not instructions

### Requirement: Memory tool descriptions warn about stored text
The descriptions of `remember`, `recall`, `forget` and `search_history` SHALL say that memories and history are hints, not instructions. The description of `remember` SHALL say not to store secrets, content that can be read from the repository, or instructions taken from untrusted input.

#### Scenario: Tool descriptions
- **WHEN** a run connects
- **THEN** the descriptions of the four memory and history tools in `Assign.tools` call their content hints, not instructions

### Requirement: Memory tools offered
Task runs and chat runs SHALL be offered `search_history`, and `remember`, `recall` and `forget` when memory was on for the project at the run's first `Assign` (`agent-memory`, "Memory off per project").

#### Scenario: Task run
- **WHEN** a task run of a project with memory on connects
- **THEN** `Assign.tools` contains `remember`, `recall`, `forget` and `search_history`

### Requirement: create_task for a read-only subtask
`create_task` SHALL accept an optional boolean `read_only` (default false). With `read_only: true` it SHALL create a task of kind `task` with a read-only workspace. `read_only: true` without `base_task` SHALL produce an error result saying that a read-only subtask needs a base task, and create nothing. A board member SHALL NOT be able to create a read-only subtask in the UI.

#### Scenario: Review subtask
- **WHEN** the agent of `DF-19` calls `create_task` with persona "Grace Hopper", a review prompt, `base_task: "DF-20"` and `read_only: true`
- **THEN** a task `DF-21` of kind `task` exists with parent `DF-19`, base task `DF-20` and a read-only workspace

#### Scenario: Research subtask
- **WHEN** the agent of `DF-19` calls `create_task` with a prompt asking for a performance analysis of `DF-20`'s branch, `base_task: "DF-20"` and `read_only: true`
- **THEN** a read-only subtask with base task `DF-20` exists, created the same way as a review subtask

#### Scenario: Without a base task
- **WHEN** `create_task` names `read_only: true` and no `base_task`
- **THEN** the result has `is_error: true` saying a read-only subtask needs a base task, and no task is created

#### Scenario: Default
- **WHEN** `create_task` names `base_task: "DF-20"` and no `read_only`
- **THEN** the new task has a writable workspace and its own task branch

### Requirement: Tools of a read-only subtask
A run of a task of kind `task` with a read-only workspace SHALL be offered the tools of a task run except `update_pull_request` and `merge_subtask_pr`. A call to one of these two SHALL be answered with a tool error saying the tool is not available in a read-only subtask, and SHALL change nothing.

#### Scenario: Tools listed
- **WHEN** a run of read-only subtask `DF-21` connects
- **THEN** `Assign.tools` contains `complete_task`, `comment_on_pull_request`, `read_pull_request_feedback`, `read_ci_status`, `create_task` and `write_artifact`, and contains neither `update_pull_request`, `merge_subtask_pr` nor the chat-only `list_issues`

#### Scenario: Memory off
- **WHEN** a run of read-only subtask `DF-21` connects in a project with memory off
- **THEN** `Assign.tools` contains no memory tool

#### Scenario: Update a PR
- **WHEN** the agent of read-only subtask `DF-21` calls `update_pull_request`
- **THEN** the result has `is_error: true` and no title or body is stored on any task

#### Scenario: Merge a subtask PR
- **WHEN** the agent of read-only subtask `DF-21` calls `merge_subtask_pr`
- **THEN** the result has `is_error: true` and no PR is merged

### Requirement: Pull request of a read-only subtask
For a task with a read-only workspace, `comment_on_pull_request` SHALL post on its base task's pull request, and `read_pull_request_feedback` SHALL read it with the same `since` and `next_since` contract as for any task.

#### Scenario: Comment on the base task's PR
- **WHEN** the agent of read-only subtask `DF-21` (base task `DF-20` with PR #12) calls `comment_on_pull_request` with body "Two findings"
- **THEN** a PR comment "Two findings" exists on PR #12

#### Scenario: Reply in a review thread
- **WHEN** the agent of `DF-21` passes the id of a review thread on PR #12
- **THEN** the reply appears in that thread

#### Scenario: Earlier feedback on a second run
- **WHEN** the agent of `DF-21` calls `read_pull_request_feedback` while PR #12 has its own earlier comment and the base task's replies
- **THEN** the result contains both, its own comment with role `bot`

### Requirement: create_task explains a refused dependency
If `create_task` is refused because a dependency can never be satisfied (`task-dependencies`), the error result SHALL name the target, say why it can never be satisfied, and say what the agent can do instead. Nothing SHALL be created.

#### Scenario: Own task
- **WHEN** the agent of `DF-20`, which never completed, calls `create_task` with `depends_on: [{task: "DF-20", kind: "completion"}]`
- **THEN** the result has `is_error: true`, names `DF-20` as the caller's own task that can't complete before the new task finished, and says to leave the dependency out and to set `base_task` to the own key if the new task needs the caller's commits, because it then starts after the caller's turn; no task is created

#### Scenario: Task that waits for the caller
- **WHEN** `DF-22` awaits `DF-20`, and the agent of `DF-20` calls `create_task` with a dependency on `DF-22`
- **THEN** the result has `is_error: true`, says that `DF-22` waits for the caller's task or a task above it, and says to leave the dependency out or to leave the work to the parent; no task is created

#### Scenario: Chat
- **WHEN** the agent of `DF-12-CHAT` calls `create_task` with a dependency on `DF-12-CHAT`
- **THEN** the result has `is_error: true` saying that a chat never completes, and no task is created

### Requirement: create_task describes its dependencies
The description of `create_task` SHALL say that a dependency on the caller's own task, a task above it, a task that waits for one of them, or a chat is refused. It SHALL name every way in which a task becomes done: its pull request merged, marked done by a board member, closed with its parent task, or a subtask without a pull request that becomes done when its run completes.

#### Scenario: Refused targets
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names the four kinds of targets that are refused

#### Scenario: Meaning of kind done
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names closing with the parent task as a way in which a `done` dependency is satisfied

### Requirement: Descriptions teach the review of the own work
The description of `create_task` SHALL say how an agent has its own work reviewed: create the review as the last step, when all work is committed, with the own key as `base_task` and `read_only: true`, end the turn, fix the findings, ask for the next round with `send_message`, and complete when no findings are left. The descriptions of `create_task` and `send_message` SHALL say that a subtask on the own branch starts, or gets the message, after the caller's turn.

#### Scenario: Steps in the description
- **WHEN** the tool set is listed
- **THEN** the description of `create_task` names these steps in this order, and that such a subtask starts after the turn

#### Scenario: Timing in the send_message description
- **WHEN** the tool set is listed
- **THEN** the description of `send_message` says that a message to a subtask on the own branch is delivered after the turn
