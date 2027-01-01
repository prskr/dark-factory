# Spec Delta

## ADDED Requirements

### Requirement: Run does not wait for fire-and-forget jobs
A job started with `fire_and_forget: true` SHALL NOT keep its run open: after a turn, the run SHALL become `awaiting_job` only for other jobs, and otherwise `awaiting_input` with the keep-alive window of every run. The job SHALL keep running between turns until it exits, is stopped or the run ends. It SHALL count toward the job limit of the run.

#### Scenario: Dev server beside the work
- **WHEN** the agent of `DF-7` starts a dev server as `job-1` with `fire_and_forget: true` and ends its turn
- **THEN** the run is `awaiting_input`, `DF-7` is `waiting`, and `job-1` still runs when the next message starts a turn in the same run

#### Scenario: Keep-alive passes
- **WHEN** no message arrives within the keep-alive window after that turn
- **THEN** the run ends `end_turn` and `job-1` is stopped

#### Scenario: Blocking question beside a dev server
- **WHEN** the agent asks a blocking question while only the fire-and-forget job `job-1` runs, and nobody answers within the keep-alive window
- **THEN** the run ends `blocked` and `job-1` is stopped

#### Scenario: Test suite and dev server
- **WHEN** a turn ends while the fire-and-forget job `job-1` and the normal job `job-2` run
- **THEN** the run is `awaiting_job` until the message about `job-2` has been part of a turn, and `awaiting_input` after that turn

#### Scenario: Fifth job
- **WHEN** four jobs run, two of them fire-and-forget, and the agent calls `run_job`
- **THEN** the call fails with an error naming all four

### Requirement: Fire-and-forget jobs end silently
However a fire-and-forget job ends (by itself, by its timeout, by `cancel_job` or with its run), the task SHALL NOT get a `job.ended` message and the transcript SHALL NOT get a `job.ended` or `job.killed` notice for it. Its log SHALL stay readable until the run ends, and `cancel_job` SHALL answer for it as for every other job.

#### Scenario: Server crashes
- **WHEN** the fire-and-forget job `job-1` exits with code 1 after 3 seconds, during a turn
- **THEN** no message is queued, the run is `awaiting_input` after the turn, and `cancel_job` for `job-1` returns an error that says it ended with exit code 1

#### Scenario: Timeout
- **WHEN** a job `sleep 600` started with `fire_and_forget: true` and `timeout_seconds: 5` reaches its timeout
- **THEN** the job is stopped and no message is queued

#### Scenario: Cancelled
- **WHEN** the agent calls `cancel_job` for the running fire-and-forget job `job-1`
- **THEN** the call returns after `job-1` ended, with its signal and duration

#### Scenario: Run ends
- **WHEN** the agent calls `complete_task` while the fire-and-forget job `job-1` and the normal job `job-2` run
- **THEN** both are stopped, no process of them remains, and the transcript has a `job.killed` notice for `job-2` only

### Requirement: Agent instructions for fire-and-forget jobs
The description of `run_job` and the built-in skill `dark-factory-basics` SHALL say that `fire_and_forget` is for a process that only runs beside the work, such as a dev server, that the run does not wait for it, that no message arrives when it ends and that it is stopped when the run ends. The result of a `run_job` call with `fire_and_forget: true` SHALL NOT promise a message.

#### Scenario: Tool description
- **WHEN** the harness lists the factory tools
- **THEN** the parameter `fire_and_forget` of `run_job` names a dev server as its use and says that the run does not wait, that no message arrives and that the job is stopped when the run ends

#### Scenario: Skill text
- **WHEN** a run gets `dark-factory-basics`
- **THEN** its "Network and tools" section says the same, not to use `fire_and_forget` for a command whose result the agent needs, and that such a job does not keep a run with a blocking question open

#### Scenario: Result of the call
- **WHEN** the agent starts a job with `fire_and_forget: true`
- **THEN** the result holds the job id and the log path and says that no message arrives and that the job is stopped when the run ends

## MODIFIED Requirements

