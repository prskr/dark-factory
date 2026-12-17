## MODIFIED Requirements

### Requirement: Continuation across runs
Every run after the first SHALL carry the harness session id reported by the previous run, and a summary of the task's transcript for harnesses that can't resume the session. The control plane SHALL build the summary when it assigns a run, from all transcript items of the task except the items of the run being assigned.

#### Scenario: Follow-up run
- **WHEN** run 2 of a task starts after run 1 reported session id `S`
- **THEN** `Assign.continuation.harness_session_id` is `S` and `summary` is not empty

#### Scenario: Old history beyond a row window
- **WHEN** a task has more than 500 transcript items and its entries fit the cap
- **THEN** the summary contains the entries of its oldest items

#### Scenario: Reconnect mid-run
- **WHEN** the sandbox of run 2 reconnects mid-run
- **THEN** the summary in the new `Assign` contains run 1's items and none of run 2's

#### Scenario: Run ended without a report
- **WHEN** run 1 ended through a lost sandbox or a hard timeout and run 2 starts
- **THEN** the summary includes run 1's items

### Requirement: Session state in Assign
`Assign.continuation.session_state` of a run whose task has a read-only workspace SHALL carry the stored session state unless a run of the task earlier than the assigned run and newer than the one that reported it has a turn start item; then `harness_session_id` SHALL be the id stored with it. Otherwise both SHALL be empty, without a fallback to an earlier run's or the task's session id. It SHALL be empty for runs with a writable workspace.

#### Scenario: Next run resumes
- **WHEN** run 2 of `DF-12-CHAT` stored session state with session id S and run 3 connects
- **THEN** `Assign.continuation` carries that session state and session id S

#### Scenario: Early failure in between
- **WHEN** run 2 stored session state, run 3 failed during prepare without a turn, and run 4 connects
- **THEN** run 4's `Assign.continuation` carries run 2's session state and session id

#### Scenario: Harness started, failed before the first turn
- **WHEN** run 2 stored session state, run 3 started its harness and failed in session setup before its first turn, and run 4 connects
- **THEN** run 4's `Assign.continuation` carries run 2's session state and session id

#### Scenario: Lost run in between
- **WHEN** run 2 stored session state, run 3 has a turn start item and was lost without a report, and run 4 connects
- **THEN** run 4's `Assign.continuation` has an empty `session_state` and an empty `harness_session_id`, and its summary includes the items of runs 1 to 3

#### Scenario: Reconnect of the run that started a turn
- **WHEN** run 3 started a turn, its stream reconnects and its `Assign` is built again
- **THEN** the turns of run 3 itself do not count and the `Assign` is the same as before

#### Scenario: No snapshot, no session id
- **WHEN** an existing chat without a stored session state gets its first run after the upgrade
- **THEN** `Assign.continuation.harness_session_id` is empty, no `session/load` is sent, and the run writes a `context_compacted` notice

#### Scenario: Writable workspace
- **WHEN** run 2 of `DF-1` connects
- **THEN** `Assign.continuation.session_state` is empty

## ADDED Requirements

### Requirement: Interrupted items in the continuation summary
The continuation summary SHALL include interrupted agent messages with the text stored so far and interrupted tool calls with their last title, each marked "(interrupted)". Thoughts SHALL NOT be in the summary.

#### Scenario: Interrupted message
- **WHEN** run 1's last agent message "I will now refactor the" was interrupted when its sandbox was lost, and run 2 starts
- **THEN** the summary contains "I will now refactor the" marked "(interrupted)"

#### Scenario: Thought left out
- **WHEN** run 1 has a thought "maybe the cache is stale" and run 2 starts
- **THEN** the summary does not contain "maybe the cache is stale"
