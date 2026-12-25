# Forgejo plugin

WASI component implementing world `forge` of `contract/wit/integrations` (`pull-requests`,
`issues`, `webhooks`, `ci` and `contents`) for Forgejo. Built for `wasm32-wasip2`; run by `df-plugins`. The plugin never sees
credentials: the host adds `Authorization`.

```bash
cargo build -p forgejo-plugin --target wasm32-wasip2 --release   # target/wasm32-wasip2/release/forgejo_plugin.wasm
wasm-tools component wit target/wasm32-wasip2/release/forgejo_plugin.wasm
```

Exports: `pull-requests`, `issues`, `webhooks`, `ci`, `contents`. Imports: `wasi:http`, `wasi:config`, `wasi:io`, `wasi:clocks`,
`wasi:cli` (pulled in by `std`) and `darkfactory:integrations/types`.

Title prefixes, timestamps, the stderr log and the `wasi:http` transport are shared with the other forge plugin in `plugins/forge-common`.

## Configuration (`wasi:config/store`)

`base-url` is set by the host from the project; all other keys come from `plugins.forgejo.settings` in the instance configuration.

| Key | Required | Default | Effect |
|---|---|---|---|
| `base-url` | yes | none | Scheme and authority of Forgejo (no path; sub-path installs are unsupported) → a path is a `config` error. Missing → `config` error. |
| `wip-prefixes` | no | `WIP:,[WIP]` | Work-in-progress title prefixes; the first one marks drafts. |

## API calls

