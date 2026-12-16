# Spec Delta

## MODIFIED Requirements

### Requirement: Run phases
The run state SHALL follow `pending → provisioning → connecting → preparing → running → finalizing → succeeded | failed | cancelled`, advanced by the provider events and the runtime's `PhaseChanged` and `RunReport` messages. Between turns a run SHALL move from `running` to `awaiting_input` on `RUN_PHASE_AWAITING_INPUT` or to `awaiting_job` on `RUN_PHASE_AWAITING_JOB`, and back on `RUN_PHASE_RUNNING`. Once the control plane has sent `Release` or `Cancel` to a run, the run SHALL be `finalizing`.

#### Scenario: Phase reported
- **WHEN** the runtime reports `RUN_PHASE_RUNNING`
- **THEN** the run state becomes `running` and a `run_changed` notification is published

#### Scenario: Awaiting input reported
- **WHEN** the runtime reports `RUN_PHASE_AWAITING_INPUT`
- **THEN** the run state becomes `awaiting_input` and the task detail shows that the run waits for an answer

#### Scenario: Awaiting a job reported
- **WHEN** the runtime reports `RUN_PHASE_AWAITING_JOB`
- **THEN** the run state becomes `awaiting_job` and the task detail shows "Waiting for job" without an Interrupt button

#### Scenario: First turn reported
- **WHEN** the first turn of a run starts
- **THEN** the runtime reports `RUN_PHASE_RUNNING` and the run state becomes `running` while the turn is open

### Requirement: Prompts during a run
A message queued while a run is active and not `finalizing` SHALL be sent to the runtime as a prompt by the replica holding the run's stream. This includes a run that is `awaiting_input` or `awaiting_job`; no new run SHALL start for it. A message queued while the run is `finalizing` (including after `Release` or `Cancel`) SHALL stay held back; the run end makes the task `queued` and the next run delivers it.

#### Scenario: Follow-up during a turn
- **WHEN** a message is queued on a running task
- **THEN** the runtime receives it as a prompt and the transcript later shows it as a `UserMessage`

#### Scenario: Follow-up to an idle run
- **WHEN** a message is queued while the task's run is `awaiting_input`
- **THEN** the runtime receives it as a prompt, the run and task become `running`, and no sandbox is provisioned

#### Scenario: Follow-up while a job runs
- **WHEN** a board member queues a message while the run of `DF-7` is `awaiting_job`
- **THEN** the runtime receives it as a prompt, the run becomes `running` and the job keeps running

#### Scenario: Message right after mark done
- **WHEN** a board member marks an idle task done and queues a message before the cancelled run has ended
- **THEN** the message is not sent to that run, the task becomes `queued` when the run ends, and a new run delivers it

## ADDED Requirements

### Requirement: Run waiting for a job
While a run is `awaiting_job`, its task SHALL stay `running`, and the control plane SHALL NOT apply the idle deadline or send `Release`. The run SHALL end only by a stop, a task marked done (`Cancel`) or the wall-clock budget; a prompt SHALL start its next turn.

#### Scenario: Job longer than the keep-alive
- **WHEN** the run of `DF-7` is `awaiting_job` in an instance with `runs.keepAliveSeconds` 600 and 40 minutes pass after its turn end
- **THEN** no `Release` is sent, the run is still `awaiting_job` and `DF-7` is `running`

#### Scenario: Job message wakes the run
- **WHEN** the job of a run in `awaiting_job` exits
- **THEN** the `job.ended` message is sent as a prompt and the run becomes `running`

#### Scenario: Keep-alive after the job's turn
- **WHEN** the turn that handled the `job.ended` message ends and no job runs
- **THEN** the run becomes `awaiting_input` and its idle deadline is that turn end plus the keep-alive window

#### Scenario: Marked done while a job runs
- **WHEN** a board member marks `DF-7` done while its run is `awaiting_job`
- **THEN** the run becomes `finalizing`, the runtime receives `Cancel`, and `DF-7` stays `completed`

#### Scenario: Budget while waiting for a job
- **WHEN** the wall-clock budget plus grace passes while the run is `awaiting_job`
- **THEN** the control plane sends `Cancel` and the run ends `cancelled`

#### Scenario: Reconnect while waiting for a job
- **WHEN** the runtime of a run in `awaiting_job` reconnects to another replica
- **THEN** that replica sends no `Release` and the run stays `awaiting_job`
