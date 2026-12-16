# Spec Delta

## MODIFIED Requirements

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
