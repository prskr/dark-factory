# run-orchestration Specification

## Purpose

Decides when a task gets a run, drives each run through its states, and turns the run's end into the task's status — sequential runs per task, sandboxes that never outlive their run (ADR-0016).

## Requirements

### Requirement: Runs start for queued tasks
A task is due when its status is `queued` or `rate_limited`, it has no non-terminal run, its resume time is unset or in the past, and it does not wait for its parent's turn. While a run slot is free, the control plane SHALL start a run for a due task within one scheduler tick (`scheduling.tickMillis`, default 5 seconds) of it becoming due or of the slot becoming free, on any replica, without ever starting two concurrent runs for one task. Starting a run SHALL clear the task's resume time.

#### Scenario: New task
- **WHEN** task `DF-1` is created
- **THEN** run 1 of `DF-1` is created in state `pending` and the task status becomes `running`

#### Scenario: Two replicas
- **WHEN** two control plane replicas see the same queued task at the same time
- **THEN** exactly one run is created

#### Scenario: Due rate-limited task
- **WHEN** task `DF-2` is `rate_limited` with a resume time that has passed
- **THEN** a run starts without a message from a board member

#### Scenario: Not yet due
- **WHEN** task `DF-3` is `queued` with a resume time 5 minutes ahead
- **THEN** no run starts until that time

### Requirement: Resumed runs prompt the agent to continue
When a run starts because the task's resume time passed (rate limit, automatic resume) and the task has no undelivered message, the control plane SHALL queue a system prompt (reason `run.resumed`, "Continue the task where the previous run stopped.") in the same transaction, so the run has a turn instead of ending idle. It SHALL NOT change the task's resume count.

#### Scenario: Due rate-limited task continues
- **WHEN** task `DF-2` is `rate_limited` with a resume time that has passed and all its messages were delivered
- **THEN** a run starts and its first prompt is the `run.resumed` prompt

#### Scenario: Resumed task with a queued message
- **WHEN** task `DF-3` is `queued` with a resume time that has passed and an undelivered message
- **THEN** a run starts with that message and no `run.resumed` prompt is queued

### Requirement: Concurrent run limit
At most `runs.maxConcurrent` runs (default 4) SHALL be non-terminal at a time, counted across all replicas. Due tasks beyond the limit SHALL keep their status until a slot frees and SHALL then start oldest resume time first.

#### Scenario: Limit reached
- **WHEN** `runs.maxConcurrent` is 2, two runs are active and `DF-4` becomes queued
- **THEN** `DF-4`'s run starts only after one of the active runs ended

#### Scenario: Oldest first
- **WHEN** one slot frees and `DF-5` (due since 02:00) and `DF-6` (due since 03:00) are waiting
- **THEN** `DF-5`'s run starts first

#### Scenario: Two replicas, one slot
- **WHEN** `runs.maxConcurrent` is 1 and two replicas tick at the same time with `DF-1` and `DF-2` both due
- **THEN** exactly one run is created

### Requirement: Run provisioning
Starting a run SHALL ensure the task volume exists for a task with a writable workspace, then provision a sandbox for the run with the project's image and labels for run, task, project and persona, and move the run to `provisioning`, then `connecting` once the sandbox reports its pod IP. A run in `pending` or `provisioning` for more than 1 minute without a sandbox SHALL be provisioned again on the next tick; volume and sandbox creation SHALL be idempotent.

#### Scenario: Provisioning fails
- **WHEN** the provider rejects the sandbox for a reason other than capacity or a temporarily unresolvable cluster target (e.g. invalid image reference)
- **THEN** the run ends with outcome `provisioning_failed` and the task is resumed or failed per "Automatic resume"

#### Scenario: Quota exceeded
- **WHEN** the provider rejects the sandbox because a quota is exceeded
- **THEN** the run ends `provisioning_failed` with detail `capacity`, the task becomes `queued` with a resume time `scheduling.resumeBackoffSeconds` ahead (default 2 minutes), and the resume count is unchanged

#### Scenario: Provisioning interrupted
- **WHEN** a replica stops after creating run 3 of `DF-7` and before creating its Sandbox
- **THEN** another tick provisions the run within 2 minutes and the run connects normally

#### Scenario: Read-only workspace
- **WHEN** a run of `DF-12-CHAT` starts
- **THEN** no task volume is ensured and the sandbox is provisioned directly

### Requirement: Provisioning waits for cluster targets
When a cluster target of the run is temporarily unresolvable and has no earlier resolution on this replica, the sandbox SHALL NOT be created and the run SHALL stay `provisioning` until a later attempt succeeds or the connect timeout ends it.

#### Scenario: Cluster target temporarily unresolvable
- **WHEN** run 1 of `DF-1` is provisioned, project `DF` has cluster target `nativelink/scheduler`, the Service lookup times out and no earlier lookup of that target succeeded
- **THEN** no pod is created for the run, the run stays `provisioning`, and a warning naming `nativelink/scheduler` is logged

#### Scenario: Cluster target resolves on a later attempt
- **WHEN** the lookup of `nativelink/scheduler` succeeds on a later attempt within the connect timeout
- **THEN** the pod is created with the `hostAliases` entry for `scheduler.nativelink.svc` and the run connects normally

#### Scenario: Cluster target never resolves
- **WHEN** the lookup of `nativelink/scheduler` keeps failing until the connect timeout
- **THEN** the run ends `connect_timeout` and the task is resumed or failed per "Automatic resume after infrastructure failures"

### Requirement: Assign content
`Assign` SHALL contain the task reference, the workspace (repo URL through the gateway's Git proxy, base branch, task and WIP branch, the commit identity of the task's persona), the persona's system prompt and ACP harness (adapter command, non-secret env, model, settings), the factory tools v2, budgets from instance configuration and the continuation. The adapter command SHALL be the project's, otherwise the instance's default.

#### Scenario: Assign for DF-1
- **WHEN** run 1 of `DF-1` connects
- **THEN** `Assign.workspace.task_branch` is `factory/task/DF-1` and `Assign.tools` contains exactly the seven factory tools v2, including `request_approval`

#### Scenario: Persona commit identity
- **WHEN** run 1 of `DF-1` with persona `linus` ("Linus", `linus@example.org`) connects
- **THEN** `Assign.workspace.commit_identity` has name "Linus" and email `linus@example.org`

#### Scenario: Default adapter command
- **WHEN** a run of a project without an adapter command connects
- **THEN** `Assign.harness.acp.command` is the instance's `harness.claudeCode.adapterCommand`

#### Scenario: Project adapter command
- **WHEN** a run of a project with adapter command `/opt/harness/bin/fake-acp-agent` connects
- **THEN** `Assign.harness.acp.command` is `["/opt/harness/bin/fake-acp-agent"]`

#### Scenario: Repository through the proxy
- **WHEN** run 1 of `DF-1` connects in an instance whose gateway Service is `df-gateway.df.svc` with Git port 8443
- **THEN** `Assign.workspace.repo_url` is `https://df-gateway.df.svc:8443/git/DF-1.git` and contains no credentials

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

### Requirement: Continuation summary size cap
The continuation summary SHALL stay within a fixed size cap. When the cap is exceeded, entries SHALL be dropped oldest first in this order: tool lines and agent messages outside the recent window, then tool outputs inside the recent window (their tool lines stay), then user messages outside the recent window, then entries inside the recent window. The newest entry SHALL always be kept (shortened if it alone exceeds the cap), exempt from the drop order.

#### Scenario: User messages kept at the cap
- **WHEN** the entries exceed the size cap and include tool lines and agent messages older than a user message
- **THEN** those tool lines and agent messages are dropped before the user message

#### Scenario: Recent outputs kept before old messages are dropped
- **WHEN** the entries exceed the size cap and old tool lines and agent messages outside the recent window exist
- **THEN** they are dropped before any output of the recent window

