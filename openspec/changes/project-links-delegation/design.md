# Design

## Context

See `proposal.md` for the motivation. The fit check (artifact `DF-3-CHAT/home-repo-assessment.md`) and a read of `main` @ `d0588a72` give this state:

- `create_task` (`crates/df-agent-channel/src/tools/delegation.rs`, `create_task`) reads its arguments from the JSON value and fixes `NewTask.project_id` to `rc.project.id`. It calls `df_db::create_task_on` → `create_task_on_tx` (`crates/df-db/src/tasks.rs`), which allocates the key under the new task's project row lock, resolves `base_task` and `depends_on` in that project and checks `tree::check_limits` (`crates/df-db/src/tasks/tree.rs`).
- Approval types implement `ApprovalType` (`crates/df-db/src/requests.rs`) and are registered in `ApprovalTypes::builtin()`. `create_issue.rs` is the template: payload validated and fingerprinted at raise time, one scope (`Scope::Task`), `apply` runs inside the decision transaction. The database has no list of type names (`agent_requests.approval_type` is free text), so a new type needs no migration.
- Project-scoped lookups by parent: `child_task_id` (`tasks.rs`, used by `send_message`) and `subtask_to_merge` (`tasks/tree.rs`, used by `merge_subtask_pr`) filter on the caller's project. `open_subtasks` (`tasks/tree.rs`), `readable_task` (`crates/df-db/src/artifacts.rs`), the child-ended wake-up (`crates/df-db/src/task_events.rs`) and the subtask lists of `crates/df-db/src/task_views.rs` go by `parent_id` only.
- The top-level filter of `list_task_items` (`task_views.rs`) is `t.parent_id IS NULL OR tp.kind = 'chat'`: a delegated task would vanish from its own project's list.
- Task keys are unique across the instance (`tasks.key UNIQUE`), so a lookup by key and parent needs no project.
- No `project_links` table exists on `main`; the sibling change `project-links-read-only-repos` adds it.

## Goals / Non-Goals

**Goals:**
- One tool path for delegation whose only policy point is "what happens to a `create-task` request", so DF-29 can later replace approval by allow or deny.
- A delegated task reuses the task machinery unchanged wherever the relation is "parent" (wake-ups, messages, questions, artifacts), and is excluded wherever the relation means "part of the parent's branch" (open subtasks, merge, cancel cascade).

**Non-Goals:**
- Policy modes per link or persona (deny / requires approval / allow): DF-29.
- Agents deciding approvals: DF-44.
- Editing the payload before approving: backlog (proposed at archive).
- Cross-project `base_task`, `branch`, `depends_on`: rejected for v1.
- Delegation limits per project: DF-135.

## Decisions

### D1. A delegated task is "a child in another project", not a new column

Whether a child is a delegated task follows from `child.project_id <> parent.project_id`. No `kind` value and no flag.
- Every place that needs the distinction can join the parent row it already reads.
- Nothing can drift: a task can't be "delegated" in the same project or "subtask" across projects.
- Alternative: a `delegated` boolean on `tasks`. Rejected: it duplicates a fact the rows already hold.

### D2. Link schema: one column on the sibling's link table

`project-links-read-only-repos` adds the link table (working shape from the fit check: one row per (project, linked project) with a `read` flag). This change adds `delegate BOOLEAN NOT NULL DEFAULT false` and replaces a "`read` must be true" check, if the sibling has one, by `CHECK (read OR delegate)`. The editor removes a row when both flags are cleared.
- The exact table and column names are the sibling's; task 1.1 aligns this change with them once it is merged.
- A lookup `delegate_link(tx, from_project, to_key) -> Option<ProjectId>` lives in the sibling's `df-db` module for links.

### D3. `create_task` with `project`: one handler, two outcomes

