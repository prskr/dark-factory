## MODIFIED Requirements

### Requirement: Signature verification
A request SHALL be accepted only if the plugin verified it through the host, either as a signature the host found to be the HMAC-SHA256 of the raw body with the plugin's webhook secret, or as a shared secret the host found equal to that secret, each compared in constant time. If the plugin returns events without a successful verification, the host SHALL answer `401` and discard the events.

#### Scenario: Wrong secret
- **WHEN** a request is signed with another secret
- **THEN** the response is `401` and nothing is stored

#### Scenario: Plugin skips verification
- **WHEN** a plugin returns events without calling the verification
- **THEN** the response is `401` and the events are discarded

#### Scenario: Shared secret accepted
- **WHEN** a forge sends the plugin's webhook secret as the Basic password and the plugin passes it to the shared secret check
- **THEN** the events are processed and the response is `202`

#### Scenario: Wrong shared secret
- **WHEN** a request carries another Basic password
- **THEN** the response is `401` and nothing is stored

### Requirement: Repository match
An event SHALL only apply to tasks of a project whose repository URL matches the event's repository, compared by host, namespace and name, case-insensitively, without user info, after percent-decoding and without a trailing `.git`. A plugin SHALL yield no review, close or CI failure event for a pull request whose head branch lives in another repository than the event's (a fork, or a deleted fork), because a fork's branch can carry a task branch name.

#### Scenario: Branch name of another repository
- **WHEN** a signed review event from `git.example.org/eve/other` names head branch `factory/task/DF-1`, and project `DF` is on `git.example.org/peter/dark-factory`
- **THEN** `DF-1` is not woken

#### Scenario: Pull request from a fork
- **WHEN** a pull request on `git.example.org/peter/dark-factory` from branch `factory/task/DF-1` of the fork `git.example.org/eve/dark-factory` is reviewed, closed or fails CI
- **THEN** `DF-1` is not woken and its PR is not marked draft

#### Scenario: Namespace with several segments
- **WHEN** an event names repository `https://acme@dev.azure.com/acme/My%20Project/_git/api` and project `AZ` is on `https://dev.azure.com/acme/My Project/_git/api`
- **THEN** the event applies to `AZ`

#### Scenario: Same name in another namespace
- **WHEN** an event names `https://dev.azure.com/acme/Other/_git/api` and project `AZ` is on `https://dev.azure.com/acme/Platform/_git/api`
- **THEN** the event does not apply to `AZ`

### Requirement: Structured event fields
The wake-up message SHALL carry the event's structured fields (kind, actor, PR or issue number, review verdict or check name, URL) for display. The actor SHALL be the display name the plugin reports, or the login when it reports none.

#### Scenario: Review fields stored
- **WHEN** `alice` submits a review requesting changes on PR #12 of `DF-1`
- **THEN** the queued message carries kind review, actor `alice`, verdict changes requested, number 12 and the PR's URL

#### Scenario: Review with a display name
- **WHEN** a plugin reports a review by login `5f1c…` with display name "Alice Example"
- **THEN** the queued message carries actor "Alice Example"

## ADDED Requirements

### Requirement: Unresolved events completed after the match
When a plugin returns an unresolved event, the host SHALL first check the signature or shared secret and the repository match, and only then call the plugin's `resolve` with the matched project's repository and credential. The resolved events SHALL go through the same filtering and routing as events parsed directly. Unresolved events of a repository no project matches SHALL be dropped without a call.

#### Scenario: Vote resolved
- **WHEN** a plugin returns an unresolved vote for PR #7 of project `AZ`'s repository, and `resolve` returns a review with verdict approved by a member
- **THEN** the review is routed like any other review, and the response is `202`

#### Scenario: Unknown repository
- **WHEN** an unresolved event names a repository of no project
- **THEN** `resolve` is not called and the response is `202`

#### Scenario: Resolution fails
- **WHEN** `resolve` fails with `transport`
- **THEN** the response is `500`, nothing is stored, and the forge can redeliver

#### Scenario: Nothing to act on
- **WHEN** `resolve` returns no events (for example for a deleted comment)
- **THEN** the response is `202` and nothing is stored