#### Scenario: Recent outputs dropped before user messages
- **WHEN** the entries still exceed the cap after all tool lines and agent messages outside the recent window are dropped
- **THEN** outputs of the recent window are removed oldest first before any user message is dropped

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

### Requirement: Task status while a run awaits input
When a run becomes `awaiting_input`, its task SHALL become `waiting` unless undelivered messages exist, in which case it stays `running`; when the run is `running` again, the task SHALL be `running`. The phase update and `queue_message` SHALL serialize on the task row, so neither overwrites the other.

#### Scenario: Idle after a turn
- **WHEN** the runtime reports `RUN_PHASE_AWAITING_INPUT` and no message is undelivered
- **THEN** the run state becomes `awaiting_input`, the sandbox keeps running and the task status becomes `waiting`

#### Scenario: Message queued as the turn ends
- **WHEN** a message is queued while the turn ends and the `RUN_PHASE_AWAITING_INPUT` report is processed afterwards
- **THEN** the run is `awaiting_input`, the task stays `running` and the message is forwarded

### Requirement: Run state and outcome
The terminal state SHALL record how the run ended technically; the outcome (`completed`, `end_turn`, `blocked`, `rate_limited`, …) SHALL be stored separately, so a `blocked` run ends in state `succeeded` with outcome `blocked`.

#### Scenario: Blocked run is terminal
- **WHEN** a run in state `finalizing` reports `RUN_OUTCOME_BLOCKED`
- **THEN** the run state becomes `succeeded` with outcome `blocked` and no further phase changes are accepted for it

### Requirement: Timeouts and lost sandboxes
The control plane SHALL fail a run that doesn't connect within the configured connect timeout (outcome `connect_timeout`), SHALL send `Cancel` when the wall-clock budget plus grace is exceeded, and SHALL fail a non-terminal run whose sandbox disappears (outcome `sandbox_lost`), including a sandbox that disappeared while no control plane replica was running. Failed runs' sandboxes SHALL be torn down.

#### Scenario: Sandbox never connects
- **WHEN** a sandbox doesn't open the stream within the connect timeout
- **THEN** the run fails with `connect_timeout`, the sandbox is deleted and the task is resumed or failed per "Automatic resume after infrastructure failures"

#### Scenario: Pod deleted mid-run
- **WHEN** the sandbox pod of a running run is deleted
- **THEN** the run fails with `sandbox_lost` and the task volume is kept

#### Scenario: Pod deleted while the control plane was down
- **WHEN** the sandbox pod of running run 2 of `DF-4` is deleted while no control plane replica runs, and a replica starts afterwards
- **THEN** within one minute of the replica's start the run fails with `sandbox_lost` with a reason stating that the sandbox pod is gone, and the task is resumed or failed per "Automatic resume after infrastructure failures"

#### Scenario: Pod still there after a restart
- **WHEN** a replica starts while the sandbox pod of running run 2 of `DF-4` still exists
- **THEN** the run is not ended

#### Scenario: Sandbox check fails after a restart
- **WHEN** a replica starts after the sandbox pod of running run 2 of `DF-4` was deleted, and the first check for the pod fails because the Kubernetes API is unavailable
- **THEN** the check is retried and the run fails with `sandbox_lost` once the API answers, within the 3 attempts of the startup check

### Requirement: Run end maps to task status
On `RunReport` the control plane SHALL store outcome, detail, retry time, session id and workspace state, delete the sandbox, reset the task's resume count, and set the task status: `completed`→`in_review` (Done for a subtask without a pull request), `end_turn`→`waiting`, `blocked`→`blocked`, `limit_reached`→`limit_reached`, `rate_limited`→`rate_limited` with the resume time set to the reported retry time or one hour ahead when none was reported, `cancelled`→`waiting`, `failed`→`failed`.

#### Scenario: Rate limit
- **WHEN** a run reports `RUN_OUTCOME_RATE_LIMITED` with retry time 04:30
- **THEN** the run is `succeeded` with outcome `rate_limited`, the task is `rate_limited` with resume time 04:30, and the next run starts at 04:30 without a message

#### Scenario: Unknown retry time
- **WHEN** a run reports `RUN_OUTCOME_RATE_LIMITED` without a retry time at 02:00
- **THEN** the task's resume time is 03:00

#### Scenario: Report resets the counter
- **WHEN** a task resumed twice automatically ends a run with `RUN_OUTCOME_END_TURN`
- **THEN** its resume count is 0

#### Scenario: Agent completes
- **WHEN** a run of a task with a writable workspace and a PR ends with outcome `completed`
- **THEN** the task becomes `in_review`

#### Scenario: Read-only subtask completes
- **WHEN** a run of read-only subtask `DF-21` ends with outcome `completed` and no message for `DF-21` is undelivered
- **THEN** `DF-21` becomes `completed` (Done)

#### Scenario: Blocked run
- **WHEN** a run reports `RUN_OUTCOME_BLOCKED`
- **THEN** the task becomes `blocked` and no new run starts until a message is queued

### Requirement: Run end with undelivered prompts or a human status
If undelivered prompts exist at run end and the outcome is neither `failed` nor `rate_limited`, the task SHALL become `queued` instead of the mapped status; this also applies to a task a human marked done. For a run stopped by a human, only prompts queued after the stop count. Without undelivered prompts, a task a human marked done (`completed`) SHALL keep its status, whatever the outcome. A task whose status is still `cancelled` SHALL stay `cancelled`.

#### Scenario: Message arrived during finalize
- **WHEN** a message is queued while a run is finalizing and the run ends with `end_turn`
- **THEN** the task becomes `queued` and the next run starts with that message

#### Scenario: Marked done while idle
- **WHEN** a board member marks a task done while its run is `awaiting_input`
- **THEN** the run is cancelled, its sandbox deleted, and the task stays `completed`

#### Scenario: Completed with an undelivered message
- **WHEN** a human queues a message during the turn in which the agent calls `complete_task`
- **THEN** the run ends `completed`, the PR is marked ready, and the task becomes `queued` so the next run addresses the message

#### Scenario: Stopped with an undelivered message
- **WHEN** a message queued before the stop is still undelivered when the stopped run's `RunReport` arrives
- **THEN** the task becomes `waiting` and no new run starts until another message is queued

#### Scenario: Reopened while the stopped run finalizes
- **WHEN** a task is cancelled, a board member queues a message before the stopped run's `RunReport` arrives, and the run then reports `RUN_OUTCOME_CANCELLED`
- **THEN** the task stays `queued` and the next run starts with that message once the stopped run has ended

### Requirement: Automatic resume after infrastructure failures
When a run ends with outcome `sandbox_lost`, `connect_timeout` or `provisioning_failed` (other than detail `capacity`) and the task's resume count is below `runs.maxAutoResumes` (default 3), the control plane SHALL set the task to `queued` with a resume time `scheduling.resumeBackoffSeconds` (default 2 minutes) × (resume count + 1) ahead and increment the resume count. Otherwise the task SHALL become `failed`. Runs ending with outcome `failed` SHALL NOT be resumed automatically.

#### Scenario: Sandbox lost is resumed
- **WHEN** the sandbox pod of `DF-8` is deleted during its first run at 02:00
- **THEN** the run ends `sandbox_lost`, `DF-8` is `queued` with resume time 02:02 and resume count 1, and run 2 starts at 02:02

#### Scenario: Resume cap reached
- **WHEN** `runs.maxAutoResumes` is 3 and the fourth consecutive run of `DF-8` ends `connect_timeout`
- **THEN** `DF-8` becomes `failed` and no run starts until a message is queued

#### Scenario: Harness crash is not resumed
- **WHEN** a run reports `RUN_OUTCOME_FAILED`
- **THEN** the task becomes `failed` and its resume time stays unset

