# Proposal

## Why

In the "home repo" pattern a central project links to sub-projects (code, Kubernetes manifests, docs, website). An agent in the home project plans work that belongs in those repositories, but today `create_task` can only create tasks in the agent's own project (ADR-0043). This change lets the agent hand that work to a linked project. In this first iteration a board member approves every such delegation; the full permission model (DF-29, ADR-0011 modes deny / requires approval / allow) will later let operators change only that decision, not the tool.

This change builds on the sibling change `project-links-read-only-repos`, which adds project links with a `read` flag. It is implemented after that change is merged and uses its link table and link editor. The fit check is the artifact `DF-3-CHAT/home-repo-assessment.md`.

## What Changes

- **Delegate flag on project links**: the project link of `project-links-read-only-repos` gets a second flag, `delegate`. A board member sets it in the existing link editor on the project page. A link with neither flag is removed. Only direct links count: a project's links are never followed to the links of the linked project.
- **`create_task` argument `project`** (optional project key). Omitted or equal to the run's project: unchanged behavior. Another project: it must be a `delegate` link of the run's project, otherwise an error result and nothing is stored. Then `create_task` creates no task: it raises a non-blocking approval request of the new type `create-task` and returns the request id. `base_task`, `branch`, `depends_on` and `read_only` (from `read-only-subtasks`) are refused with `project`; `issue` is checked against the target project's repository.
- **Approval type `create-task`**: fixed payload (target project, persona handle, title, prompt, optional issue number of the target project). One scope, this request only. The request card shows the target project, the persona, the title and the full prompt (Preview and Markdown tabs, as for `create-issue`). On approval the control plane creates the task in the target project in the decision's transaction, after checking again that the link still has `delegate`, the persona exists and the depth limit holds. The decision message names the new task's key. The generic `request_approval` refuses type `create-task`.
- **Delegated task** (new glossary term): the created task has the requesting task as parent and its agent as creator, starts on the target project's base branch, gets its own PR there and follows the target project's settings (image, credential, hidden paths, `subtask_merge` for its own subtasks). Because it has the home task as parent:
  - the parent is woken when it ends (no change: wake-ups go by task, not project);
  - `send_message` reaches it (the project filter of the child lookup is dropped);
  - its questions escalate to the parent (no change);
  - artifacts are readable both ways as ancestor and descendant (no change in the code, which has no project filter; the spec and ADR-0044 say so now).
- **Not a subtask**: a delegated task does not count as an open subtask of its parent, so it never blocks the parent's `complete_task` and does not count against `tasks.maxOpenSubtasks`. `merge_subtask_pr` refuses it. It still counts for `tasks.maxDepth`, across projects.
- **Pending `create-task` request on Completion**: stays pending; it is closed when the requesting task is Done, failed or cancelled, as other requests (recommended default, question to the board member pending, see design D6).
- **Cancelling**: cancelling the home task does not cancel its delegated tasks; cancelling stops at the project boundary (recommended default, question to the board member pending, see design D7).
- **Instructions**: the instructions of a run list the delegate links of the run's project (key, name), so the agent knows where it may delegate.
- **Task UI**: a delegated task is a top-level task in its own project's list. Under its parent it is listed with its project name and a "Delegated" marker. The task details of a delegated task show the parent with its project.
- **Domain model**: ADR-0043 and ADR-0044 amended; glossary terms "Project link" and "Delegated task" added, "Subtask", "Top-level task" and "Delegation" sharpened (done in this proposal).
- **Migration**: forward only, one column on the link table.
- **Docs**: delegation how-to, factory tools reference, project settings page, request inbox.

Out of scope:
- **Choosing deny / requires approval / allow per link or persona** for `create-task`: DF-29 ("Full permission model"). Only the decision step changes then; the tool and the request type stay.
- **Agents deciding `create-task` requests** (for example a CEO persona): DF-44.
- **Editing the prompt before approval**: backlog (proposed at archive).
- **Transitive delegation** (a sub-project agent delegating through the home project's links): rejected; links are trust decisions per pair of projects.
- **Cross-project `base_task`, `branch` and `depends_on`**: rejected for v1; a task in another repository has no use for a branch of this one. Revisit with the backlog item for the pattern (DF-168) if a real case appears.
- **Merging a delegated task's PR by the home agent**: rejected; the sub-project's humans or its own flow merge it.
- **Project overrides of the delegation limits**: DF-135.

Tech debt (`cargo xtask tech-debt for --change`):
- TD-71 (request outcome and decider text built in four places, `crates/df-db/src/requests.rs`): out of scope. This change adds one sentence for `create-task` to `decision_message` and uses the generic outcome on the card; it adds no fifth place that builds the decider text.
- TD-84 (`request_approval` copies the raise logic of `ask_question`, `crates/df-agent-channel/src/tools.rs`): out of scope. This change adds one type refusal next to the existing `create-issue` refusal.
- TD-85 (decision path repeats the approval sequence, `crates/df-db/src/requests.rs`): out of scope. The new type plugs into `ApprovalType::lock` and `apply`; the sequence of `decide` is unchanged. Task 2.4 checks first that `apply` can record the new key on the request without touching `record_decision`; if it can't, fixing TD-85 moves into this change.
- TD-116 (`tasks.rs` and `task_events.rs` depend on each other): out of scope. This change edits predicates in the cancel cascade and the request close on Completion and adds no new call between the two modules.

## Capabilities

### New Capabilities
- `project-delegation`: project links with the `delegate` flag, the `create-task` approval type and what makes a delegated task different from a subtask.

### Modified Capabilities
- `factory-tools`: `send_message` reaches delegated tasks, `merge_subtask_pr` refuses them, `create_task` may raise `create-task` requests (MODIFIED "send_message", "merge_subtask_pr", "Tools acting beyond the run's task"). The `project` argument itself and the `request_approval` refusal are specified in `project-delegation`.
- `task-tree`: open subtasks, delegation limits and cancelling exclude delegated tasks (MODIFIED "Open subtasks", "Delegation limits", "Cancelling a subtree").
- `task-delegation`: messages from a parent reach its delegated tasks (MODIFIED "Messages from a parent to its children"); wake-ups and questions across projects; "Delegated task with a linked issue" renamed to "Agent-created task with a linked issue" (the term now means a task in a linked project).
- `task-artifacts`: related tasks across projects (MODIFIED "Related tasks").
- `agent-requests`: requests closed on Completion except `create-task` (MODIFIED "Requests closed with their task").- `run-orchestration`: delegate links in the run's instructions.
- `task-ui`: delegated tasks in the task list and task details (MODIFIED "Top-level tasks in the task list").
- `configuration-management`: the delegate flag in the project link editor.

## Impact

- Code: `df-db` (link table column, `create_task` approval type next to `create_issue.rs`, `open_subtasks`, `check_limits`, `child_task_id`, cancel cascade, `task_views` top-level filter), `df-agent-channel` (`tools/delegation.rs`, `assign.rs` instructions, `request_approval` refusal), `df-web` (request card, link editor, task tree rows and details), `contract/mcp/factory-tools.v2.json` (`create_task` schema and description).
- Domain model: glossary terms "Project link" and "Delegated task" added; "Subtask", "Top-level task" and "Delegation" changed. ADR-0043 amended (tasks stay in their project, except delegated tasks), ADR-0044 amended (related tasks across a delegation). No new ADR.
- Order: after `project-links-read-only-repos` (link table) and coordinated with `read-only-subtasks` (both add `create_task` arguments).
