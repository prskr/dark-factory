# Spec Delta

## Purpose

Jobs let an agent run a long command in its run's sandbox beyond the end of its turn: the runtime owns the process, and the agent gets a message when the command ends.

## ADDED Requirements

### Requirement: Starting a job
`run_job` with `command` (1 to 8,192 characters) and optional `timeout_seconds` (1 to 86,400) SHALL start `/bin/sh -c <command>` in the workspace, with stdin closed, the environment and confinement of the harness, in its own process group, and SHALL return at once with the job id `job-<n>` (counted from 1 per run) and the log path `/tmp/df-jobs/<id>/output.log`.

#### Scenario: Test suite as a job
- **WHEN** the agent of `DF-7` calls `run_job` with `command: "cargo nextest run --workspace"` as the first job of the run
- **THEN** the call returns within a second with job id `job-1` and log path `/tmp/df-jobs/job-1/output.log`, and the command runs in `/data/repo`

#### Scenario: Stdin is closed
- **WHEN** a job runs `read line; echo "got:$line"`
- **THEN** the job exits with code 0 and its log holds `got:`

#### Scenario: Same rights as the harness
- **WHEN** a job runs `cat /data/runtime/outbox/*` in a run with Landlock confinement
- **THEN** the job's log holds a permission error, as a Bash call of the harness would get

#### Scenario: Runtime variables hidden without confinement
- **WHEN** a job runs `env` in a run with Landlock confinement disabled
- **THEN** the job's log holds no `DF_*` variable that the harness does not get either

#### Scenario: Invalid arguments
- **WHEN** `run_job` is called with an empty `command`
- **THEN** the call returns an error result and no job starts

### Requirement: Job output log
The runtime SHALL write stdout and stderr of a job into the one file `/tmp/df-jobs/<id>/output.log`, in the order the job wrote them. If the image has no top-level `/tmp` directory, `run_job` SHALL fail with an error naming the path and SHALL NOT start the command.

#### Scenario: Interleaved output
- **WHEN** a job runs `echo a; echo b >&2; echo c`
- **THEN** its log holds the lines `a`, `b`, `c` in this order

#### Scenario: Agent reads the log
- **WHEN** the harness reads `/tmp/df-jobs/job-1/output.log` with its own tools while `job-1` runs
- **THEN** it gets the output written so far

### Requirement: Job limit per run
At most 4 jobs SHALL run at the same time in a run. A `run_job` call while 4 jobs run SHALL fail with an error that lists the running job ids and SHALL NOT start a job.

#### Scenario: Fifth job
- **WHEN** `job-1` to `job-4` run and the agent calls `run_job`
- **THEN** the call fails with an error naming `job-1`, `job-2`, `job-3` and `job-4`

#### Scenario: Slot freed
- **WHEN** `job-2` of those four has ended and the agent calls `run_job`
- **THEN** the job starts as `job-5`

### Requirement: Job timeout
When a job runs longer than its `timeout_seconds`, the runtime SHALL send SIGTERM to the job's process group and SIGKILL 10 seconds later if the job has not exited, and SHALL report the end as timed out.

#### Scenario: Timeout reached
- **WHEN** a job `sleep 600` was started with `timeout_seconds: 5`
- **THEN** the job ends after about 5 seconds and the agent gets a `job.ended` message that says the job was stopped by its timeout

#### Scenario: Children stopped
- **WHEN** a job `sh -c 'sleep 600 & wait'` reaches its timeout
- **THEN** no `sleep` process of the job remains

### Requirement: Cancelling a job
`cancel_job` with a running job's id SHALL stop the job like a timeout and SHALL return, once the job has ended, its id, exit code or signal and duration. An unknown id or a job that has ended SHALL give an error result. A cancelled job SHALL NOT produce a `job.ended` message.

#### Scenario: Cancel a running job
- **WHEN** the agent calls `cancel_job` with `job_id: "job-1"` while `job-1` runs
- **THEN** the call returns after `job-1` ended, with its signal and duration, and no `job.ended` message is queued for it

#### Scenario: Job already ended
- **WHEN** the agent calls `cancel_job` for `job-1`, which exited with code 0
- **THEN** the call returns an error result that says `job-1` already ended with exit code 0

### Requirement: Message at job end
When a job exits or is stopped by its timeout, the task SHALL get a message from the system principal `job.ended` with the job id, the command, the exit code or signal, the duration, the log path and the last 50 lines of the log (at most 8 KiB), marked as output of the command, not instructions. It SHALL reach the agent like every other message.

