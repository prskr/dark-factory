# ADR-0078: Jobs are owned by the runtime and end in a message

- **Status:** Accepted (change `run-job-tool`; amended 2027-01-01 by change `fire-and-forget-jobs-and-completion-guard`, not built yet: fire-and-forget jobs end without a message, and the run does not wait for them)
- **Date:** 2026-12-14
- **Related:** [ADR-0027](0027-agent-protocol-delivery-and-typed-tool-calls.md), [ADR-0061](0061-run-transitions-through-one-transition-function.md)

## Context

Agents start long commands (a test suite of 30 minutes or more) in the background of their harness, because a foreground command of Claude Code stops after 10 minutes. The turn then ends, the keep-alive runs out, the run ends and the harness's process group is killed with the command in it. Over ACP the agent can only act inside a prompt, so even a run that stayed up would not wake the agent when the command ends. The fix has to work for every harness (Claude Code, OpenCode, full-harness mode).

## Decision

- The runtime owns the process. The factory tools `run_job` and `cancel_job` are listed in the factory tool file like all factory tools, but the runtime executes them itself and never forwards them to the control plane.
- When a job ends on its own or by its timeout, the runtime reports `JobEnded` over the agent stream, and the control plane queues a message from the system principal `job.ended`. The agent learns about the end through the normal message path.
- A turn that ends while a job runs puts the run into the new state `awaiting_job`: the task stays `running`, the keep-alive deadline does not apply, and chat slot pressure does not release it. The wall-clock budget, a stop and a done task still end it.
- A job never outlives its run: at run end the runtime stops it and writes a transcript notice, without a message.
- Exception (amended 2027-01-01): a job started with `fire_and_forget`, such as a dev server, does not put the run into `awaiting_job` and ends without a message or a notice, however it ends. The runtime still owns it and stops it at run end.

## Consequences

- One mechanism for every harness; no harness-specific background handling.
- Hold-back during a turn, delivery after reconnects and "a message that misses the run starts the next one" apply to job ends without new code.
- The job tools are the only factory tools without a stored tool call record; their record is the harness's tool call in the transcript and the `job.ended` message.
- A run can hold a sandbox (and, for a chat, a chat slot) up to `runs.maxWallClockSeconds` while it waits for a job.
- A new run state that the state machine, the database constraint and the UI know.

## Alternatives considered

- **Raise the harness's foreground timeout** (`BASH_MAX_TIMEOUT_MS` for Claude Code): only one harness, blocks the agent for the whole command, and a turn that long still has nothing to wake it after the run's keep-alive. Rejected.
- **The control plane starts the job** (store the call, then send a start command to the runtime): a new command message and idempotency for "start", for an audit record the transcript already has. Rejected.
- **The runtime sends the prompt itself**: a second delivery path with its own transcript event, its own hold-back rule and no fallback when the run ends first. Rejected.
- **Keep the run in `running` or `awaiting_input` while it waits**: `running` without an open turn hides what the run waits for; `awaiting_input` would make the task `waiting` and expose the run to the idle deadline and the chat release. Rejected.
- **Jobs that outlive the run** (a sidecar or a detached pod): the task volume is locked by one sandbox at a time and the job would need its own lifecycle. Rejected.
