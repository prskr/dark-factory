## MODIFIED Requirements

### Requirement: read_ci_status
`read_ci_status` SHALL take exactly one of `pull_request` (number) or `ref` (branch, tag or commit SHA) of the run's project repository and return the combined state (`success`, `pending`, `failure` or `none`) and one entry per check with name, state, URL and, if the forge provides it, a job id as a string. For a pull request, the state of its current head SHA SHALL be returned.

#### Scenario: Failing PR
- **WHEN** PR #40's head has check "ci / test" failed and "ci / lint" succeeded
- **THEN** the result has state `failure` and both checks, "ci / test" with state `failure` and a job id

#### Scenario: No CI
- **WHEN** the ref has no checks
- **THEN** the result has state `none` and no checks

#### Scenario: Both arguments
- **WHEN** `read_ci_status` is called with `pull_request` and `ref`
- **THEN** the result has `is_error: true` and the forge is not called

#### Scenario: Job id as a string
- **WHEN** the Forgejo job of "ci / test" has id 812
- **THEN** the check carries `job_id: "812"`

### Requirement: read_ci_log
`read_ci_log` SHALL return the log of a CI job of the run's project repository as text without ANSI escape sequences, together with its total size in bytes. `job` SHALL be a job id string from `read_ci_status`. Without `offset` it SHALL return the last 64 KiB, with `offset` the 64 KiB starting at that byte, cut at UTF-8 character boundaries.

#### Scenario: Tail of a failed job
- **WHEN** job `812`'s log has 300 KiB and the agent calls `read_ci_log` with `job: "812"`
- **THEN** the result holds the last 64 KiB, the total size, and no ANSI escape sequences

#### Scenario: Earlier page
- **WHEN** the agent calls `read_ci_log` with `job: "812"` and `offset: 0`
- **THEN** the result holds the first 64 KiB

#### Scenario: Log no longer available
- **WHEN** the forge has expired the log of job `812`
- **THEN** the result has `is_error: true` saying the log is not available

#### Scenario: Empty job id
- **WHEN** the agent calls `read_ci_log` with `job: ""`
- **THEN** the result has `is_error: true` and the forge is not called

## ADDED Requirements

### Requirement: Pull request number reaches the forge
When `read_ci_status` is called with `pull_request`, the forge SHALL receive the pull request's number together with its head SHA, so forges that build pull requests on a ref of their own can return those builds.

#### Scenario: Pull request build
- **WHEN** the agent calls `read_ci_status` with `pull_request: 40` on a forge whose pull request builds run on `refs/pull/40/merge`
- **THEN** the result contains the checks of that build

#### Scenario: Forge without pull request refs
- **WHEN** the agent calls `read_ci_status` with `pull_request: 40` on Forgejo
- **THEN** the result is the same as for the head SHA alone