### Requirement: Prompts during a run
A message queued while a run is active and not `finalizing` SHALL be sent to the runtime as a prompt by the replica holding the run's stream, unless it waits for the parent's turn. This includes a run that is `awaiting_input` or `awaiting_job`; no new run SHALL start for it. A message queued while the run is `finalizing` (including after `Release` or `Cancel`) SHALL stay held back; the run end makes the task `queued` and the next run delivers it.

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

### Requirement: Released messages sent together
Messages released to a run at the same time (for example the held-back messages at a turn end) SHALL be sent to the runtime together in one control message, in queue order.

#### Scenario: Held-back messages form one turn
- **WHEN** two messages are queued during a turn and the turn ends
- **THEN** the runtime receives both in one control message and the next turn's `TurnStarted.prompt_ids` lists both

### Requirement: Idle deadline
The control plane SHALL end an `awaiting_input` run by sending `Release` once the idle deadline passes: the time of the run's last persisted `TurnEnded` plus the run's keep-alive window (requirement "Keep-alive window by task kind"). The replica holding the run's stream SHALL send it; a replica that takes over the stream SHALL compute the same deadline. After `Release`, no prompt SHALL be sent on that run; prompts queued later start the next run.

#### Scenario: Default window
- **WHEN** a run is `awaiting_input` in an instance without `runs.keepAliveSeconds` and 10 minutes pass after its turn end
- **THEN** the control plane sends `Release` and the run ends `end_turn`

#### Scenario: Default chat window
- **WHEN** a run of `DF-12-CHAT` is `awaiting_input` in an instance without `runs.chatKeepAliveSeconds`
- **THEN** it is not released after 10 minutes and is released 30 minutes after its turn end

#### Scenario: Message within the chat window
- **WHEN** a board member sends a message to `DF-12-CHAT` 20 minutes after its last turn end
- **THEN** the message starts the next turn in the same run and pod, without provisioning and without a restore

#### Scenario: Reconnect after the deadline
- **WHEN** the runtime reconnects to another replica after the deadline has passed
- **THEN** that replica sends `Release` right after the handshake

#### Scenario: Message after release
- **WHEN** a message is queued after `Release` was sent but before the run ended
- **THEN** the message is not sent to that run and the task becomes `queued` when the run ends

### Requirement: Deadline for blocking questions
For a run whose last turn had a blocking request, the control plane SHALL apply the idle deadline of "Idle deadline" (`iter1-keep-alive-and-review`) and send `Release` with outcome `BLOCKED` expected. The wall-clock budget includes time spent awaiting input.

#### Scenario: Default window
- **WHEN** a run awaits an answer in an instance without `runs.keepAliveSeconds`
- **THEN** the control plane sends `Release` after 10 minutes and the run ends `blocked`

### Requirement: Stopping a run
A board member SHALL be able to stop a non-terminal run. A connected run SHALL receive `Cancel`; a run that isn't connected yet SHALL have its sandbox torn down and end with outcome `cancelled`. Stopping SHALL write an audit entry `run.stop`. A run that is already `finalizing` is not stopped again: the request changes nothing, so messages queued before it still make the task `queued` at run end.

#### Scenario: Stop a running run
- **WHEN** a board member stops run 2 of `DF-9` during a turn
- **THEN** the runtime receives `Cancel`, finalizes and reports `RUN_OUTCOME_CANCELLED`, and `DF-9` becomes `waiting`

#### Scenario: Stop while provisioning
- **WHEN** a board member stops a run in state `provisioning`
- **THEN** the sandbox is deleted, the run ends `cancelled` and the task volume is kept

#### Scenario: Stop while finalizing
- **WHEN** a board member stops a run that is `finalizing` after `complete_task` while a message queued before is undelivered
- **THEN** nothing changes, and the task becomes `queued` when the run ends `completed`

### Requirement: Stop timeout
If no `RunReport` arrives within 2 minutes after `Cancel` was sent for a human stop, the control plane SHALL tear down the sandbox and end the run `cancelled` with detail `stop-timeout`, keeping the task volume.

#### Scenario: Runtime hangs
- **WHEN** the runtime doesn't report within 2 minutes after a stop
- **THEN** the sandbox is deleted and the run ends `cancelled` with detail `stop-timeout`

### Requirement: Interrupting a turn from the control plane
A board member allowed to stop a run SHALL be able to interrupt its turn. If the run is `running` and its last persisted turn event is a `TurnStarted`, the control plane SHALL audit `run.interrupt` and the replica holding the run's stream SHALL send `Interrupt` with the board member's name and the turn's id; nothing SHALL be stored. Otherwise nothing changes and the answer is "No turn is running". An interrupt SHALL NOT use an automatic resume or change the task's status.

#### Scenario: Interrupt a running turn
- **WHEN** a board member interrupts the turn of `DF-9`'s run, which is `running`
- **THEN** the runtime receives `Interrupt`, an audit entry `run.interrupt` names the board member, and the run stays active

#### Scenario: No turn running
- **WHEN** a board member interrupts `DF-9` while its run is `awaiting_input`
- **THEN** the board member sees "No turn is running" and nothing is sent or audited

#### Scenario: Turn ended, run still running
- **WHEN** a board member interrupts `DF-9` after the turn's `TurnEnded` was stored, while the run is still `running` because the runtime pushes
- **THEN** the board member sees "No turn is running" and nothing is sent or audited

#### Scenario: Runtime not connected
- **WHEN** a board member interrupts a `running` run whose runtime is reconnecting
- **THEN** no `Interrupt` reaches the runtime later, and the turn continues

#### Scenario: Held-back message after an interrupt
- **WHEN** a board member queues "use the other API" during a turn and then interrupts it
- **THEN** the message is sent to the runtime at the turn end and starts the next turn of the same run

### Requirement: Configurable scheduling waits
The control plane SHALL read an optional configuration section `scheduling`: `tickMillis` (default 5000, scheduler tick, lost-sandbox sweep and job dispatcher poll), `resumeBackoffSeconds` (default 120, automatic resume base and `capacity` requeue) and `forgeRetryBaseSeconds` (default 30, first retry of PR sync and mark-draft). Without the section, behavior SHALL be unchanged. A value of 0 or above its limit SHALL stop startup with an error naming the setting.

#### Scenario: Section unset
- **WHEN** the control plane starts without a `scheduling` section
- **THEN** the scheduler ticks and the job dispatcher polls every 5 s, a `sandbox_lost` run is resumed after 2 minutes and a failed PR sync is first retried after 30 s

#### Scenario: Short tick
- **WHEN** `scheduling.tickMillis` is 500 and a PR sync job's backoff elapses without a new job notification
- **THEN** the dispatcher picks the job up within about 500 ms

#### Scenario: Short backoff
- **WHEN** `scheduling.resumeBackoffSeconds` is 5 and the sandbox of `DF-8` is lost during its first run
- **THEN** `DF-8` is `queued` with a resume time 5 s ahead and run 2 starts within one tick after it

#### Scenario: Invalid value
- **WHEN** the configuration sets `scheduling.tickMillis: 0`
- **THEN** the control plane doesn't start and the error names `scheduling.tickMillis`

### Requirement: Assign for chat runs
`Assign` of a chat run SHALL contain only the tools a chat run is offered and carry the persona's system prompt followed by the chat instructions. Its workspace follows the read-only workspace property, which is true for every chat.

#### Scenario: Assign for DF-12-CHAT
- **WHEN** a run of `DF-12-CHAT` connects
- **THEN** `Assign.workspace` names the base branch, has no task or WIP branch and is read-only, and `Assign.tools` contains `create_task` but not `complete_task`

### Requirement: Chat runs start under their own limit
The start of queued runs SHALL apply `runs.maxConcurrent` to tasks of kind `task` and `runs.maxConcurrentChats` to chats, and SHALL NOT start runs of archived chats.

