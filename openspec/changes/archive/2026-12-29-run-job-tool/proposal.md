# Proposal

## Why

An agent that starts a long command (the Dark Factory test suite takes 30 minutes or more cold) runs it in the background of its harness, because Claude Code stops a foreground Bash command after 10 minutes. The turn then ends with `end_turn`, the run waits `runs.keepAliveSeconds` and is released, and the runtime kills the harness process group with the job in it. Even a longer keep-alive would not help: over ACP the agent acts only inside `session/prompt`, so nobody tells it that the job finished. Agents need a way to run long commands that survives the turn end and wakes them when the command is done.

## What Changes

- New factory tool `run_job(command, timeout_seconds?)`, executed by the runtime (not the control plane) for every harness (Claude Code, OpenCode, full-harness mode). It starts `sh -c <command>` in the workspace with closed stdin, confined like the harness, in its own process group, and returns at once with a job id (`job-<n>`) and the log path `/tmp/df-jobs/<id>/output.log`. stdout and stderr go into this one file in the order they were written. At most 4 jobs run at the same time per run.
- New factory tool `cancel_job(job_id)`: stops a running job (SIGTERM to its process group, SIGKILL after 10 s) and returns how it ended.
- When a job exits or its timeout stops it, the runtime sends a new agent message `JobEnded` (job id, command, exit code or signal, duration, log path, last 50 lines of the log). The control plane queues a message from the system principal `job.ended` with that content. It reaches the agent as the next prompt like every other message: at once if the run waits, after the turn if a turn is open. A `JobEnded` that arrives when the run is already ending (stop, done task, budget, release) queues no message, so it never starts or reopens a run; the transcript gets a notice instead.
- New run phase `RUN_PHASE_AWAITING_JOB` and run state `awaiting_job`: a turn ended while a job runs, or while the message of an ended job has not arrived yet. The run and its sandbox stay up, the task stays `running`, and no idle deadline applies, so the keep-alive `Release` never ends the run. It ends with the job's message (next turn), a human message, a stop, a done task or the wall-clock budget (`runs.maxWallClockSeconds`). Chat slot pressure never releases a run in `awaiting_job`.
- At run end (cancel, stop, budget, `complete_task`, release) the runtime kills every running job before it stops the harness and writes a transcript notice `job.killed` per job. No `job.ended` message is queued for them. A stream reconnect does not touch jobs: the runtime process keeps them, and its outbox replays `JobEnded`.
- The built-in skill `dark-factory-basics` (`crates/df-core/skills/dark-factory-basics/SKILL.md`, source `product/agent-playbook.md` §1) tells agents to use `run_job` for every command they do not want to wait for (above all test suites and heavy builds), and not to use the background features of their harness: Dark Factory does not see those processes, and they die with the sandbox after the idle timeout.
- No stopgap environment variable (`BASH_MAX_TIMEOUT_MS`): the tool replaces it.

## Capabilities

### New Capabilities
- `jobs`: jobs that an agent starts in its run's sandbox with `run_job` and `cancel_job`: start, output log, limits, timeout, the `job.ended` message, behaviour at run end and on reconnect, and the agent instructions about jobs.

### Modified Capabilities
- `run-orchestration`: run phases gain `awaiting_job`; a new requirement for the run and task while a job is awaited (no idle deadline, ended by stop, cancel or budget, woken by a message); subtasks on the parent's branch treat an `awaiting_job` parent like an `awaiting_input` one; prompts reach an `awaiting_job` run.
- `factory-tools`: the tool set v2 contains `run_job` and `cancel_job`; the control plane does not store or audit their calls (exactly-once execution names the exception).
- `factory-mcp-server`: calls of the job tools are executed by the runtime and are not forwarded to the control plane.
- `chats`: chat runs are offered `run_job` and `cancel_job`; an idle chat run that awaits a job does not give up its slot.

## Impact

