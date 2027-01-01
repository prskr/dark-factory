# Design

## Context

- The runtime owns every job (`crates/factory-agent/src/jobs.rs`, ADR-0078). `Jobs::is_pending` decides after a turn whether the run becomes `awaiting_job`. A job counts while it runs, and after its `JobEnded` until the `job.ended` prompt has been part of a turn.
- `Jobs::stop_all` stops the running jobs at run end and returns a `job.killed` notice for each. It sends no `JobEnded`.
- `complete_task` (`crates/df-agent-channel/src/tools.rs`) checks for open subtasks, stores the summary, closes the pending requests and answers with `end_run_after_turn`. It does not look at messages.
- The runtime ends the run after that turn even if prompts are queued (`acp-harness`, "complete_task called"). `run_ended` (`crates/df-core/src/task_transition.rs`) then makes the task `queued` because a message is undelivered, but it has already recorded the completion, told the parent and the dependents, and enqueued the ready state of the pull request.

## Goals / Non-Goals

**Goals:**
- A dev server can run beside the work without holding the run open.
- A completion is not announced while the agent still has messages to read.

**Non-Goals:**
- Closing every window in which a message can miss the run (D4): rejected.
- Restarting a fire-and-forget job in the next run: rejected. The agent starts it again.

## Decisions

Peter Kurfer decided the behavior in D1, D2 and D3 on 2027-01-01. The others are decisions of this proposal.

### D1: A flag on the job, and the runtime alone knows it

`fire_and_forget` is a boolean argument of `run_job`, stored on the `Job` entry. Three places read it:

| Place | Normal job | Fire-and-forget job |
|---|---|---|
| `Jobs::is_pending` | counts while it runs | does not count |
| end of the job (`Supervisor::run`) | `JobEnded`, counted in `awaiting_message` | nothing |
| `Jobs::stop_all` | stopped, `job.killed` notice | stopped, no notice |

The control plane learns nothing new: a run with only fire-and-forget jobs reports `AWAITING_INPUT` like a run without jobs. So the keep-alive window, the release of idle chats, "Mark done", a blocking question and the detection of stalled subtasks work without a change.

The result text of `run_job` differs, because the normal one promises a message: "Started job-1. Its output goes to <log path>. You get no message when it ends. It is stopped when the run ends."

*Rejected:* a separate tool (`start_service`). It would repeat the arguments, the limit, the log and `cancel_job` for one difference.

### D2: Silent also when the job ends by itself

A server that crashes at its start sends no message. The agent sees it when it uses the server, reads the log, or calls `cancel_job`, whose error names the exit code of an ended job.

*Rejected:* a message on an early end, or only on a failure. It can start a turn that nobody needs, and with D3 it would also block `complete_task`.

### D3: `complete_task` counts all undelivered messages

The check uses `list_undelivered_messages` (`crates/df-db/src/tasks.rs`), which exists. No author is an exception, `job.ended` included: every undelivered message starts a new run today, so every one is worth a turn in this run. The messages of the current turn don't count: a message is delivered once its `UserMessage` event is stored, and the runtime sends these events right after `TurnStarted`, before any tool call of the turn.

The open subtasks are checked first, as today. Both errors tell the agent to end its turn.

Error text, with the number filled in:

> you cannot complete the task yet. Messages waiting for you: 2. End your turn now to get them as your next input. Handle them, then call complete_task again.

The refused call changes nothing: no summary, no closed requests, no `end_run_after_turn`. The agent ends its turn, the control plane sends the held-back messages, and they start the next turn of the same run. A run with an undelivered message is never released, so this also works with `runs.keepAliveSeconds: 0`.

*Rejected:* return the messages in the error. That is a second way of delivery next to the prompt, with its own record of what the agent has read, its own author lines and its own transcript entry.

### D4: The check is at the call, not at the end of the turn

A message that arrives after a successful call still meets a run that ends, and starts a new one. The time between the call and the end of the turn is short: the agent has only its last words left. Two kinds of message can't be seen at the call at all: a `push.rejected` from the push after the turn, and the end of a job that exits after the call.

*Rejected:* check again at the end of the turn and take the completion back. The runtime decides there without the control plane (`determine_run_outcome`), so this needs a protocol change, and the agent has already been told that the completion is recorded.

### D5: A merge of the last subtask costs one more turn

`merge_subtask_pr` queues the message that the subtask is done on its caller. "Merge, then complete" in one turn is therefore refused; the agent gets the message and completes in the next turn. Today the same sequence ends the run and starts a new one, so the change saves a sandbox start here too. The base skill and the playbook say it, so that the agent ends its turn after the last merge without a failed call.

The e2e script `crates/fake-acp-agent/scripts/task-tree.yaml` has this sequence and changes: the feature agent completes when it is told that its second iteration is done.

`cancel_subtask` is different: it queues no message for its caller, so "cancel, then complete" works in one turn.

### D6: What agents are told

**`run_job`** (`contract/mcp/factory-tools.v2.json`), new parameter `fire_and_forget`:

> For a process that should only run beside your work, such as a dev server. The run does not wait for it, no message arrives when it ends, and it is stopped when the run ends. Default false.

The description of the tool gets "(except with fire_and_forget)" after "a message arrives when it ends".

**`complete_task`**, at the end of the description: "It also fails while messages are waiting for you: end your turn to get them, then call it again."

**Base skill and playbook**, new bullet in "Network and tools" after the one about `run_job`:

> - Start a process that should only run beside your work, such as a dev server, with `run_job` and `fire_and_forget: true`. The run does not wait for it and you get no message about it, also when it crashes: read its log if it does not answer. It is stopped when the run ends, also when the run ends because nobody wrote to you for a while; start it again in the next run. Never use it for a command whose result you need.

The existing bullet about blocking questions in the same section gets the exception, because a run with only fire-and-forget jobs can end as blocked:

> - While a job runs, the run waits for the job, not for an answer: a blocking question asked then does not end the run as blocked; the answer still arrives as a message. This does not apply to a job started with `fire_and_forget`.

New bullet in "Finishing":

> - `complete_task` fails while messages are waiting for you. End your turn: they arrive as your next input. Handle them, then call `complete_task` again. `merge_subtask_pr` also queues a message for you (the subtask is done), so end your turn after the last merge and complete in the next one.

## Risks / Trade-offs

- [An agent uses `fire_and_forget` for a test suite, ends its turn, and the run ends after the keep-alive window without the result] → The parameter, the skill and the playbook say what it is for. The default stays `false`.
- [The agent believes in the next run that its server still runs] → The result of `run_job`, the skill and the playbook say that it ends with the run.
- [The agent reads the waiting messages and then forgets to call `complete_task` again] → The error names the second call. Without it the task goes to `waiting`, as after every turn without a completion, and a subtask that stalls wakes its parent. A turn that answered a board member is no stall, so then the parent is not told; the board member who wrote sees the task in `waiting`. Accepted.
- [A steady flow of messages delays the completion] → Accepted. Each of them would start a new run today.
- [A subtask is refused because of a message of its parent's agent, which is held back while the parent is in a turn] → No deadlock. The turn of the parent does not wait for the subtask; when it ends, the message reaches the open run.
- [An agent calls `complete_task` a second time in the same turn, after a successful call and a new message] → The second call fails, but the run still ends completed and a new run brings the message, as in D4.