`create_task` parses all arguments first. If `project` is absent or names the run's own project, it continues as today. Otherwise:
1. refuse `base_task`, `branch`, `depends_on`, `read_only` (if `read-only-subtasks` is merged first) with an error naming the argument;
2. resolve the link with `delegate_link`; a missing project and a missing link give the same error, so project keys can't be probed;
3. check the persona by handle and `issue` with `forge.get_issue(target_project, n)`, outside any transaction, as `linked_issue` does today;
4. check `tasks.maxDepth` for the run's task (D5) for early feedback;
5. `raise_approval(…, CREATE_TASK, payload, "")` with `blocking: false`, as `create_issue` does (`crates/df-agent-channel/src/tools/issues.rs`).

The result is text plus `{request_id, state: "pending"}`. The text tells the agent that it may end its turn or call `complete_task`; the decision arrives as a message.
- Alternative: a separate tool `delegate_task`. Rejected: the agent already knows `create_task`, and DF-29 will turn the same call into a direct creation for "allow" links. One tool keeps that switch invisible to agents.
- The `call_id` exactly-once machinery of factory tools already makes a retried call return the stored result, so a retry raises no second request.

### D4. Approval type `create-task` (`crates/df-db/src/create_task_request.rs`)

Modeled on `create_issue.rs`:
- Payload `{project_id, project_key, persona_handle, title, prompt, issue_number?}`. `validate` sanitizes the title as `create_task` does and rejects an empty prompt; `fingerprint` is a SHA-256 of the canonical payload, so identical pending requests merge. `scopes() = &[Scope::Task]`.
- `apply` runs in the decision transaction: re-check `delegate_link`, resolve the persona, then `create_task_on_tx` with `project_id` = target, `parent_id` = requesting task, `created_by` = the requesting task's agent principal, `issue_number` from the payload, `TaskPlacement { limits: Some(depth only), .. }`. Any failure returns a `RequestError` that the UI shows, and the decision is not stored (existing rule).
- The issue is not re-checked at approval: `apply` must not call the forge. An issue deleted in between gives a task with a dangling issue link, as a board member's typed issue number can today.
- The new key is stored in the request's decision JSON (`{task_key}`), as `create_issue` stores `{issue_number, issue_url}`, and `decision_message` appends "Created <key>." for this type. Whether `record_decision` keeps a value `apply` wrote into the decision JSON is unverified; task 2.4 checks it first (TD-85 in the proposal). `describe` is `Create task "<title>" in <PROJECT>`.
- `request_approval` refuses the type next to the existing `create-issue` refusal (`crates/df-agent-channel/src/tools.rs`).

Lock order: `apply` runs after `lock_request` (task lock of the requester); `create_task_on_tx` then takes the target project's row lock. Today a task creation takes the project lock without holding a task lock first; `lock()` of the type takes the target project's row lock before the task lock, keeping the order "project, then task" (task 2.3 checks it against the other `lock()` implementations).

### D5. Limits: depth across projects, no open-subtask count