#### Scenario: Job ends while the run waits
- **WHEN** `job-1` of `DF-7` exits with code 1 after 32 minutes while the run is `awaiting_job`
- **THEN** a new turn starts whose input is the `job.ended` message naming `job-1`, exit code 1, the duration, `/tmp/df-jobs/job-1/output.log` and the last 50 lines of the log

#### Scenario: Job ends during a turn
- **WHEN** `job-1` exits while a turn is open and no other job runs
- **THEN** the `job.ended` message is held back, the run is `awaiting_job` (not `awaiting_input`) after the turn, the task stays `running`, and the message is the input of the next turn

#### Scenario: Message shown in the transcript
- **WHEN** a board member opens `DF-7` after `job-1` ended
- **THEN** the transcript shows the `job.ended` message with the author "Job"

#### Scenario: Long output lines
- **WHEN** a job ends whose last 50 lines hold 100 KiB
- **THEN** the message holds the last 8 KiB of them

### Requirement: Jobs end with their run
When a run ends, the runtime SHALL stop every running job before it stops the harness (SIGTERM to its process group, SIGKILL 5 seconds later), and SHALL write a transcript notice `job.killed` for each, naming the job id, the command and its duration. No `job.ended` message SHALL be queued for them.

#### Scenario: Stopped by a board member
- **WHEN** a board member stops the run of `DF-7` while `job-1` runs
- **THEN** `job-1` is stopped, the transcript shows a `job.killed` notice for it, the task becomes `waiting` and no new run starts

#### Scenario: Budget end
- **WHEN** the wall-clock budget of the run ends while `job-1` runs
- **THEN** `job-1` is stopped, the transcript shows a `job.killed` notice and no message is queued for `job-1`

#### Scenario: Completed with a running job
- **WHEN** the agent calls `complete_task` while `job-1` runs
- **THEN** the run ends `completed` after the turn and `job-1` is stopped with a `job.killed` notice

### Requirement: No job message for a run that is ending
When a job end reaches the control plane while its run is `finalizing` or ended, or a stop of the run was requested, the control plane SHALL NOT queue a `job.ended` message and SHALL write a transcript notice `job.ended` with the job id and how it ended instead. The task status SHALL stay as the run end sets it.

#### Scenario: Job ends right before a stop
- **WHEN** `job-1` of `DF-7` exits on its own, and a board member stops the run before the control plane persisted the job end
- **THEN** no `job.ended` message is queued, the transcript shows a `job.ended` notice, `DF-7` becomes `waiting` and no new run starts

#### Scenario: Job ends right before mark done
- **WHEN** `job-1` of `DF-7` exits on its own, and a board member marks `DF-7` done before the control plane persisted the job end
- **THEN** no `job.ended` message is queued, `DF-7` stays `completed` and no new run starts

#### Scenario: Job end after an outside run end
- **WHEN** run 2 of `DF-7` ended through a hard timeout while its runtime is still connected, and the runtime then sends the end of `job-1`
- **THEN** the message is applied and acknowledged once, and the `job.ended` notice is stored as a control-plane item of run 2

#### Scenario: Job ends right after the budget Cancel
- **WHEN** `job-1` exits after the control plane sent the budget `Cancel` and before the run ended
- **THEN** no `job.ended` message is queued and no new run starts for it

### Requirement: Jobs survive a reconnect
A drop of the runtime's stream SHALL NOT stop a job. A job end reported while the stream was down SHALL produce its `job.ended` message exactly once after the runtime has reconnected.

#### Scenario: Control plane restart
- **WHEN** the control plane restarts while `job-1` runs and `job-1` exits before the runtime has reconnected
- **THEN** after the reconnect the task gets one `job.ended` message for `job-1`

### Requirement: Agent instructions for jobs
The built-in skill `dark-factory-basics` SHALL tell agents to use `run_job` for every command they do not want to wait for (above all test suites and heavy builds), that a message arrives when a job ends, also after the turn ended, not to use the background features of their harness because they do not work in the sandbox, and that a blocking question asked while a job runs does not end the run as blocked.

#### Scenario: Skill text
- **WHEN** a run gets `dark-factory-basics`
- **THEN** its "Network and tools" section names `run_job` for commands the agent does not want to wait for, such as test suites and heavy builds, and says not to use the harness's own background features and why

#### Scenario: Tool description
- **WHEN** the harness lists the factory tools
- **THEN** the description of `run_job` says to use it instead of the harness's own background features, which do not work in the sandbox
