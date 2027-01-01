# Proposal

## Why

**Jobs:** an agent can't run a dev server in the background. `run_job` makes the run wait for every job, so a server that never exits keeps the run open until its wall-clock budget ends.

**Completion:** an agent often calls `complete_task` while messages wait for it. The run then ends as completed, the pull request is marked ready and the parent and dependents are told, and right after that a new run starts for the messages.

## What Changes

- **`run_job` gets the optional parameter `fire_and_forget`** (default `false`). Such a job runs until it exits or the run ends:
  - The run does not wait for it. The normal keep-alive window applies after a turn.
  - The agent never gets a message about it, also when it exits by itself.
  - Its stop at run end writes no `job.killed` notice.
  - The limit of 4 jobs, `timeout_seconds`, `cancel_job` and the log work as for every job.
- **`complete_task` fails while a message of the task is undelivered**, whoever wrote it, and changes nothing. The error tells the agent to end its turn, read the messages and call it again. The messages start the next turn of the same run.
- **Agents are told about both:** the tool descriptions, the base skill and the playbook.

Peter Kurfer asked for both on 2027-01-01 and confirmed the rules above on the same day.

## Out of Scope

- **No message to the caller of `merge_subtask_pr`:** the merge queues a message that the subtask is done, so an agent that merges its last subtask needs one more turn before it can complete (design D5). Backlog (proposed at archive).
- **Messages that arrive after a successful `complete_task`:** rejected. They start a new run, as today (design D4).
- **`complete_task` fails while a normal job runs:** rejected. The job is stopped, as today.
- **Jobs that outlive the run:** rejected (ADR-0078).

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `jobs`: fire-and-forget jobs, which the run does not wait for and which end without a message or notice.
- `factory-tools`: `complete_task` fails while messages are undelivered.
- `run-orchestration`: the scenario of a run that completes with an undelivered message now needs a message that arrives after the call.

`task-tree` "Completion blocked by open subtasks" applies as it is.

## Impact

- **Code:** `contract/mcp/factory-tools.v2.json`, `crates/factory-agent/src/jobs.rs`, `crates/df-agent-channel/src/tools.rs`, `crates/fake-acp-agent/scripts/task-tree.yaml`.
- **No** migration, protocol change, new SQL query, configuration key or new dependency. In `contract/proto/darkfactory/agent/v1/agent.proto` only comments change.
- **Domain model:** glossary term **Job** changed. ADR-0078 amended. No new ADR: the change adds an exception to its decision.
- **Docs:** `docs/content/architecture/agent-runs.md`, `docs/content/using/delegation.md`, `docs/content/using/chats.md`, `docs/content/using/build-a-feature.md`; `crates/factory-agent/docs/configuration.md`; `design/agent-run.md`, `contract/README.md`, `docs/demo.md`; `product/agent-playbook.md` and its runtime form `crates/df-core/skills/dark-factory-basics/SKILL.md`.
- **Tech debt** (`cargo xtask tech-debt for --change openspec/changes/fire-and-forget-jobs-and-completion-guard`, run on 2027-01-01). All three entries stay, out of scope:
  - TD-159 (the job tool names are copied across crates, `crates/factory-agent/src/jobs.rs` and `crates/df-agent-channel/src/tools.rs`): this change adds no tool name, reason or tail limit.
  - TD-7 (behaviors without a test, `crates/factory-agent/src/tests/`): none of them belongs to jobs or completion.
  - TD-68 (keep-alive tests wait on real deadlines, `crates/df-agent-channel/src/session/tests.rs` and `crates/factory-agent/src/tests/runner_idle.rs`): the new tests send `Release` and the turn events themselves and wait for no deadline.

### Relation to other changes

No open change modifies the same requirements. `cancel-subtask-tool` (built, not archived) changed the error of `complete_task` about open subtasks; this change leaves that error alone.