`check_limits` counts ancestors by `parent_id`, which already crosses projects, so `tasks.maxDepth` holds for chains through delegated tasks without change. `open_subtasks` gets `AND t.project_id = parent.project_id`, so delegated tasks neither block `complete_task` nor count against `tasks.maxOpenSubtasks`.
- Why no open-subtask count for delegations: every delegation is approved by a human, and pending requests are capped at 20 per task (`agent-requests`). Counting them would need the parent project's lock in a creation that holds the target project's lock (the fit check's lock concern), for no gain while a human gates each one.
- When DF-29 adds "allow" links, the count comes back as a check in the allow path; DF-29's design owns it.

### D6. Pending `create-task` requests survive Completion (question pending)

The close on Completion (`close_pending_for_task` and its helpers in `crates/df-db/src/requests.rs`, called from the task events) skips `approval_type = 'create-task'`; such requests close on Done (including a board member's "mark done"), failed and cancelled. Reason: "delegated tasks do not block the parent's `complete_task`" (board decision) would be hollow if completing drops the request. A board member's approval after Completion queues the decision message on the `in_review` home task, which wakes it once; that is the existing behavior of any message.
- Alternative: close it as all other requests; the tool text tells the agent to wait. Asked as a non-blocking question to the board member (2026-12-14); this design follows the recommended answer until it arrives.

### D7. Cancelling stops at the project boundary (question pending)

The recursive descendant walk of the cancel cascade adds `AND child.project_id = parent.project_id`. A delegated task is its own unit of approved work with its own PR, like a task created by a chat ("cancelling it doesn't cancel the tasks it created", ADR-0043). The parent link stays; a cancelled parent is final, so the delegated task's later end wakes nobody and its questions go to a human (existing rules).
- Alternative: cascade as for subtasks. Asked as a non-blocking question to the board member (2026-12-14); this design follows the recommended answer until it arrives.

### D8. Relaxed parent lookups

- `child_task_id` drops `project_id = $1`: `WHERE key = $1 AND parent_id = $2`. Keys are globally unique; the parent check is the guard.
- `subtask_to_merge` keeps its project filter. `merge_subtask_pr` checks first whether the key is a child in another project and returns a specific error ("WEB-7 is a delegated task; its PR is merged in WEB"), otherwise the existing "not a subtask" error.
- `readable_task` already ignores projects; only tests and the spec change.

### D9. Instructions list the delegate links

`assign.rs` builds the system prompt; the sibling adds a section on read-only repositories. This change adds, per delegate link, a line `<KEY> — <name>` and one sentence on `create_task` with `project`. Built from the links at `Assign` time; the tool checks links at call time, so a link added during a live run works at once and shows in the next run's instructions.

### D10. Task UI

- `list_task_items` top-level filter becomes `t.parent_id IS NULL OR tp.kind = 'chat' OR tp.project_id <> t.project_id`. The same predicate goes into the needs-you rollup's stop condition only if it walks by top-level; the walk by `parent_id` stays, so a home task shows needs-you for a waiting delegated task (accepted: the home agent may be waiting on it).
- Child rows already carry `project_name`. The row template adds a "Delegated" marker when the child's project differs from the parent's; the done/total chip counts it as a child (no SQL change).
- Task details: the parent block shows "Delegated from" and the parent's project name when the projects differ.

### D11. Glossary terms

The glossary defined "Subtask" as any task with a parent. A board member's decision gives "delegated task" a narrower meaning than the existing "Delegation" term (any agent-created child). Resolved: "Subtask" now means a child in the same project; "Delegation" covers both subtasks and delegated tasks; "Top-level task" includes delegated tasks in their own project. The spec requirement "Delegated task with a linked issue" (`task-delegation`) is renamed to "Agent-created task with a linked issue" so the term stays unambiguous.

## Risks / Trade-offs

- [The home agent's prompt runs in another project with that project's credential and hidden paths] → Every delegation is approved by a board member who sees the exact prompt (Preview and Markdown tabs). Hidden paths of the target apply in its own workspace (it is an ordinary task there).
- [Artifacts flow both ways between projects] → Only along the parent chain of an approved delegation (ADR-0044 amended); no other cross-project read.
- [A home task waiting for an approval before it knows the key] → The decision message names the new key; the agent can end its turn or complete.
- [Sibling change renames tables or flags] → Task 1.1 aligns names before any code is written; this design names only the `delegate` column as new.
- [Both this change and `read-only-subtasks` change `create_task`] → Whichever lands second rebases; `read_only` is in the list of arguments refused with `project` (task 3.2).
- [Cancelled home task leaves delegated tasks running without a live parent] → Their questions go to a human and their end wakes nobody (existing rules for final parents); the home task's page still lists them.

## Migration Plan

- One forward-only migration after the sibling's: `ALTER TABLE <links> ADD COLUMN delegate BOOLEAN NOT NULL DEFAULT false` and the check of D2. Existing links keep `delegate = false`, so nothing changes until a board member sets it.
- No new approval-type migration (free text column).
- Rollback: restore the database backup (`docs/content/operations/upgrades.md`); a binary without this change ignores the column, but pending `create-task` requests would be undecidable (unknown type), so deny them before a rollback.

## Open Questions

- D6 and D7 wait for the board member's answers. Either answer changes one predicate and its scenarios, not the approach or the task breakdown.