### Requirement: Starting a job
`run_job` with `command` (1 to 8,192 characters), optional `timeout_seconds` (1 to 86,400) and optional `fire_and_forget` (default false) SHALL start `/bin/sh -c <command>` in the workspace, with stdin closed, the environment and confinement of the harness, in its own process group, and SHALL return at once with the job id `job-<n>` (counted from 1 per run) and the log path `/tmp/df-jobs/<id>/output.log`.

#### Scenario: Test suite as a job
- **WHEN** the agent of `DF-7` calls `run_job` with `command: "cargo nextest run --workspace"` as the first job of the run
- **THEN** the call returns within a second with job id `job-1` and log path `/tmp/df-jobs/job-1/output.log`, and the command runs in `/data/repo`

#### Scenario: Stdin is closed
- **WHEN** a job runs `read line; echo "got:$line"`
- **THEN** the job exits with code 0 and its log holds `got:`

#### Scenario: Same rights as the harness
- **WHEN** a job runs `cat` on a file under `/data/runtime/outbox/`, named in full, in a run with Landlock confinement
- **THEN** the job's log holds a permission error, as a Bash call of the harness would get

#### Scenario: Runtime variables hidden without confinement
- **WHEN** a job runs `env` in a run with Landlock confinement disabled
- **THEN** the job's log holds no `DF_*` variable that the harness does not get either

#### Scenario: Invalid arguments
- **WHEN** `run_job` is called with an empty `command`
- **THEN** the call returns an error result and no job starts

### Requirement: Job timeout
When a job runs longer than its `timeout_seconds`, the runtime SHALL send SIGTERM to the job's process group and SIGKILL 10 seconds later if the job has not exited, and SHALL report the end as timed out unless the job is fire-and-forget.

#### Scenario: Timeout reached
- **WHEN** a job `sleep 600` was started with `timeout_seconds: 5`
- **THEN** the job ends after about 5 seconds and the agent gets a `job.ended` message that says the job was stopped by its timeout

#### Scenario: Children stopped
- **WHEN** a job `sh -c 'sleep 600 & wait'` reaches its timeout
- **THEN** no `sleep` process of the job remains

### Requirement: Message at job end
When a job that is not fire-and-forget exits or is stopped by its timeout, the task SHALL get a message from the system principal `job.ended` with the job id, the command, the exit code or signal, the duration, the log path and the last 50 lines of the log (at most 8 KiB), marked as output of the command, not instructions. It SHALL reach the agent like every other message.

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
When a run ends, the runtime SHALL stop every running job before it stops the harness (SIGTERM to its process group, SIGKILL 5 seconds later), and SHALL write a transcript notice `job.killed` for each that is not fire-and-forget, naming the job id, the command and its duration. No `job.ended` message SHALL be queued for them.

#### Scenario: Stopped by a board member
- **WHEN** a board member stops the run of `DF-7` while `job-1` runs
- **THEN** `job-1` is stopped, the transcript shows a `job.killed` notice for it, the task becomes `waiting` and no new run starts

#### Scenario: Budget end
- **WHEN** the wall-clock budget of the run ends while `job-1` runs
- **THEN** `job-1` is stopped, the transcript shows a `job.killed` notice and no message is queued for `job-1`

#### Scenario: Completed with a running job
- **WHEN** the agent calls `complete_task` while `job-1` runs
- **THEN** the run ends `completed` after the turn and `job-1` is stopped with a `job.killed` notice

### Requirement: Agent instructions for jobs
The built-in skill `dark-factory-basics` SHALL tell agents to use `run_job` for every command they do not want to wait for (above all test suites and heavy builds), not to use the background features of their harness because they do not work in the sandbox, and, for jobs that are not fire-and-forget, that a message arrives when the job ends, also after the turn ended, and that a blocking question asked while it runs does not end the run as blocked.

#### Scenario: Skill text
- **WHEN** a run gets `dark-factory-basics`
- **THEN** its "Network and tools" section names `run_job` for commands the agent does not want to wait for, such as test suites and heavy builds, and says not to use the harness's own background features and why

#### Scenario: Tool description
- **WHEN** the harness lists the factory tools
- **THEN** the description of `run_job` says to use it instead of the harness's own background features, which do not work in the sandbox