- Contract: `contract/mcp/factory-tools.v2.json` (two tools), `contract/proto/darkfactory/agent/v1/agent.proto` (`AgentMessage.job_ended = 20`, message `JobEnded`, enum `JobEnd`, `RunPhase.RUN_PHASE_AWAITING_JOB = 5`), `contract/README.md`.
- `factory-agent`: new module `crates/factory-agent/src/jobs.rs` for the job registry (spawn through the `sandbox` wrapper, log file, timeout, cancel, kill at run end), `crates/factory-agent/src/runtime_handler.rs` (local dispatch of the job tools), `crates/factory-agent/src/runner.rs` and `crates/factory-agent/src/runner/turns.rs` (the idle wait also waits for jobs, phase `AWAITING_JOB`, kill before `stop_harness`).
- `df-core`: `RunState::AwaitingJob` in `crates/df-core/src/domain.rs`, `RunEvent::JobWaitStarted` in `crates/df-core/src/run_transition.rs`, `system_reason::JOB_ENDED`.
- `df-db`: migration for the run state `awaiting_job`; queueing the `job.ended` message.
- `df-agent-channel`: `crates/df-agent-channel/src/session.rs` persists `JobEnded` and maps the new phase; a forwarded job tool call gets an error; `crates/df-agent-channel/src/assign.rs` adds the tools to `CHAT_TOOLS`.
- `df-web`: readable run state labels in the task and chat views ("Waiting for input", "Waiting for job", …), in place of the raw state.
- Docs: `design/agent-run.md` §6, `docs/content/architecture/agent-runs.md`, `docs/content/using/chats.md`, `crates/df-agent-channel/docs/configuration.md` (keep-alive keys), `product/agent-playbook.md` §1.
- Domain model: new glossary term **Job**; **Run** no longer lists "job" under _Avoid_. New ADR-0078 "Jobs are owned by the runtime and end in a message".
- Tech debt (`cargo xtask tech-debt for --change openspec/changes/run-job-tool`):
  - TD-55 "RuntimeTiming measurement repeated per operation": stays; no new timed operation is added.
  - TD-142 "A teardown aborted at shutdown leaves the sandbox": stays; the teardown path does not change.
  - TD-7 "Behaviors without a test": stays; it lists older runtime behaviors this change does not touch, and every new behavior gets its own test.
  - TD-15 "Duplicated run update and publish" and TD-22 "`pod_ip` missing when the runtime connects first": stay; `mark_started`, `mark_connected` and `notify_run` in `crates/df-db/src/runs.rs` do not change.
  - TD-92 "The continuation summary reads every earlier transcript item of the task", TD-150 "Harness-specific tool input keys of the continuation summary are unverified" and TD-151 "Tool calls without a turn id get no output in the recent window": stay; only an accessor is added to `crates/df-db/src/transcript.rs`.
  - TD-157 "A queued parent and its subtask on the parent's branch can start in the same scheduler pass": stays; the change only touches `release_idle_chat_run` in `crates/df-db/src/runs.rs`, not `due_tasks`.
  - TD-66 "`start_finalizing` takes a flag argument": stays; no third finalize variant is added (the new state reuses the `Done` and `Budget` paths in `crates/df-core/src/run_transition.rs`).
  - TD-68 "Keep-alive tests wait on real deadlines": stays; the new keep-alive tests follow the existing pattern with short windows, and the clock injection is a change of its own.
  - TD-89 "The check enum exists three times": stays; `crates/df-db/src/push_checks.rs` is only named as the precedent for a system message and does not change.

## Out of Scope

- A tool to read job output: the agent reads the log file with its own tools (rejected).
- Input to a running job and streaming its output to the agent or the UI (rejected).
- A view of running jobs in the web UI and a human action to cancel one: backlog (proposed at archive).
- Jobs that outlive their run (for example in a sidecar or across runs): rejected; a job ends with its sandbox.
- A configurable job limit per run or per project: backlog (proposed at archive); the limit is fixed at 4.
- A size cap of the job log: backlog (proposed at archive); the pod's ephemeral storage limit applies.