#### Scenario: Archived chat with a queued message
- **WHEN** archived `DF-12-CHAT` has a queued child-ended message and a chat slot is free
- **THEN** no run of `DF-12-CHAT` starts

### Requirement: Compaction notice
When a run seeds a new harness session with the transcript summary instead of resuming the previous session, the runtime SHALL emit a notice with code `context_compacted` and the summary as its message before the first prompt, for tasks and chats alike.

#### Scenario: Session not resumable
- **WHEN** run 4 of `DF-12-CHAT` can't resume the session of run 3 and starts with the summary
- **THEN** the transcript gets one `context_compacted` notice before the run's first event

#### Scenario: Session resumed
- **WHEN** run 4 resumes the session of run 3
- **THEN** no `context_compacted` notice is written

### Requirement: Gateway MCP endpoint in Assign
For a run whose project has at least one enabled MCP server, `Assign` SHALL carry the URL of the gateway's MCP endpoint (`https://<gateway git host>:<git port>/mcp`). Otherwise the field SHALL be empty. Chat runs SHALL be treated the same way.

#### Scenario: Project with Context7
- **WHEN** a run of project `DF` starts and `DF` has `context7` enabled
- **THEN** `Assign` carries `https://<gateway>:8443/mcp`

#### Scenario: Project without MCP servers
- **WHEN** a run of a project without enabled servers starts
- **THEN** `Assign` carries no MCP endpoint

### Requirement: Skills in Assign
`Assign.harness.acp` SHALL carry the skills of the run (see `skills`, "Skill assignment"), each with name, version and its files (the rendered `SKILL.md` and the supporting files), and the profile's skill directories. A reconnect SHALL get the skill versions of the run's first `Assign`. Without a skill directory in the profile, `skills_dir` SHALL be empty and the skills SHALL carry no files. Chat runs SHALL carry skills the same way.

#### Scenario: Claude Code run
- **WHEN** run 1 of `DF-3` by `claude-code` persona `linus` with skill `release-notes` version 4 connects
- **THEN** `Assign.harness.acp.skills_dir` is `.claude/skills`, `other_home_skill_dirs` is empty, `repository_skill_dirs` is `[".claude/skills"]`, and `skills` holds `dark-factory-basics` at the Dark Factory version and `release-notes` at version `4`

#### Scenario: Rendered SKILL.md
- **WHEN** `Assign` carries `release-notes`
- **THEN** the skill's file `SKILL.md` starts with frontmatter naming `release-notes` and its description

#### Scenario: Harness without a skill directory
- **WHEN** a run of a harness without a skill directory and a persona with skill `release-notes` version 4 connects
- **THEN** `Assign.harness.acp.skills_dir` is empty and `skills` lists `dark-factory-basics` and `release-notes` at version `4`, each without files

#### Scenario: Chat run
- **WHEN** a run of `DF-12-CHAT` by persona `linus` connects
- **THEN** `Assign.harness.acp.skills` holds the same skills as a task run of `linus` in `DF`

### Requirement: Teardown does not block the scheduler
A sandbox teardown SHALL NOT delay the scheduler's handling of sandbox events, notifications, other timeouts or shutdown. A teardown that has not finished after 60 s SHALL be abandoned and logged.

#### Scenario: Slow teardown
- **WHEN** run 1 of `DF-4` doesn't connect within the connect timeout and the provider's delete of its sandbox hangs, while the sandbox of run 1 of `DF-5` reports `Started`
- **THEN** run 1 of `DF-4` fails with `connect_timeout` at once, run 1 of `DF-5` becomes `connecting` without waiting for the delete, and the delete is abandoned with a log entry after 60 s

### Requirement: Memory block in Assign
`Assign.memory_context` SHALL carry the run's memory block (`agent-memory`, "Memory block at run start"), or be empty when the run has none or memory is off for the project. Chat runs SHALL carry it the same way. Every `Assign` for the same run SHALL carry the same block (`agent-memory`, "Memory block fixed per run").

#### Scenario: Task run with memories
- **WHEN** run 1 of `DF-40` by persona `linus` connects and `DF` has memories in its scopes
- **THEN** `Assign.memory_context` starts with the heading "Memory of project DF" and contains the index lines

#### Scenario: Chat run
- **WHEN** a run of `DF-12-CHAT` by persona `woz` connects
- **THEN** `Assign.memory_context` holds the block for persona `woz` in `DF`

#### Scenario: Not in the system prompt
- **WHEN** a run with memories connects
- **THEN** the system prompt in the harness files contains no memory text

### Requirement: Keep-alive window by task kind
The keep-alive window of a run SHALL be `runs.chatKeepAliveSeconds` (optional, default 1800) for a chat and `runs.keepAliveSeconds` (optional, default 600) for every other task, whether its workspace is read-only or not. A value of `0` SHALL release the run right after the turn.

#### Scenario: Chat window
- **WHEN** `runs.chatKeepAliveSeconds` is 900 and a run of `DF-12-CHAT` ends a turn
- **THEN** its idle deadline is 15 minutes after the turn end

#### Scenario: Other task
- **WHEN** `runs.chatKeepAliveSeconds` is 900 and a run of `DF-1` ends a turn in an instance without `runs.keepAliveSeconds`
- **THEN** its idle deadline is 10 minutes after the turn end

### Requirement: Assign for a read-only workspace
`Assign.workspace.read_only` SHALL be the read-only workspace property of the run's task. For a read-only workspace, `Assign.workspace` SHALL contain the base branch and no task or WIP branch. The control plane SHALL NOT derive it from the task key.

#### Scenario: Read-only property set
- **WHEN** a run of a task whose read-only workspace property is true connects
- **THEN** `Assign.workspace` is read-only, names the base branch and has no task or WIP branch

#### Scenario: Writable workspace
- **WHEN** run 1 of `DF-1` connects
- **THEN** `Assign.workspace.read_only` is false and `task_branch` is `factory/task/DF-1`

### Requirement: Session state storage
When the `RunReport` of a run whose task has a read-only workspace carries a session state of at most 8 MiB, the control plane SHALL store it as the task's only session state, keyed by the task, together with the run and the reported harness session id, replacing any earlier one. It SHALL NOT parse the content and SHALL NOT depend on the task key format. Reports of runs with a writable workspace SHALL NOT store session state.

#### Scenario: Overwritten at run end
- **WHEN** runs 1 and 2 of `DF-12-CHAT` each report a session state
- **THEN** only the session state of run 2 is stored

### Requirement: Session state cleared
When the `RunReport` of a run with a read-only workspace sets `session_state` with an empty archive, or with one above 8 MiB, the control plane SHALL delete the task's stored session state; above 8 MiB it SHALL also log a warning. A report that leaves `session_state` unset, and a run that ends without a report, SHALL leave the stored session state unchanged.

#### Scenario: Report with an empty archive
- **WHEN** run 3 of `DF-12-CHAT` reports `session_state` with an empty archive
- **THEN** the task has no stored session state

#### Scenario: Harness never started
- **WHEN** run 3 of `DF-12-CHAT` fails during prepare and reports `session_state` unset
- **THEN** the session state of run 2 stays stored

#### Scenario: Oversized report
- **WHEN** the report of a run with a read-only workspace carries 9 MiB of session state
- **THEN** nothing is stored, the earlier session state is deleted and a warning is logged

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

### Requirement: Runs wait for the project image
A due task SHALL NOT start a run while its project has no usable image: a project using "Build from repository" whose builds give no usable image (`image-builds`, "Project image state"), or a misconfigured project (`configuration-management`, "Project without usable image source"). The task SHALL stay `queued` and show why; its run SHALL start within one scheduler tick once the image is usable. Started runs SHALL NOT be affected.