| Operation | Forgejo endpoint |
|---|---|
| `create` | `POST /api/v1/repos/{owner}/{repo}/pulls` |
| `find-open` | `GET /api/v1/repos/{owner}/{repo}/pulls?state=open&page=N&limit=50`, filtered by head and base branch; pages are read until a match or an empty page (the server may cap `limit`) |
| `get` | `GET .../pulls/{index}` |
| `update` | `PATCH .../pulls/{index}` (preceded by a `GET` when title or draft change) |
| `merge` | `GET .../pulls/{index}` (a merged pull request with the same head is success, another head is `conflict`, a closed one `invalid-input`, a moved head `conflict` without a merge request), `GET /api/v1/repos/{owner}/{repo}` for `default_merge_style`, then `POST .../pulls/{index}/merge` with `Do` and `head_commit_id`; the success is a `200` with an empty body, `405` (not mergeable, also while Forgejo still checks a fresh pull request: "Please try again later") and `409` (head out of date) are `conflict` |
| `create-branch` | `POST .../branches` with `new_branch_name` and `old_ref_name` (`201`); an existing branch is `409` → `conflict`, an unknown `old_ref_name` is a `500` "object does not exist" that the plugin maps to `not-found` |
| `list-open` | `GET .../pulls?state=open[&poster={login}]&page=N&limit=50` until an empty page; head, head prefix, base and label are matched in the plugin, the author also by Forgejo (`poster`, needs v10 or later: `GET /api/v1/version` first, `unsupported` below). The author and labels of each entry come from `user.login` and `labels` |
| `ci.status` | `GET .../commits/{ref}/status?page=N&limit=50` until an empty page (one check per status context; the combined state is computed here); on v16 or later also, once per Actions run the checks link to, `GET .../actions/runs?run_number={number}&limit=1` (the run's id) and `GET .../actions/runs/{id}/jobs` (a bare array). A check's `target_url` is `/{owner}/{repo}/actions/runs/{number}/jobs/{position}`, without a host: the job at that position gives the check its id if the context `<workflow> / <job> (<event>)` names it, else the only job of the run with that name (positions move when a dynamic matrix expands). A `404` (run gone, Actions disabled) leaves the checks of the run without job ids, and so does a refusal or a server error, with a warning in the log. A `skipped` check counts as success |
| `ci.job-log` | v16 or later (`unsupported` naming v16 below): `GET .../actions/jobs/{id}/logs` with `Range: bytes=-4194304`; a `206` whose `Content-Range` starts after byte 0, or a body longer than 4 MiB (a server that ignores `Range`), sets `head-dropped`. A `404` (unknown or expired job) is `not-found` |
| `contents.list`, `contents.get-file` | The revision is resolved first: `GET .../branches/{name}` (`commit.id`), `GET .../tags/{name}` (`commit.sha`) or `GET .../git/commits/{sha}` (`sha`); an unknown one is `404` → `not-found`. Then `GET .../contents/{path}?ref={sha}` (each path segment percent-encoded; an empty path is `.../contents`): an array is a directory, an object a file, symlink (`target`) or submodule. `list` sorts by name, cuts at 1,000 entries (`truncated` when there were more) and fails with `invalid-input` for a file; `get-file` fails with `invalid-input` for a directory, with `too-large` when `size` exceeds 1 MiB (before decoding the base64 `content`), and returns a symlink's `target` without following it. LFS pointers are returned as stored |
| issues `get` | `GET .../issues/{index}` |
| issues `add-comment` | `POST .../issues/{index}/comments` (pull request numbers work as issue numbers) |
| issues `list` | `GET .../issues?type=issues&state=&labels=&q=&page=N&limit=50`, newest first; at most 5 pages per call, items with a `pull_request` field are dropped and labels are checked again in the plugin. The cursor is `page:offset` (the offset counts raw items of that page), so a call ending inside a page resumes there; `truncated` and a cursor when the limit or the 5 pages are reached with more to read; a `limit` of 0 is `invalid-input` |
| issues `create` | `GET .../labels?page=N&limit=50` to resolve label names to ids (an unknown label is `invalid-input` naming it, nothing is created), then `POST .../issues` with `title`, `body` and `labels` |
| issues `get` | also sets `pull-request` from the `pull_request` field of the answer; `list` and `create` return `false` |
| `list-feedback` | `GET /api/v1/user` (the bot), `GET .../issues/{index}/comments[?since=]` (PR comments, one request), `GET .../pulls/{index}/reviews`, `GET .../pulls/{index}/reviews/{id}/comments` for each of the 20 newest submitted reviews, `GET .../collaborators/{login}/permission` once per distinct non-bot author |
| `reply` | `GET .../pulls/{index}/reviews/{review-id}`, `GET .../pulls/{index}/reviews/{review-id}/comments` (a path and line without a comment in that review yields `invalid-input`), then `POST .../pulls/{index}/reviews/{review-id}/comments` with `path` and `new_position` (or `old_position` for a negative line) |

`find-open` lists and filters instead of using `GET .../pulls/{base}/{head}`, because that route
breaks for base branches containing `/`.

## Review feedback

Forgejo has no review thread id.

- Review comments of the same review with the same path and line form a thread, as Forgejo 15's UI
  shows one conversation per review and line; a reply lands in the review it answers. Comments of
  two reviews on the same line are two threads. Old-side lines are negative in Forgejo; `line` is
  the absolute number. The thread is `resolved` if any comment has a `resolver`.
- The thread id is `<review-id>:<path>:<line>` (signed line). `reply`
  parses the review id from the front and the line from the back, so paths may contain `:`. A
  malformed id, a review of another pull request (404, or a `pull_request_url` of another pull
  request) or a pending review yields `invalid-input`.
- Reviews in state `PENDING` (drafts) and `REQUEST_REVIEW` (review requests) and their comments are
  not listed.
- Roles: the login of `GET /user` is `bot`. Otherwise the repository permission `write`, `admin` or
  `owner` is `member`; anything else, including an unknown user (404), is `outside`. Forgejo
  answers 403 unless the token's account is a site admin or an admin of the repository. The plugin
  then treats the author as `outside` and writes the warning `cannot read the repository
  permission of <login>: the bot account needs repository admin; treating <login> as outside` to
  stderr, once per author and call; the call does not fail. Other lookup errors, a 401 (invalid
  credential) included, fail the call.
  `GET .../collaborators/{login}` is no fallback: it answers 404 for the repository owner and
  members of the owning organisation.
- `since` (RFC 3339, any offset) is passed to Forgejo for PR comments. Reviews are kept if submitted
  or updated at or after it, threads if one of their comments was created or updated at or after it;
  the plugin compares instants, because Forgejo writes timestamps in the server's time zone.
- `GET .../issues/{index}/comments` ignores `page` and `limit` and returns all comments, so it is
  read with one request. Reviews are read 50 per page, at most 20 pages; `truncated` is set when the
  limit stopped the listing (Forgejo lists oldest first, so the newest reviews are the missing ones).
- Forgejo has no per-thread listing and does not change a review's `updated_at` when a comment is
  added to it. The review comments of the 20 reviews submitted last are read; every review is still
  returned, and `truncated` is set when older reviews were skipped. While 20 newer reviews exist, a
  new reply in a thread of an older review is not returned.
- Every review carries `updated-at`, next to `submitted-at`.

Status: verified against Forgejo 15.0.11 in a container
(`cargo test -p df-plugins --test homelab -- --ignored review_reply`, 2026-11-03): the reply to a
thread from another user's review lands in that review at the same line, the next `list-feedback`
returns it as the last comment of the thread with role `bot`, and the UI shows it in the same
conversation; a second review on the same line stays a separate thread; a thread id used on
another pull request yields `invalid-input` (Forgejo answers 404 for the review).

## Webhooks

`handle-webhook` hex-decodes `X-Forgejo-Signature` and checks it with the host's
`webhook-signature.verify`; a missing or malformed header yields `unauthorized`. It then maps
`X-Forgejo-Event`, without network access:

| `X-Forgejo-Event` | Condition | Event |
|---|---|---|
| `pull_request_approved`, `pull_request_rejected`, `pull_request_comment` | `action` `reviewed` | review submitted: approved, changes requested, commented (a single line comment arrives as a comment review without body) |
| `pull_request` | `action` `closed` | pull request closed, `merged` from the payload |
| `issue_comment` (also for PR comments) | `action` `created` | comment created with `is_pull` and the mentioned logins |
| `action_run_failure` | – | CI failed: head is `run.prettyref`, for a `pull_request*` run the head branch in `run.event_payload`; check `run.workflow_id`, URL `run.html_url` |
| anything else | – | none |

A missing `X-Forgejo-Event` or a payload that doesn't match the event yields `invalid-input`.
Mentions are `@login` at the start or after whitespace or `(`, `[`, `{`, outside code spans and
fenced blocks; trailing `.`, `-`, `_` are dropped, duplicates (case-insensitive) are skipped.
Forgejo 15 sends no webhook for commit statuses set by an external CI.

`whoami` is `GET /api/v1/user`; `author-role` uses the role rules of [Review feedback](#review-feedback).

Fixtures: `tests/fixtures/webhooks/` are deliveries recorded from Forgejo 15, signed with
`test-secret`.

## Draft emulation

Forgejo has no draft flag in this API; a pull request is work in progress when its title starts with
a prefix from `WORK_IN_PROGRESS_PREFIXES` (default `WIP:`, `[WIP]`).

- `create` with `draft: true` sends `"<first prefix> <title>"`.
- Every response is split into `draft` and the title without the prefix (case-insensitive).
- `update` reads the current title, then sends only the title with the requested state:
  `draft: false` strips the prefix, `draft: true` adds it, a new title keeps the current state.

Status: verified against the homelab Forgejo with the default prefixes
(`cargo test -p df-plugins --test homelab -- --ignored`, 2026-10-21): creating a draft, finding it by
head and base, retitling it (stays a draft), marking it ready (prefix removed) and commenting on
the pull request and on an issue all succeed.

## Error mapping

| Forgejo response | `error` variant |
|---|---|
| 404 | `not-found` |
| 401, 403 | `unauthorized`; the message is prefixed with the request (`GET /api/v1/repos/o/r/pulls/7: <Forgejo message>`) |
| 409, or any message containing "already exists" | `conflict` |
| 422 | `invalid-input` |
| 429 (`Retry-After` in seconds if numeric) | `rate-limited` |
| other non-2xx | `upstream` (status, message) |
| missing `base-url`, transport setup failure | `config`, `transport` |
| unparsable response | `internal` |
