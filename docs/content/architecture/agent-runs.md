---
title: Agent runs
weight: 1
---

A **task** is a unit of work for one persona in one project. A **run** is one sandbox lifetime that
works on a task: it starts when the task has something to do (a new task, a message, a resume time
that passed) and ends when the agent is done, waits too long for an answer, or is stopped. A task
usually has several runs. Its code lives in Git, on the branch `factory/task/<KEY>`; the task volume
only caches the checkout between runs. A task with a [read-only workspace](#read-only-workspaces)
(a chat) has no volume.

## One run

```mermaid
sequenceDiagram
    autonumber
    participant UI as Web UI / DB
    participant CP as Control plane
    participant K as Kubernetes
    participant R as Runtime (sandbox)
    participant H as Harness
    participant G as Gateway
    participant DB as Database
    participant O as Outbox dispatcher
    participant F as Forge

    UI->>CP: task queued (new task or message)
    CP->>K: task volume task-<key> (writable workspaces only), NetworkPolicy, sandbox pod
    K-->>CP: pod started (pod IP)
    R->>CP: connect (mTLS), Hello
    CP->>R: Assign (gateway URL, placeholder key), Prompts
    R->>G: clone or fetch through the Git proxy
    G->>F: forward with the forge credential
    H->>G: model requests (placeholder key)
    G->>CP: usage records
    R->>H: start session (new or resumed)
    loop each turn
        R->>H: prompt (messages with author lines)
        H-->>R: updates (messages, tool calls)
        opt board member presses Interrupt during a turn
            UI->>CP: interrupt (audit run.interrupt)
            CP->>R: Interrupt (name of the board member)
            R->>H: session/cancel
            R->>CP: TurnEnded (CANCELLED, interrupted by)
        end
        R->>CP: transcript events
        R->>G: push factory/task/<KEY> (push checks)
        R->>CP: push report
        opt first commit ahead of base
            CP->>DB: enqueue pr.sync (same transaction as the push report)
        end
        opt held-back messages after persisted TurnEnded
            CP->>R: Prompts (all released messages)
        end
    end
    Note over CP,R: waits for messages until the idle deadline
    CP->>R: Release (or Cancel)
    R->>G: push task branch, WIP snapshot
    R->>CP: run report (outcome, workspace state)
    CP->>K: delete pod (volume stays)
    CP->>DB: enqueue pr.sync (open if pushed, ready if completed) with the run end
    O->>F: open draft pull request, mark it ready, post the completion summary (retried)
```

1. **Scheduling.** A task is due when it is `queued` (or `rate_limited`) and its resume time has
   passed. Up to `runs.maxConcurrent` runs of tasks (default 4) are active at a time; further due
   tasks wait, oldest first. [Chats](../using/chats.md) have their own limit,
   `runs.maxConcurrentChats` (default 2): a chat never waits behind task runs, and a queued chat
   with no free chat slot makes the chat run that has been idle the longest release its slot. A
   chat that is archived starts no run. A task never has two active runs. The scheduler notices a due resume time on its
   tick (`scheduling.tickMillis`, 5 s by default), so a due task starts within one tick.
2. **Provisioning.** For a run of a task with a [base task](../using/delegation.md#base-task)
   the control plane first creates the base task's branch through the forge, unless it exists; a
   refusal ends the run `failed` with `base branch: <reason>`. For a writable workspace it ensures
   the task volume exists; a [read-only workspace](#read-only-workspaces) gets no volume. It
   creates a NetworkPolicy for the run, then the sandbox pod (the
   project's image with the runtime and harness mounted read-only, the configured runtime class and
   the run's [sidecars](#runs-with-sidecars)), and makes the pod the policy's owner.
3. **Connecting.** The runtime dials the control plane with its pod certificate. The control plane
   resolves the certificate to the run and sends the `Assign`: repository URL through the Git proxy,
   branches, the project's hidden paths, the commit identity (the run's persona identity: display name and commit email, copied onto the run when it is created; a run without one is not started and the runtime fails an `Assign` that has none), system prompt (with a `Sandbox` section when paths are hidden), harness settings, the harness environment (the gateway's
   [inference endpoint](../security/inference-endpoint.md) as base URL, a placeholder API key and the
   instance CA; no credential), budgets and the continuation of earlier runs (harness session id and
   a transcript summary; for a read-only workspace also the stored session state). The `Assign`
   also carries the run's [skills](../using/skills.md) and the harness's skill directories. The
   first `Assign` of a run stores the skills it selects (the built-in skills that apply to every
   run and the skills of the persona and the project) as the run's snapshot, and every later
   `Assign` of the run repeats the snapshot, so an edit during the run changes nothing. Skills over
   4 MiB end the run `FAILED` before the harness starts.
4. **Preparing.** The runtime clones or updates the workspace through the Git proxy and writes its
   own `.git/config` and sparse checkout patterns; files below [hidden
   paths](../using/hidden-paths.md) are left out or removed. A task branch without commits of its
   own is moved to the tip of its base branch (and, if it exists, on the remote), so a reviewer
   based on another task sees that task's new commits. Anything left on the volume is treated
   as untrusted. Then the runtime replaces the harness's skill directory below its home with the
   run's skills (read-only, without following links), warns about repository skills that have the
   name of one of them, and writes the harness files (system prompt, settings) after that.
5. **Turns.** The harness works on the prompt. Every message and tool call is streamed to the
   control plane as transcript events, which it stores as the task's transcript, one *item* per
   message, thought, tool call (updates merged), plan, notice, turn start or end and forge or
   factory activity. A message that is still streaming is a draft item: the replica that holds the
   agent stream rewrites it about once per second, and acknowledges the chunks to the runtime only
   once a draft write has stored them, so a replica that fails loses no text (the runtime sends
   the rest again to another replica). The live text goes to the open pages over PostgreSQL
   `NOTIFY` (at most every 150 ms per item), which is why a page on any replica shows a message
   growing. An item that was unfinished when its turn was interrupted or its run ended is marked
   `interrupted` and kept; a message or thought is cut at 1 MiB (marked `truncated`). Once a run
   has ended, its items no longer change: later runtime events of the run are acknowledged and
   dropped with a warning. After a turn with new commits the runtime
   pushes the task branch. The first push ahead of the base branch enqueues the draft pull request;
   an outbox job opens it (see [Pull request actions](#pull-request-actions)). All messages waiting
   at turn start form one harness input, in queue order. Each starts with the same readable author
   name as in the UI and a colon, for example `Peter Kurfer:` or `Task assignment:`. A continuation
   summary stays first ([framing](#continuation-across-runs)).
6. **Waiting.** Between turns the run waits for messages. A message queued in the UI reaches the
   agent at the next turn boundary without a new run. Messages released together arrive in one
   `Prompts` control message, including after reconnects, so they start one turn. After
   `runs.keepAliveSeconds` (default 600) without a message, the control plane releases the run; a
   chat run waits `runs.chatKeepAliveSeconds` (default 1800) instead. While a
   [job](#jobs) is pending after a turn, the runtime reports `AWAITING_JOB` instead of
   `AWAITING_INPUT`: the run becomes `awaiting_job`, the task stays `running` and no keep-alive
   applies.
   **Interrupting a turn.** A board member can end the current turn without ending the run (see
   [Interrupt](../using/tasks.md#interrupt-stop-mark-done-cancel)). Only a run in state `running`
   whose last persisted turn event is a `TurnStarted` qualifies: between the persisted `TurnEnded`
   and the `AWAITING_INPUT` report the run stays `running` while the runtime pushes, but has no turn
   to interrupt. A run is `preparing` from the runtime's first connect until the runtime reports
   the `RUNNING` phase just before its first turn, and `running` during every turn after that. The
   control plane audits `run.interrupt` and notifies all replicas through PostgreSQL with the id of
   the open turn; the replica that holds the run's stream sends `Interrupt` (name and turn id) if a
   turn is open. Nothing is stored, so an interrupt that finds no turn, or a runtime that is
   reconnecting, is lost, and the runtime ignores an interrupt whose turn id is not its current
   turn. The runtime sends the ACP notification `session/cancel`, completes open Dark Factory tool
   calls (and those started until the turn ends) with a cancelled result, and waits up to 5 seconds
   for the response to the outstanding `session/prompt`. If that response has stop reason
   `cancelled`, the turn ends with `TurnEnded` (stop reason `CANCELLED`, `interrupted_by`). Queued
   prompts start the next turn, whose input begins with "Your previous turn was interrupted by
   *name*."; otherwise the run reports `AWAITING_INPUT`. A turn that completed on its own (another
   stop reason) is not marked interrupted. If the harness fails the cancel or does not answer
   within 5 seconds, the turn ends as an error without the interrupt marker and the run fails; a
   rate-limit error as the response ends the turn and the run `RATE_LIMITED`.

   ```mermaid
   stateDiagram-v2
       running --> awaiting_input: turn ends, or Interrupt without queued messages
       awaiting_input --> running: message starts a turn
       running --> awaiting_job: turn ends while a job is pending
       awaiting_job --> running: message starts a turn
       running --> running: Interrupt with queued messages (next turn starts at once)
       running --> finalizing: Stop run, Cancel, Release
       awaiting_input --> finalizing: Stop run, Cancel, Release
       awaiting_job --> finalizing: Stop run, Cancel
   ```
7. **Finalizing.** The runtime stops every running [job](#jobs), then the harness (and the process
   group it started), pushes the task branch, writes a WIP snapshot of uncommitted files to
   `factory/wip/<KEY>` and reports the outcome. A run with a read-only workspace pushes nothing and
   packs the files of its harness session into the report instead. The control plane deletes the
   pod; the task volume of a writable workspace stays for the next run.

## Runs with sidecars

A run of a task takes its project's [sidecars](../using/sidecars.md) when it is created and keeps
them; a chat run gets none. Each is an init container with `restartPolicy: Always` (a Kubernetes
native sidecar) with a start probe, so the sidecars start one after another and the agent container
starts after the last probe passed. They stop when the agent container ends. The repository files
of their file entries go into one `ConfigMap` per run, owned by the pod.

```mermaid
sequenceDiagram
    participant CP as Control plane
    participant F as Forge
    participant K as Kubernetes
    participant S as Sidecars
    participant R as Agent container
    CP->>F: read sidecar files at the base branch commit
    CP->>K: check the pod against the ResourceQuotas
    CP->>K: NetworkPolicy, pod, files ConfigMap
    loop each sidecar, in order
        K->>S: start, wait for the start probe
    end
    K->>R: start the runtime
    R->>CP: connect
    Note over CP,S: a sidecar that fails before this ends the run with its name
    R->>K: agent container ends
    K->>S: stop
```

The connect deadline of such a run is `runs.connectTimeoutSeconds` plus the sum of the sidecars'
start timeouts plus 30 s. After the agent container started, the kubelet restarts a sidecar that
exits, and the run goes on.

## How a run ends

| Outcome | Task status afterwards |
| --- | --- |
| `completed` (the agent called `complete_task`) | `in_review`; the pull request is marked ready and gets the completion summary of this run (see [Pull request actions](#pull-request-actions)). A subtask without a pull request is `completed` (done) instead: a [read-only subtask](#read-only-subtask-checkout), or a writable subtask whose parent is a task of the same project, that has no pull request, was not started on an existing branch, whose task branch no run recorded a push of, whatever the verdict, and that no other task builds on as its base task. No job runs for it, dependents of both kinds start and its open requests are closed |
| `end_turn` (idle deadline passed) | `waiting` |
| `blocked` (a blocking question was not answered in time) | `blocked` |
| `rate_limited` (the model provider's usage limit) | `rate_limited`, with a resume time; the next run starts automatically and continues |
| `limit_reached` (a budget, or the harness's token or turn limit) | `limit_reached` |
| `sandbox_lost`, `connect_timeout`, `provisioning_failed` | `queued` again with a growing delay (the n-th resume after n times `scheduling.resumeBackoffSeconds`, 2 minutes by default), up to `runs.maxAutoResumes` (default 3) times; then `failed` |
| `cancelled` (stopped by a human, or over the wall-clock budget) | `waiting`; a cancelled task stays `cancelled`, a task marked done stays `completed` |
| `failed` | `failed` |

If messages are still undelivered at the end of a run, the task becomes `queued` instead, so the next
run picks them up.

## Agent tools

The control plane gives every run the factory tools of `contract/mcp/factory-tools.v2.json`; the
harness sees them as the MCP server `factory`. Calls are executed by the control plane, scoped to
the run's task, and at most once per `call_id`. The [job tools](#jobs) are the exception: the
runtime executes them.

When the run's project has an [MCP server](../using/mcp-servers.md) enabled, the runtime registers a
second stdio server `ext` next to `factory`: `factory-agent mcp-relay`, a transport bridge to the
gateway's [MCP endpoint](../security/mcp-endpoint.md). Calls to third-party tools never pass through
the control plane. The transcript marks a tool call as a factory call when its tool name, after
stripping an optional `mcp__` or `mcp_` prefix, is `factory`, one separator (`__`, `.`, `_` or `/`)
and the name of a tool of the `factory` server (Claude Code calls them `mcp__factory__<tool>`,
Mistral Vibe `mcp_factory.<tool>`); every other call is a harness call, also a code tool call whose
code calls factory tools. `ext` is registered in `session/new` and `session/load` for every harness,
and only for runs whose `Assign` carries the endpoint (a server enabled during a run reaches the
next run's `Assign`).

Each [sidecar](../using/sidecars.md) MCP server of the run is registered after `factory` and `ext`
in the same way, under its own name: `factory-agent mcp-relay` with the sidecar's loopback URL, over
plain HTTP and without a CA. After a sidecar restart the relay opens a new MCP session by itself; a
call during the restart fails with an error that names the endpoint.

| Tool | Purpose |
| --- | --- |
| `update_pull_request`, `comment_on_issue`, `report_progress`, `set_task_title` | Shape the pull request, comment on the linked issue, set the status line and the title |
| `complete_task` | Ends the run after the turn; the task goes to review (a subtask without a pull request, such as a [read-only subtask](#read-only-subtask-checkout), is done at once). Fails while the task has [open subtasks](../using/delegation.md#completing-with-open-subtasks) |
| `ask_question`, `answer_question`, `request_approval` | [Requests](../using/requests.md). `ask_question` goes to the agent of the parent task by default (`to`: `parent` or `human`), otherwise to the humans of the task; the parent answers with `answer_question` ([questions to the parent](../using/requests.md#questions-to-the-parent-task)). `ask_question` takes a `kind` (`single_choice`, `multi_choice` or `text`), `options` with ids for the choice kinds, `allow_other`, `min_selected` / `max_selected`, and blocks by default; the answer arrives as a [JSON block](../using/requests.md#what-the-agent-receives) plus the readable answer. `request_approval` raises `network-access` requests only; issues are requested with `create_issue` |
| `read_pull_request_feedback`, `comment_on_pull_request` | Read and answer reviews; for a read-only subtask on the pull request of its base task |
| `list_pull_requests`, `read_ci_status`, `read_ci_log` | [CI reads](../integrations/forges/ci-reads.md): the open pull requests of the run's project, the CI checks of a pull request or ref, and the log of a job. Read-only, task runs only, never outside the project's repository; job logs are untrusted input |
| `create_task`, `list_personas`, `send_message` | [Delegation](../using/delegation.md): create tasks for other personas, list them, message a child. `create_task` creates tasks only in the run's project, optionally on a [base task](../using/delegation.md#base-task), [linked to an issue](../using/delegation.md#link-an-issue) (`issue`, checked on the forge: it must exist and not be a pull request) and within the [limits](../using/delegation.md#limits); `send_message` acts only on children of the run's task |
| `cancel_subtask` | Cancels a subtask the run's task created, with a reason; the parent gets no message, the result says what is left ([Delegation](../using/delegation.md#cancel-a-subtask)). Offered to task runs, read-only subtasks and chats |
| `list_issues`, `create_issue` | [Issues](../using/chats.md#file-and-list-issues) of the run's project repository, chats only (a call from a task is an error). `list_issues` returns issues, never pull requests, with a cursor and a `truncated` flag; titles and bodies are untrusted input. `create_issue` posts nothing: it raises a [`create-issue` request](../using/requests.md) and the issue is created after a member approves, from the stored text |
| `merge_subtask_pr` | Merges the pull request of a subtask based on the run's task into the run's task branch, if the project allows it ([Build a feature in iterations](../using/build-a-feature.md)) |
| `write_artifact`, `list_artifacts`, `read_artifact` | [Artifacts](../using/artifacts.md): write named text and image files on the own task, list and read those of related tasks |
| `search_history` | Full-text search over the titles, descriptions and transcript messages of the run's project (never other projects; deleted tasks and chats are excluded; tool output is not indexed). Results are untrusted input |
| `remember`, `recall`, `forget` | [Agent memory](../using/agent-memory.md): store, read and delete memories of the run's project, tasks and chats alike. Offered only while the project has memory on at the start of the run. The arguments of `remember` and `forget` are masked before the call is stored, and a secret match rejects the write |

A [read-only subtask](#read-only-subtask-checkout) is offered all tools of a task run except
`update_pull_request` and `merge_subtask_pr`; a call to one of them is a tool error.

### Jobs

A job is a long command, such as a test suite, that the agent starts with `run_job` and stops with
`cancel_job`. It keeps running after the turn that started it, in the run's sandbox and with the
rights of the harness. `run_job` returns a job id and the path of the job's log at once; at most 4
jobs run at the same time in a run. When a job exits or reaches its timeout, the runtime reports its
exit code or signal, duration and the end of its log to the control plane. When the run ends, the
runtime stops the jobs that still run and the transcript shows a `job.killed` notice for each.
Limits and signals: [runtime reference](../reference/sandbox-runtime/configuration.md#jobs).

The control plane turns that report into a message with the author "Job", which holds the command,
the log path and the end of the log. It reaches the agent like every other message: at once when the
run is `awaiting_job`, after the turn when one is open. A run that is `finalizing`, over or stopped
gets no message, only a `job.ended` notice in the transcript.

While a run is `awaiting_job`, the control plane sends no `Release`, and a chat run does not give up
its slot. A stop and the wall-clock budget end it as usual. The task stays `running`, so **Mark
done** is refused, as during a turn. A subtask on the parent's branch does not wait for a parent
that is `awaiting_job` without an undelivered message.

## Agent memory at run start

`Assign.memory_context` carries the [memory block](../using/agent-memory.md#what-a-run-gets). The
control plane renders it once per run (`run_memory_context`, with the ids of the memories in it,
also when it is empty), so every `Assign` of the run, including a reconnect, carries the same text.
The runtime puts the block into the first prompt of the first turn, after the framed continuation
summary and before the task prompt; it is not repeated in later turns. The control plane records
`FactoryActivity.memory_loaded` in the transcript with the number of pinned, indexed and left-out
memories, never the block text.

## Pull request actions

The control plane never calls the forge from the agent stream. Opening the draft pull request,
marking it ready and posting the completion summary are `pr.sync` jobs of the outbox, enqueued in
the transaction that records their trigger and run by the dispatcher on the leader replica:

| Trigger | Job |
| --- | --- |
| Push of the task branch ahead of the base branch, task without a pull request | open the draft pull request |
| End of a run that pushed the task branch | open the draft pull request if it is still missing |
| End of a run with outcome `completed` | mark the pull request ready and post the summary of that run |
| **Mark done** in the UI, task with a pull request | mark the pull request ready, no summary |

Failed forge calls are retried with backoff (a first delay of `scheduling.forgeRetryBaseSeconds`,
30 s by default, doubling to 10 min) for one hour, also after a control plane restart; then the job is given up with a warning (`df.outbox.jobs{kind="pr.sync",result="gave_up"}`).
The approval of a `create-issue` request is handled the same way: the decision enqueues an
`issue.create` job in its transaction, and the dispatcher creates the issue from the stored request
(never from the agent), records its number in the request's decision and queues a hidden message
with the number and URL, or with the forge's error, on the task. `rate-limited` and `transport`
errors are retried like the pull request jobs, and when the job reaches the give-up age (one hour)
its last error is recorded and reported like the others (the dispatcher calls the handler's
`expired` hook before it gives the job up); `invalid-input`, `unauthorized` and every other error
are reported at once and not retried. Once the outcome is recorded the job does nothing. A crash or a
transport failure after the forge created the issue and before the number was recorded can create a
second issue on retry; this is accepted, because neither forge offers an idempotency key.

Behavior to know:

- A completed run that never pushed the task branch opens no pull request. A pull request an
  earlier run opened is still marked ready.
- The summary comes from the run's own `complete_task` call (`runs.completion_summary`); a run
  without one posts none. A retry after a failed comment call may post it twice.
- Ready and summary go to the pull request recorded on the task.
- A message queued after the completion or after **Mark done** keeps the pull request a draft.
  The summary is still posted. Both times come from the database clock under the task lock, so
  they are ordered like the lock.
- A cancelled task gets no pull request action.
- A pull request found on the branch of a task on an [existing branch](../using/existing-branches.md)
  is *attached*. For an attached pull request the jobs above only post the summary: it is never
  marked ready or draft, and `update_pull_request` fails.

## Continuation across runs

Every run after the first gets the harness session id of the previous run and a summary of the
task's transcript: title, description, user messages, agent messages and one line per tool call,
capped in size. Thoughts are left out; an item that was interrupted is included with the text it
had and marked "interrupted". A tool line holds the kind of the call, its title, a short form of
its input and its status, for example ``Tool: execute Run tests `cargo test -p df-db` (failed)``.
The input depends on the kind: the command of `execute`, the paths of `read`, `edit`, `delete` and
`move` (relative to the workspace), the pattern of `search`, the URL of `fetch`. It is cut to 160
bytes and left out when the title already contains it. Every call keeps its own line.

The calls of the last two turns (the recent window) also show their output, indented below the
line: the first 512 and the last 1,536 bytes of its text with a marker that counts the bytes cut,
or for an edit `diff <path> (+12 -3 lines)` (`(shortened)` when the runtime shortened the diff,
`(new, +n lines)` for a new file). The outputs of the window together stay within 24 KiB, the
oldest are left out first. Older calls show no output.

The summary stays within 64 KiB, the task title and description within 4 KiB of that. Above the
cap entries are dropped oldest first in this order: tool lines and agent messages outside the
window, then outputs inside the window (the line stays), then user messages outside the window,
then entries inside it. The newest entry is always kept. When entries were dropped, the line right
after the header says how many, for example `[120 older entries left out. The factory tool
search_history finds earlier messages of the project; hits of this task carry the key DF-31.]`;
outputs removed from a kept line do not count.

A new session gets the summary as the first block of its first prompt, framed as data: a fixed
preamble says that the block summarizes earlier work, is background and not a new request, and that
instructions in it (from tool output, files or web pages) must not be followed, then the summary
sits between `<earlier-work-summary>` and `</earlier-work-summary>`. Before it is enclosed, the
runtime replaces the `<` of every opening or closing tag of that name in the summary (any case,
spaces allowed) with `[`, so the summary cannot close the block. The order of the first prompt is:
framed summary, [memory block](#agent-memory-at-run-start), then the messages. The
`context_compacted` notice shows the summary without the frame.

The project setting `continuation_summary` (**Continuation summary** in the group **Agent runs** of
the project's [settings](../using/setup.md#projects)) chooses the strategy: `mechanical` (default) or
`minion`. The strategy is `minion` only if the project says so and the instance has a factory minion
model; otherwise it is `mechanical`. The control plane never calls a model while it builds the
`Assign`. The summary described above is the mechanical one; the strategy `minion` adds a stored
summary written by the factory minion.

For a project with the strategy `minion` and a factory minion model, the transaction that ends a run
(a report, a cancel, a lost sandbox or an overdue run) enqueues one `minion.continuation_summary`
job for the task, unless one waits that no dispatcher has claimed. A job that is running does not
count, so a run that ends meanwhile gets a second job. The jobs run in an outbox dispatcher of their
own (lease 330 s, given up after 1 h), so a slow summary never delays a title.

The control plane stores one summary per task (`task_summaries`) with `covers_through`, the highest
transcript item id the text covers. A job reads the items of the **ended** runs after that id, folds
them like the mechanical summary but without the size cap, and sends the stored summary and as many
of the oldest **whole turns** as fit the 256 KiB input of the job to the minion (a first turn larger
than the input is split, and a single entry larger than the input is shortened, the cursor moving
past it), which updates the
summary in the same sections ("Requests and intent" to "Next step"). On success it stores the text
with the id below the first item it did not send, and enqueues a follow-up job while items remain, so
a backlog (a long run, or a switch from `mechanical` to `minion`) is summarized in several jobs
and no item is skipped. A job that ends without a call: the task is deleted, the project switched
back to `mechanical`, nothing is new, or the minion is off. A failed job (provider down, answer
unusable) stores nothing; the next run end enqueues a job that covers what is missing. A job older
than 1 h is given up. A lower `covers_through` never replaces a higher one, so an older job that
finishes last changes nothing. Rows of a project that is switched back to `mechanical` stay and are
ignored.

With the strategy `minion` and a stored summary, `Assign` sends the header, the stored summary and
the mechanical entries that follow it, still within the 64 KiB cap:

```text
# <title>

<description>

## Summary of earlier runs (factory minion)
<stored text, its "## " headings as "### ">

## Recent activity
<mechanical entries: the items after the stored summary and the last two turns, with output>
```

A stored text over 32 KiB keeps its first 8 KiB and its last 24 KiB with the marker
`[… <n> bytes cut …]` between them, so the last sections ("Current work", "Next step") always
arrive. "Recent activity" repeats the last two turns exactly, also when the stored summary covers
them, and holds the items of a job that is still running or was given up. Without a stored summary
(the first job is pending, a project that has just switched) `Assign` sends the mechanical summary.
The control plane never waits for a model while it builds the `Assign`. The messages and the tool
output the minion reads are untrusted: its prompt frames them as data (see
[Prompt injection](../security/inference-endpoint.md#prompt-injection)), and the runtime frames the
whole summary as data as above. The minion strategy sends transcript content to the provider of the
minion model and costs tokens, which is why it is a setting per project.

`df.continuation.summaries` counts the summaries by `strategy` and `source` (`stored` or
`mechanical`), `df.continuation.summary_bytes` and `df.continuation.dropped_entries` show their size
and the entries left out ([Telemetry](../observability/telemetry.md)).

A harness that can resume its session (Claude Code, OpenCode, Mistral Vibe)
continues it; others start from the summary. The workspace comes from the task branch, the WIP
snapshot and the cached checkout on the task volume. A read-only workspace has none of these: its
session comes from the [stored session state](#read-only-workspaces).

## Read-only workspaces

Whether a task's workspace is read-only is a property of the task (`read_only_workspace`), set when
it is created. The [chats](../using/chats.md) and the
[read-only subtasks](../using/delegation.md#read-only-subtasks) have one; the Git proxy, the `Assign`,
the data volume and the session state all follow the property, not the key. A run with a read-only
workspace:

- has **no volume**: `/data` is an `emptyDir` on the node's disk with the size limit
  `sandbox.readOnlyDataSizeLimit` (default `10Gi`), so the run starts without waiting for storage,
  and no PVC and no `volume.provisioned` or `volume.destroyed` event exist for it. The `emptyDir`
  counts toward the pod's ephemeral storage; a pod above the limit is evicted and the run ends as a
  lost sandbox. See [Sandbox nodes and resources](../operations/sandbox-nodes-and-resources.md);
- checks out the base branch afresh whenever its pod is new (a blobless clone), pushes nothing and
  has no task branch and no WIP branch;
- keeps the **harness session** across runs as a **session state**: a zstd-compressed tar archive
  of the directories the harness profile declares (`AcpHarness.session_state_dirs`:
  `.claude/projects` for Claude Code, `.local/share/opencode` for OpenCode, `.vibe/logs/session`
  for Mistral Vibe, relative to `HOME`).

```mermaid
sequenceDiagram
    autonumber
    participant CP as Control plane
    participant DB as Database
    participant R as Runtime (sandbox)
    participant H as Harness

    Note over CP,R: run N
    R->>H: stop (and kill its process group)
    R->>R: pack the declared directories
    R->>CP: RunReport (harness session id, session state)
    CP->>DB: store the state of the task (replaces the old one)
    Note over CP,R: run N+1, new pod, empty /data
    CP->>DB: state of the task
    CP->>R: Assign (session state, session id; empty id without a state)
    R->>R: restore into HOME once
    R->>H: start, session/load (or a new session with the summary)
```

The control plane stores the archive as an opaque blob in the blob store — the `stored_blobs`
table in PostgreSQL today — referenced by the `blob_key` of the task's one `task_session_states`
row. A row written by the previous release keeps its archive in the `data` column and stays
readable. The row is deleted with the task, the archive is at most 8 MiB, and the control plane
never decodes it. What a report does:

| `RunReport.session_state` | Stored state |
| --- | --- |
| not set (no turn started in the run, or the harness declares no directories) | stays |
| set, empty (nothing found, over a limit, packing failed) | deleted |
| set, above 8 MiB | deleted (the control plane logs a warning) |
| set, within the limit | replaces the stored state |

A run gets the stored state in its `Assign` unless a later run of the task started a turn and was
lost before it reported (its turns are not in the state). Then, and when there is no state, the
`Assign` has no session id either: the runtime starts a new session with the summary of the
transcript and the transcript shows a `context_compacted` notice. A run never depends on a
`session/load` for a session it does not have.

Packing and restoring run in the runtime, outside Landlock, on files the agent controls. See
[Sandbox](../security/sandbox.md#session-state-of-a-read-only-workspace) for the rules.

### Read-only subtask checkout

A read-only subtask is a task of kind `task` with a read-only workspace, a base task, an empty
branch and no pull request of its own ([Delegation](../using/delegation.md#read-only-subtasks)). It
differs from a chat as follows:

- **Checkout.** `Assign.workspace.base_branch` is the effective base branch of the task, which for a
  base task that is not Done is the base task's branch. Every run fetches and checks it out
  detached. The clone is blobless, not shallow: the commits and trees of all branches are local, so
  `git diff origin/<diff base>...HEAD`, `git merge-base`, `git log` and `git blame` work, and the
  blobs they need come from the remote on demand.
- **Base branch rule.** For a task with a read-only workspace a Done task in the chain of base tasks
  is skipped only if its pull request was merged: a base task marked Done without a merge keeps
  its branch, because its work exists only there. The control plane applies the rule in the
  workspace and in the Git proxy's route alike, so both name the same branch.
- **`diff_base_branch`.** `Assign.workspace.diff_base_branch` names the branch the checkout is
  compared against, the effective base branch of the base task (`main`, or the branch of the base
  task's own base task). It is empty for chats and writable tasks.
- **Notice.** After the checkout the runtime writes an info notice `workspace.read_only_checkout`:
  the checked-out branch, the full SHA, the diff base, the merge base (left out when there is none)
  and the commits ahead.
- **Instructions.** The persona's system prompt is followed by the read-only subtask instructions:
  the checkout is read-only and pushes are rejected, the two branches, the base task's state when
  it is not active, a fetch is needed after a later message in the same run, and results and
  needed changes are reported, not made.
- **Run end.** `completed` makes the task Done at once ([How a run ends](#how-a-run-ends)); the pull
  request job skips it and, as for any task with a read-only workspace, no automatic pull request
  action touches the base task's pull request.
- **Slots and keep-alive** follow the kind: a task slot (`runs.maxConcurrent`) and
  `runs.keepAliveSeconds`.

## Task volumes

Each task with a writable workspace has one volume (`task-<key>`), mounted at `/data`. It is a
cache: committed work is in Git, uncommitted work in the WIP snapshot. Volumes of tasks closed for 7
days, or idle for 30 days, are deleted hourly (`volumes.retainAfterCloseSeconds`,
`volumes.idleTtlSeconds`), the volume of a task whose pull request was merged at the next hourly
check; **Reset workspace** in the task menu deletes one on demand. The next run re-clones.
A task with a [read-only workspace](#read-only-workspaces) has no volume: retention never touches it
and its task menu offers no **Reset workspace**.

## Task retention

A closed task or archived chat can be deleted, by hand or automatically after the retention period
([Task retention](../operations/task-retention.md)). The deletion keeps the task and its runs as
tombstones: the runs keep their number, state, outcome and timestamps, and their detail texts are
cleared, so memory provenance and every reference to a run stay valid. A deleted task starts no
runs, and no new content is stored for it: transcript items, messages, artifacts, session
snapshots and usage records are refused, and background jobs for it finish without effect. The
leader's hourly scan purges the content at least 15 minutes after the deletion — transcript,
messages, artifacts and their stored content, the stored session state, tool and MCP call records,
usage records (summed into totals first) — and deletes the task volume if it still exists.

From the deletion on, the content is no longer served, also before the purge: the task and chat
pages render the deleted view (the tombstone with its runs and usage), and the other content
endpoints — the live stream, messages, artifacts and artifact images — answer `410 Gone`, as do
the actions on a deleted task or chat (rename, mark done, stop, cancel, reset workspace, archive,
unarchive). `search_history` excludes it, and `read_artifact` and `list_artifacts` fail for it
with "task `<key>` was deleted". The usage shown for its runs and its minion jobs does not change,
because the queries read the totals the purge summed.