#### Scenario: Build failed
- **WHEN** task `DF-4` is queued, `DF` uses "Build from repository" and its latest build, build 2, failed
- **THEN** no run starts and the "Now" section of the task's details shows, below "queued", "Waits for a successful image build of DF. Build #2 failed." with "Build #2" linking to the build page

#### Scenario: Other waiting reasons
- **WHEN** task `DF-4` is queued and `DF` has no usable image because its latest build 3 is queued or running, because it has no build, or because it is misconfigured
- **THEN** the second line reads "Waits for a successful image build of DF. Build #3 is running." (or "is queued."), "Waits for a successful image build of DF. No build yet.", or "Waits for a project image: DF has no usable image source." with "DF" linking to the project's settings page

#### Scenario: Failed build of a former build project
- **WHEN** `DF` switched from "Build from repository" to "Image" after its latest build failed, and task `DF-4` is queued
- **THEN** a run starts with the project's image

#### Scenario: Build succeeds
- **WHEN** task `DF-4` waits for the image and build 7 of `DF` succeeds
- **THEN** a run of `DF-4` starts within one scheduler tick

#### Scenario: Running run unaffected
- **WHEN** run 2 of `DF-5` is running and a new build of `DF` starts
- **THEN** run 2 continues

### Requirement: Image of a run
Provisioning a run SHALL resolve the project image once and use it for the whole run: the project's image reference, the default image, or the digest reference `<image>@sha256:<digest>` of the project's latest successful build.

#### Scenario: Built image by digest
- **WHEN** a run of `DF` is provisioned and build 5 pushed `registry.example.org/df/df:ab12…-5` with digest `sha256:9f…`
- **THEN** the sandbox pod's image is `registry.example.org/df/df:ab12…-5@sha256:9f…`

#### Scenario: Image pinned for the run
- **WHEN** build 6 of `DF` succeeds while run 3 of `DF-1` is provisioning with build 5's image
- **THEN** run 3 keeps build 5's image

### Requirement: Assign for read-only subtask runs
`Assign` of a run of a task of kind `task` with a read-only workspace SHALL be read-only with the base branch and no task or WIP branch, SHALL name in `diff_base_branch` the effective base branch of its base task, SHALL contain only the tools a read-only subtask is offered, and SHALL carry the persona's system prompt followed by the read-only subtask instructions. Chat runs SHALL have an empty `diff_base_branch`.

#### Scenario: Assign for DF-21
- **WHEN** a run of read-only subtask `DF-21` (base task `DF-20`, project base `main`) connects
- **THEN** `Assign.workspace` is read-only with base branch `factory/task/DF-20`, `diff_base_branch` `main` and no task or WIP branch, and the system prompt ends with the read-only subtask instructions naming both branches

#### Scenario: Base task merged
- **WHEN** `DF-20` was merged into `main` and a message starts a new run of `DF-21`
- **THEN** `Assign.workspace` has base branch `main` and `diff_base_branch` `main`, and the instructions say that `DF-20` is done and merged

#### Scenario: Base task marked Done without a merge
- **WHEN** a board member marked `DF-20` Done without merging its PR and a message starts a new run of `DF-21`
- **THEN** `Assign.workspace` has base branch `factory/task/DF-20` and `diff_base_branch` `main`, the Git route's base branch is `factory/task/DF-20` too, and the instructions say that `DF-20` is done and not merged

### Requirement: Read-only subtask instructions
The read-only subtask instructions SHALL state that the checkout is read-only and pushes are rejected, name the checked-out branch, the branch to compare against and the base task's status when it is not active, say that a later message in the same run needs a fetch, that results and needed changes are reported (base task's PR, artifacts, `complete_task`), not made, and what to do if there is no change to check. They SHALL NOT assume a purpose such as a review.

