# Spec Delta

## MODIFIED Requirements

### Requirement: Idle chat runs give up their slot
When a chat is queued and no chat slot is free, the control plane SHALL release the chat run that has waited longest in its keep-alive window after a turn; a chat run that waits for a job SHALL NOT be released. Its chat SHALL keep its status, and the queued chat SHALL start in the freed slot.

#### Scenario: Release the longest idle chat
- **WHEN** both chat slots hold runs waiting after a turn, idle for 2 and 8 minutes, and a third chat becomes queued
- **THEN** the run idle for 8 minutes is released and the third chat's run starts

#### Scenario: No idle run
- **WHEN** both chat slots hold runs in a turn and a third chat becomes queued
- **THEN** no run is released and the third chat waits

#### Scenario: Chat waiting for a job
- **WHEN** both chat slots hold runs, one `awaiting_job` for 20 minutes and one in a turn, and a third chat becomes queued
- **THEN** no run is released and the third chat waits

## ADDED Requirements

### Requirement: Job tools in a chat run
A chat run SHALL also be offered `run_job` and `cancel_job`, in addition to the tools of requirement "Tools of a chat run"; their calls SHALL NOT get the tool error that other tools outside that list get.

#### Scenario: Job from a chat
- **WHEN** the agent of `DF-12-CHAT` calls `run_job` with `command: "cargo test -p df-core"`
- **THEN** the job starts in the read-only checkout and the chat gets a `job.ended` message when it ends