#### Scenario: Instructions of DF-21
- **WHEN** a run of read-only subtask `DF-21` (base task `DF-20` with PR #12, project base `main`) connects
- **THEN** its instructions name `factory/task/DF-20` and `main`, say that pushes are rejected, point to `comment_on_pull_request`, `write_artifact` and `complete_task`, and don't contain the word "review"

#### Scenario: Cancelled base task
- **WHEN** `DF-20` is cancelled and a message starts a new run of `DF-21`
- **THEN** the instructions say that `DF-20` is cancelled and that a base task change the prompt needs but the checkout lacks is to be reported

#### Scenario: Nothing to check
- **WHEN** a run of read-only subtask `DF-21` connects
- **THEN** its instructions say to report and complete if the prompt asks for a check of changes and there are none, and that for other work few or no commits ahead are no reason to stop

### Requirement: Run end of a read-only subtask
When a run of a subtask without a pull request ends `completed` and the task becomes Done, that run end SHALL count as both its Completion and its Done for dependencies, and SHALL close its open questions and approval requests as marking it done does. A task that becomes `queued` instead ("Run end with undelivered prompts or a human status") counts only the Completion.

#### Scenario: Dependents of both kinds start
- **WHEN** `DF-23` depends on `DF-21` with kind `done`, `DF-24` with kind `completion`, both `awaiting_dependencies`, and a run of `DF-21` ends `completed`
- **THEN** `DF-23` and `DF-24` both become `queued`

#### Scenario: Queued instead of Done
- **WHEN** `DF-23` depends on `DF-21` with kind `done` and a run of `DF-21` ends `completed` while a message is undelivered
- **THEN** `DF-21` is `queued` and `DF-23` stays `awaiting_dependencies`

#### Scenario: Open approval closed
- **WHEN** the agent of `DF-21` raised a non-blocking approval request and then its run ends `completed`
- **THEN** `DF-21` is `completed` and the request is closed with reason `task-completed`

#### Scenario: Turn ended without completion
- **WHEN** a run of `DF-21` ends `end_turn`
- **THEN** `DF-21` is `waiting`

#### Scenario: Writable subtask without a push unblocks a done dependency
- **WHEN** `DF-78` depends on `DF-77` with kind `done`, and subtask `DF-77` of `DF-76` (same project), with a writable workspace, no PR, not on an existing branch, no recorded push of `factory/task/DF-77`, no other task has `DF-77` as base task, and no message for `DF-77` undelivered, ends a run `completed`
- **THEN** `DF-78` becomes `queued`

### Requirement: Read-only subtasks run in task slots
Runs of tasks of kind `task` with a read-only workspace SHALL count against `runs.maxConcurrent`, not `runs.maxConcurrentChats`, SHALL use the keep-alive window of tasks, and SHALL NOT be released to free a chat slot. A message within the keep-alive window SHALL continue the run on its existing checkout.

#### Scenario: Chat slots full
- **WHEN** all chat slots are taken, a task slot is free and read-only subtask `DF-21` becomes queued
- **THEN** `DF-21`'s run starts

#### Scenario: Task slots full
- **WHEN** `runs.maxConcurrent` runs of tasks are active, a chat slot is free and `DF-21` becomes queued
- **THEN** `DF-21` stays `queued` until a task slot frees

#### Scenario: Message within the keep-alive window
- **WHEN** `DF-21` ended a turn without `complete_task` and a message arrives 5 minutes later
- **THEN** the message starts the next turn in the same run, without a new checkout and without a new `workspace.read_only_checkout` notice

### Requirement: Interrupted items in the continuation summary
The continuation summary SHALL include interrupted agent messages with the text stored so far and interrupted tool calls with their last title, each marked "(interrupted)". Thoughts SHALL NOT be in the summary.

#### Scenario: Interrupted message
- **WHEN** run 1's last agent message "I will now refactor the" was interrupted when its sandbox was lost, and run 2 starts
- **THEN** the summary contains "I will now refactor the" marked "(interrupted)"

#### Scenario: Thought left out
- **WHEN** run 1 has a thought "maybe the cache is stale" and run 2 starts
- **THEN** the summary does not contain "maybe the cache is stale"

### Requirement: Continuation summary entries
The continuation summary SHALL contain the task title and description, the visible text of user messages (blocks marked `hidden` are left out), the agent text messages and one line per tool call, in transcript order.

#### Scenario: Tool calls in the summary
- **WHEN** run 1 executed a tool call titled `cargo test` that ended `failed` and run 2 starts
- **THEN** `Assign.continuation.summary` contains a line with `cargo test` and `failed`

#### Scenario: Agent messages of two runs stay separate
- **WHEN** the last agent message of run 1 and the first agent message of run 2 follow each other and carry the same message id
- **THEN** the summary has two agent entries

#### Scenario: Hidden blocks
- **WHEN** a user message has a hidden block
- **THEN** the summary does not contain its text

### Requirement: Continuation summary tool lines
A tool line SHALL contain the call's final title, kind and status and a short form of its input (command, paths, search pattern or URL, depending on the kind), cut to 160 bytes and without line breaks. Paths below the workspace SHALL be shown relative to it. Completed tool calls SHALL NOT be collapsed into a counted line.

#### Scenario: Command of an older call
- **WHEN** run 1 had 5 turns and its first turn executed the command `cargo build -p df-db`, which completed
- **THEN** the summary contains a tool line with `execute`, `cargo build -p df-db` and `completed`, and no output of that call

#### Scenario: Paths of an edit
- **WHEN** an edit call reports the location `/data/repo/src/billing/invoice.rs`
- **THEN** its tool line contains `src/billing/invoice.rs` and not `/data/repo`

#### Scenario: Long input
- **WHEN** a call's command is 2,000 bytes long
- **THEN** its tool line contains the first part of the command cut to 160 bytes and no line break

#### Scenario: Raw input cut by the runtime
- **WHEN** an execute call's raw input was cut by the runtime and is no longer valid JSON
- **THEN** its tool line shows the start of the raw input, cut to 160 bytes

#### Scenario: Completed calls stay individual
- **WHEN** run 1 executed 37 consecutive tool calls that all ended `completed` and the summary fits the cap
- **THEN** the summary contains 37 tool lines and no line `Tool: 37 calls completed`

### Requirement: Continuation summary recent window
For the tool calls of the last 2 turns of the earlier runs (the recent window), the summary SHALL also contain the call's output, cut to its first 512 and last 1,536 bytes, with diffs shown as path and changed line counts, or as path and "shortened" when the runtime shortened the diff. The outputs of the recent window together SHALL NOT exceed 24 KiB; the outputs of its oldest calls SHALL be left out first.

#### Scenario: Output in the recent window
- **WHEN** the last turn of run 1 ran a command whose output is 10 KiB and ends with `error[E0425]`
- **THEN** the summary contains the first 512 and the last 1,536 bytes of that output, including `error[E0425]`, and a marker with the number of bytes cut

#### Scenario: Diff in the recent window
- **WHEN** the last turn of run 1 edited a file with a diff that adds 12 lines and removes 3
- **THEN** the summary shows the path with `+12 -3 lines` and not the diff text

#### Scenario: Shortened diff in the recent window
- **WHEN** the last turn of run 1 edited a file whose diff the runtime marked truncated
- **THEN** the summary shows the path with `(shortened)` and no line counts

#### Scenario: Window over its limit
- **WHEN** the recent window has 20 calls with 2 KiB of output each
- **THEN** the outputs of the oldest calls are left out until the rest fits 24 KiB, and their tool lines stay

### Requirement: Dropped entries named in the summary
When the size cap dropped whole entries, the continuation summary SHALL contain, right after the task header, one line with their number that says that the factory tool `search_history` finds earlier messages of the project and that hits of this task carry its key. Window outputs removed at the cap SHALL NOT count. Without dropped entries the line SHALL be absent.

#### Scenario: Entries dropped
- **WHEN** the cap drops 120 entries of runs 1 to 5 of task `DF-31` and run 6 starts
- **THEN** the summary has the line `[120 older entries left out. The factory tool search_history finds earlier messages of the project; hits of this task carry the key DF-31.]` after the task header

#### Scenario: Only window outputs removed
- **WHEN** the cap removes 3 outputs of the recent window and drops no entry
- **THEN** the summary has no line about left-out entries

#### Scenario: Nothing dropped
- **WHEN** all entries of run 1 fit the cap and run 2 starts
- **THEN** the summary has no line about left-out entries

### Requirement: Continuation summary strategy
The control plane SHALL build the continuation summary with the strategy `minion` only if the task's project has the setting `continuation_summary: minion` and the instance has a factory minion model; otherwise it SHALL use the strategy `mechanical`. Building the summary for an `Assign` SHALL NOT call a model.

#### Scenario: Default project
- **WHEN** run 2 of a task in a project with `continuation_summary: mechanical` starts
- **THEN** the summary is the mechanical summary and no minion request is sent

#### Scenario: Minion selected but off
- **WHEN** the project has `continuation_summary: minion`, no minion model is set and run 2 starts
- **THEN** the summary is the mechanical summary

#### Scenario: Assign does not wait for a model
- **WHEN** the project has `continuation_summary: minion`, the minion provider does not answer and run 2 starts
- **THEN** `Assign` is sent without waiting for the provider

### Requirement: Minion summary job at run end
The transaction that ends a run SHALL enqueue a `minion.continuation_summary` outbox job for the task when the effective strategy is `minion` and the task has no such job that is waiting and not yet claimed. The job SHALL run in an outbox dispatcher that handles no other kind. It SHALL end without a minion call when the task's ended runs have no transcript items after the stored summary, the project's strategy is `mechanical` or the minion is off.

#### Scenario: Every end path enqueues
- **WHEN** run 1 of a task with strategy `minion` ends because its sandbox was lost
- **THEN** a `minion.continuation_summary` job for the task is enqueued in the same transaction

#### Scenario: Mechanical project enqueues nothing
- **WHEN** a run of a task in a project with `continuation_summary: mechanical` ends
- **THEN** no `minion.continuation_summary` job is enqueued

#### Scenario: Restart during a summary job
- **WHEN** the control plane restarts while a `minion.continuation_summary` job is pending
- **THEN** the job runs after the restart and the stored summary is updated

#### Scenario: Two quick run ends
- **WHEN** run 1 and run 2 of a task with strategy `minion` end before the dispatcher claims the job of run 1
- **THEN** the task has one waiting job, and one minion call covers both runs

#### Scenario: Run end while a job runs
- **WHEN** the job of run 1 is claimed and runs while run 2 ends
- **THEN** a second job is enqueued, and it covers the items of run 2

#### Scenario: Summary jobs do not delay titles
- **WHEN** 2 summary jobs wait for slow model responses
- **THEN** a pending `minion.task_title` job still runs without waiting for them

### Requirement: Stored minion summary
The control plane SHALL keep at most one stored summary per task with the transcript item id up to which it covers the transcript. A job SHALL send the previous summary and the oldest whole turns after that id that fit the input, only items of ended runs; on success it SHALL store the text with the id below the lowest item not sent, and enqueue a follow-up job when items remain. A lower id SHALL NOT replace a higher one; a failed job SHALL change nothing.

#### Scenario: Summary updated at run end
- **WHEN** run 1 of a task with strategy `minion` ends and the job succeeds
- **THEN** a stored summary exists for the task that covers the highest item id of run 1

#### Scenario: Next run end catches up
- **WHEN** the stored summary covers run 1, the job after run 2 was given up, and run 3 ends
- **THEN** the job after run 3 sends the items of runs 2 and 3 and the stored summary then covers run 3

#### Scenario: Backlog larger than the input
- **WHEN** the items after the stored summary fold to 600 KiB of entries and the job runs
- **THEN** it sends the oldest whole turns that fit, stores the id below the lowest item it did not send, and enqueues a follow-up job; after the follow-up jobs the stored summary covers all items and no item was skipped

#### Scenario: Whole turns at the input limit
- **WHEN** turn A has items 100 to 140, turn B has items 141 to 190, and only turn A fits the input
- **THEN** the job sends turn A and stores the cover id 140, and the next job sends items 141 to 190

#### Scenario: Tool status after the cut
- **WHEN** a backlog is split into two jobs and a tool call of turn 7 ended `failed`
- **THEN** no job cuts inside turn 7, and the summary sent with turn 7 shows the call as `failed`

#### Scenario: Active run not covered
- **WHEN** run 1 ended with items up to 499, run 2 is active with items 500 to 520, and a summary job runs
- **THEN** the stored summary covers at most item 499, and items 500 to 520 are sent by a later job once run 2 has ended

#### Scenario: Older job finishes last
- **WHEN** an attempt covering up to item 900 finishes after an attempt covering up to item 1,200 stored its result
- **THEN** the stored summary still covers item 1,200

### Requirement: Assign with a stored minion summary
With the strategy `minion` and a stored summary, `Assign` SHALL send the task header, the stored summary (at most 32 KiB: a longer one keeps its first 8 KiB and last 24 KiB with a cut marker) and the mechanical entries from the earlier of the first item after the covered id and the start of the recent window, within the size cap. Without a stored summary it SHALL send the mechanical summary.

#### Scenario: Stored summary used
- **WHEN** a stored summary covers all items of runs 1 and 2 and run 3 starts
- **THEN** `Assign.continuation.summary` contains the stored text under "Summary of earlier runs" and the mechanical entries of the last 2 turns under "Recent activity"

#### Scenario: Items after the stored summary
- **WHEN** the stored summary covers run 1, the job after run 2 was given up and run 3 starts
- **THEN** the summary contains the stored text and the mechanical entries of all items of run 2

#### Scenario: Long stored summary keeps the next step
- **WHEN** the stored summary is 40 KiB long and ends with the section "Next step" and run 3 starts
- **THEN** the summary contains the first 8 KiB and the last 24 KiB of the stored text, including "Next step", with a cut marker between them

#### Scenario: No stored summary yet
- **WHEN** the job after run 1 is still pending and run 2 starts
- **THEN** the summary is the mechanical summary and `Assign` is not delayed

### Requirement: Context usage of a run
The control plane SHALL store the latest `ContextUsage` (`used`, `size`) of a run on the run, replacing the previous value, and publish a task change (`TaskChanged`, not `RunChanged`) only when the stored value changed. A message with `size` 0 SHALL be ignored. The value SHALL stay after the run ends. A run without a message SHALL have no value, and a continuation run SHALL start without one.

#### Scenario: Latest value wins
- **WHEN** run R reports 100000 / 200000 and later 142000 / 200000
- **THEN** R's stored context usage is 142000 / 200000

#### Scenario: Window changes
- **WHEN** run R reports 50000 / 1000000 and, after the first result, 52000 / 200000
- **THEN** R's stored context usage is 52000 / 200000

#### Scenario: Unchanged value
- **WHEN** run R reports the value it already has
- **THEN** no notification is published

#### Scenario: Changed value
- **WHEN** run R of task T reports a new value
- **THEN** `TaskChanged` for T is published and no `RunChanged` is published

#### Scenario: Zero window
- **WHEN** run R reports `used` 100 and `size` 0
- **THEN** R's stored value is unchanged

#### Scenario: Kept after the run ends
- **WHEN** run R ends with a stored context usage of 142000 / 200000
- **THEN** the value is still stored on R

#### Scenario: New run after a continuation
- **WHEN** a follow-up message starts run 2 of a task whose run 1 had a context usage
- **THEN** run 2 has no value until its harness reports one, and run 1 keeps its own

### Requirement: Sidecar snapshot of a run
Creating a run SHALL store the project's sidecars on the run in the same transaction that creates the run row (an empty list for chat runs and for projects without sidecars). Every provisioning attempt of the run SHALL use that snapshot, and `Assign` and the system prompt of the run SHALL use the same snapshot.

#### Scenario: Snapshot with the run
- **WHEN** run 1 of `DF-7` is created while project `DF` has sidecars `playwright` and `postgres`
- **THEN** the run row stores both sidecars and the run's pod carries both

#### Scenario: Provisioned again
- **WHEN** run 1 of `DF-7` is provisioned again after a replica stopped, and a board member removed `postgres` in between
- **THEN** the pod still carries both sidecars of the stored snapshot

#### Scenario: Interrupted before provisioning
- **WHEN** a replica stops after creating run 1 of `DF-7` and before creating its sandbox
- **THEN** the next tick provisions the run with the two sidecars stored at creation

### Requirement: Commit of the sidecar files
For a run whose sidecars have file entries, the first provisioning attempt SHALL resolve the base branch's tip to a commit and store it on the run before reading any file; every later attempt SHALL read the files at the stored commit. A run without file entries SHALL NOT contact the forge for sidecar files.

#### Scenario: Commit stored
- **WHEN** run 1 of `DF-7` with sidecar `dex` (file entry `dev/dex.yaml`) is provisioned while the base branch's tip is `a1b2c3d`
- **THEN** the run stores `a1b2c3d` and `dev/dex.yaml` is read at `a1b2c3d`

#### Scenario: No file entries
- **WHEN** a run whose sidecars have no file entries is provisioned
- **THEN** the forge is not asked for sidecar files and the run stores no commit

### Requirement: Sidecar MCP servers in the harness settings
`AcpHarness.sidecar_mcp_servers` SHALL contain one entry per sidecar of the run's snapshot that has an MCP endpoint: the sidecar's name and the URL `http://localhost:<port><path>`, in the snapshot's order.

#### Scenario: Assign with a Playwright sidecar
- **WHEN** run 1 of `DF-7` connects with sidecar `playwright` (MCP on port 8931, path `/mcp`) and sidecar `postgres` (no MCP endpoint)
- **THEN** `AcpHarness.sidecar_mcp_servers` is exactly [`playwright`, `http://localhost:8931/mcp`]

### Requirement: Subtask without a pull request
A task of kind `task` SHALL count as a subtask without a pull request when it has a read-only workspace, or when its parent is a task of the same project, it has no PR, it was not started on an existing branch, no push of its task branch was ever recorded, the ending run included, and no other task has it as base task. When its run ends `completed`, it SHALL become Done instead of `in_review`, and the control plane SHALL enqueue no pull request job for that run end.

#### Scenario: Reviewer subtask completes without a push
- **WHEN** subtask `DF-77` of `DF-76`, with a writable workspace and no PR, ends a run `completed`, no run of `DF-77` recorded a push of `factory/task/DF-77`, no other task has `DF-77` as base task, and no message for `DF-77` is undelivered
- **THEN** `DF-77` becomes `completed` (Done) and no `pr.sync` job is enqueued for it

#### Scenario: Subtask pushed in an earlier run
- **WHEN** run 1 of subtask `DF-31` pushed `factory/task/DF-31` and was accepted, and run 2 ends `completed` while `DF-31` has no PR yet
- **THEN** `DF-31` becomes `in_review`

#### Scenario: Subtask pushes in the ending run
- **WHEN** subtask `DF-31` without a PR ends its first run `completed` and that run pushed `factory/task/DF-31`
- **THEN** `DF-31` becomes `in_review` and a `pr.sync` job that opens its PR is enqueued

#### Scenario: Top-level task without a push
- **WHEN** run 1 of `DF-1`, which has no parent, ends `completed` and `factory/task/DF-1` was never pushed
- **THEN** `DF-1` becomes `in_review`

#### Scenario: Writable subtask of a chat
- **WHEN** `DF-40`, with a writable workspace and a chat as parent, ends a run `completed` without a PR and without a push
- **THEN** `DF-40` becomes `in_review`

#### Scenario: Delegated task
- **WHEN** `LIB-5`, whose parent `DF-76` is in another project, ends a run `completed` without a PR and without a push
- **THEN** `LIB-5` becomes `in_review`

#### Scenario: Subtask on an existing branch
- **WHEN** subtask `DF-32` on the existing branch `fix/login`, without a PR, ends a run `completed`
- **THEN** `DF-32` becomes `in_review`

#### Scenario: Base task of another task
- **WHEN** subtask `DF-77` of `DF-76`, with a writable workspace, no PR and no push of `factory/task/DF-77`, is the base task of `DF-78`, and its run ends `completed`
- **THEN** `DF-77` becomes `in_review` and a `pr.sync` job is enqueued for it

#### Scenario: Message waiting
- **WHEN** subtask `DF-77` without a PR and without a push ends a run `completed` while a message for `DF-77` is undelivered
- **THEN** `DF-77` becomes `queued`

### Requirement: Recorded pushes decide whether a branch was pushed
For "Subtask without a pull request", only the push records of the task's runs SHALL decide whether its task branch was pushed, not the runtime's report. Every recorded push of the task branch SHALL count as pushed, whatever the verdict of the ref or of the push: a refused push can have reached the forge and can leave a pending exception request that a Done must not close.

#### Scenario: Unchanged branch reported as pushed
- **WHEN** a run of subtask `DF-77` ends `completed` without a commit or a push, and the runtime reports the task branch as pushed because its head is unchanged
- **THEN** `DF-77` becomes `completed` (Done) and no `pr.sync` job is enqueued for it

#### Scenario: Rejected push only
- **WHEN** every push of `factory/task/DF-77` by runs of subtask `DF-77` was rejected, and its run ends `completed`
- **THEN** `DF-77` becomes `in_review` and its pending requests stay open

#### Scenario: Push without a known result
- **WHEN** a push of `factory/task/DF-31` was forwarded, its final verdict was never recorded, and the run of subtask `DF-31` ends `completed` without a PR
- **THEN** `DF-31` becomes `in_review`

#### Scenario: Forge answer lost
- **WHEN** the forge's answer to a push of `factory/task/DF-31` was lost or timed out, so the ref is recorded `upstream-failed`, and the run of subtask `DF-31` ends `completed` without a PR
- **THEN** `DF-31` becomes `in_review`

### Requirement: Subtasks on the parent's branch wait for the parent's turn
A subtask whose base task is its parent SHALL NOT be started while the parent is at work, if it has undelivered messages and each of them is its assignment or was written by the parent's agent. The parent is at work while its run is `pending`, `provisioning`, `connecting`, `preparing`, `running` or `finalizing`, or `awaiting_input` or `awaiting_job` with an undelivered message. The subtask SHALL keep its status. Subtasks with another base task or none SHALL NOT wait.

#### Scenario: Review of the agent's own work
- **WHEN** the agent of `DF-20` creates `DF-21` with `base_task: "DF-20"` and `read_only: true`, commits after that in the same turn, and ends the turn
- **THEN** `DF-21` is `queued` until the turn has ended, and its first checkout contains the commit

#### Scenario: Second round without an open run
- **WHEN** `DF-21` is `completed` without an open run, and the agent of `DF-20` sends it "please look again" and commits a fix in the same turn
- **THEN** a new run of `DF-21` starts after the turn, and its checkout contains the fix

#### Scenario: Parent gets its next turn at once
- **WHEN** the push after the turn of `DF-20` is rejected with a finding, and the `push.rejected` message is undelivered while the run of `DF-20` is `awaiting_input`
- **THEN** `DF-21` stays `queued` until the next turn of `DF-20` has ended

#### Scenario: Push fails without a new turn
- **WHEN** the forge can't be reached for the push after the turn of `DF-20`, and its run becomes `awaiting_input` without an undelivered message
- **THEN** `DF-21` starts, on the commits that are on the forge

#### Scenario: Parent waits for a job
- **WHEN** the run of `DF-20` is `awaiting_job` without an undelivered message, and `DF-21` is `queued` with its assignment
- **THEN** `DF-21` starts, on the commits that are on the forge

#### Scenario: Parent's run ends
- **WHEN** the run of `DF-20` ends during a turn, for example by a stop, its budget or a lost sandbox
- **THEN** `DF-21` stays `queued` while that run is `finalizing` and starts after it has ended

#### Scenario: Board member's message
- **WHEN** `DF-21` waits for its first start while `DF-20` is in a turn, and a board member sends a message to `DF-21`
- **THEN** a run of `DF-21` starts at once with the assignment and the message

#### Scenario: Another base task
- **WHEN** the agent of `DF-19` creates `DF-22` with `base_task: "DF-20"` during its turn
- **THEN** `DF-22` starts without waiting for the turn of `DF-19`

### Requirement: Messages of the parent's agent wait in an open run
Between the turns of an open run of a subtask whose base task is its parent, a message of the parent's agent SHALL be held back while the parent is at work, and SHALL be sent to that run as soon as the parent's turn or run has ended. All other messages, answers to questions included, SHALL be sent as usual. A run that starts SHALL get all undelivered messages.

#### Scenario: Second round in the open run
- **WHEN** the run of `DF-21` is `awaiting_input`, and the agent of `DF-20` sends it a message and goes on working in the same turn
- **THEN** the run of `DF-21` gets the message right after the turn of `DF-20` has ended, and not before

#### Scenario: Board member writes meanwhile
- **WHEN** that message of the agent is held back and a board member sends a message to `DF-21`
- **THEN** the board member's message starts a turn of `DF-21` at once, and the agent's message stays held back

#### Scenario: Answer to a question
- **WHEN** `DF-21` waits for an answer in an open run while `DF-20` is in a turn, and the question is answered
- **THEN** `DF-21` gets the answer at once

#### Scenario: Keep-alive window passes
- **WHEN** a message of the agent of `DF-20` is held back and the keep-alive window of the run of `DF-21` passes
- **THEN** the run stays open and gets the message after the turn of `DF-20`

#### Scenario: Parent works again while the subtask starts
- **WHEN** a run of `DF-21` was created, and a new turn of `DF-20` starts before the runtime of `DF-21` connects
- **THEN** the run of `DF-21` gets its messages and works

### Requirement: Run waiting for a job
While a run is `awaiting_job`, its task SHALL stay `running`, and the control plane SHALL NOT apply the idle deadline or send `Release`. Apart from the infrastructure failures that fail any non-terminal run (for example `sandbox_lost`), the run SHALL end only by a stop (also that of a cancelled task) or the wall-clock budget; a prompt SHALL start its next turn. Mark done SHALL stay refused while the task is `running`, as during a turn.

#### Scenario: Job longer than the keep-alive
- **WHEN** the run of `DF-7` is `awaiting_job` in an instance with `runs.keepAliveSeconds` 600 and 40 minutes pass after its turn end
- **THEN** no `Release` is sent, the run is still `awaiting_job` and `DF-7` is `running`

#### Scenario: Job message wakes the run
- **WHEN** the job of a run in `awaiting_job` exits
- **THEN** the `job.ended` message is sent as a prompt and the run becomes `running`

#### Scenario: Keep-alive after the job's turn
- **WHEN** the turn that handled the `job.ended` message ends and no job runs
- **THEN** the run becomes `awaiting_input` and its idle deadline is that turn end plus the keep-alive window

#### Scenario: Budget while waiting for a job
- **WHEN** the wall-clock budget plus grace passes while the run is `awaiting_job`
- **THEN** the control plane sends `Cancel` and the run ends `cancelled`

#### Scenario: Reconnect while waiting for a job
- **WHEN** the runtime of a run in `awaiting_job` reconnects to another replica
- **THEN** that replica sends no `Release` and the run stays `awaiting_job`
