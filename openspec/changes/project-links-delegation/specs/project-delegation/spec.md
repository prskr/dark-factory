# Spec Delta

## Purpose

Lets an agent hand work to another project of the instance that its own project links to with the delegate flag. Every delegation is an approval request; the approved task is a delegated task, which reports to the requesting task but lives, branches and is merged in its own project.

## ADDED Requirements

### Requirement: Delegate flag of a project link
A project link SHALL carry a `delegate` flag next to its `read` flag, default false. Agents of a project SHALL be able to request tasks only in projects that it links to directly with `delegate` set. Links of the linked project SHALL NOT be followed. A link SHALL be one-way.

#### Scenario: Direct link
- **WHEN** project `HOME` links to `WEB` with `delegate` set
- **THEN** agents of `HOME` may request tasks in `WEB`, and agents of `WEB` may not request tasks in `HOME` through that link

#### Scenario: No transitive delegation
- **WHEN** `HOME` links to `WEB` with `delegate` and `WEB` links to `OPS` with `delegate`, and `HOME` has no link to `OPS`
- **THEN** a `create_task` of a `HOME` agent with `project: "OPS"` is refused

#### Scenario: Read-only link
- **WHEN** `HOME` links to `DOCS` with only `read` set
- **THEN** a `create_task` of a `HOME` agent with `project: "DOCS"` is refused

### Requirement: create_task in a linked project raises a request
`create_task` with a `project` other than the run's project SHALL NOT create a task. If that project is a delegate link of the run's project, it SHALL raise a non-blocking approval request of type `create-task` on the run's task and return the request id; otherwise it SHALL return an error result naming the project and store nothing.

#### Scenario: Delegation requested
- **WHEN** the agent of `HOME-12` calls `create_task` with `project: "WEB"`, persona `linus`, title "Add pricing page" and a prompt, and `HOME` links to `WEB` with `delegate`
- **THEN** a pending `create-task` request of `HOME-12` exists with that payload, no task exists in `WEB` yet, and the result contains the request id

#### Scenario: Not a delegate link
- **WHEN** the agent of `HOME-12` calls `create_task` with `project: "OPS"` and `HOME` has no delegate link to `OPS`
- **THEN** the result has `is_error: true` naming `OPS` and nothing is stored

#### Scenario: Own project named
- **WHEN** the agent of `HOME-12` calls `create_task` with `project: "HOME"`
- **THEN** the task is created at once in `HOME` as without `project`

#### Scenario: Unknown project
- **WHEN** the agent passes `project: "NOPE"` and no such project exists
- **THEN** the result has `is_error: true` with the same text as for a project without a delegate link

#### Scenario: Retried delegation
- **WHEN** the runtime re-sends `create_task` with `project: "WEB"` and the same `call_id` after a reconnect
- **THEN** exactly one `create-task` request exists and both requests get the same request id

#### Scenario: Description names the delegation
- **WHEN** the tool descriptors are built
- **THEN** the `create_task` description says that `project` names a linked project, that nothing is created there before a board member approves, which arguments are refused with it, and that the delegated task does not block `complete_task`

### Requirement: Arguments of a delegation
With a `project` other than the run's, `create_task` SHALL refuse `base_task`, `branch`, `depends_on` and `read_only` with an error result naming the argument. It SHALL check `persona` as without `project`, and `issue` with `issues.get` on the target project's repository. Any failed check SHALL store nothing.

#### Scenario: Base task across projects
- **WHEN** the agent of `HOME-12` calls `create_task` with `project: "WEB"` and `base_task: "HOME-12"`
- **THEN** the result has `is_error: true` naming `base_task` and nothing is stored

#### Scenario: Issue of the target project
- **WHEN** the agent passes `project: "WEB"` and `issue: 42`, and #42 is an issue of the `WEB` repository
- **THEN** the request is raised with issue 42 in its payload

#### Scenario: Issue only in the home repository
- **WHEN** the agent passes `project: "WEB"` and `issue: 7`, and the `WEB` repository has no #7
- **THEN** the result has `is_error: true` saying the issue does not exist, and nothing is stored

#### Scenario: Unknown persona
- **WHEN** the agent passes `project: "WEB"` and persona `nobody`
- **THEN** the result has `is_error: true` naming the persona and nothing is stored

### Requirement: Approval type create-task
The closed list of approval types SHALL include `create-task`, with payload target project, persona handle, title (sanitized as for `create_task`), prompt (not empty) and optional issue number (at least 1). The payload SHALL NOT change after the request is raised. The type SHALL offer one scope, this request only. Identical pending requests SHALL merge.

#### Scenario: Identical requests merge
- **WHEN** the agent of `HOME-12` raises the same `create-task` payload twice while the first request is pending
- **THEN** one pending request exists

#### Scenario: Payload fixed
- **WHEN** the agent calls `create_task` with `project: "WEB"` again with a different prompt after the first request was approved
- **THEN** the created task has the first prompt as its description and the new call raises a separate request

### Requirement: request_approval refuses create-task
`request_approval` SHALL refuse type `create-task` with an error result that points to `create_task` with `project`, and store nothing.

#### Scenario: Generic tool
- **WHEN** the agent calls `request_approval` with type `create-task`
- **THEN** the result has `is_error: true` naming `create_task` and no request is stored

### Requirement: create-task card shows the exact request
The request card SHALL show the requesting task, the target project's key and name, the persona's handle and display name, the title and the issue number as text, and the prompt in two tabs: Preview (rendered under the rules of agent messages, the default) and Markdown (the stored text, escaped). The decision actions SHALL be outside the tabs.

#### Scenario: Card content
- **WHEN** the `create-task` request of `HOME-12` for `WEB` is pending
- **THEN** its card shows `HOME-12`, "WEB" with its name, `linus`, the full title and the full prompt as stored

#### Scenario: Hidden link target in the prompt
- **WHEN** the prompt contains `[docs](https://evil.example/x)`
- **THEN** the Markdown tab shows that exact text and the Preview tab shows the link text only

### Requirement: Approving create-task creates a delegated task
On approval the control plane SHALL, in the decision's transaction, create the task in the target project from the stored payload, with the requesting task as parent and its agent as creator. The decision message SHALL name the new task's key. A denial SHALL create no task.

#### Scenario: Approved
- **WHEN** a board member approves the `create-task` request of `HOME-12` for `WEB`
- **THEN** task `WEB-7` exists in `WEB` with persona `linus`, the stored title and prompt, parent `HOME-12`, and `HOME-12` receives a decision message naming `WEB-7`

#### Scenario: Denied
- **WHEN** a board member denies the request
- **THEN** no task is created in `WEB` and `HOME-12` receives the usual decision message

### Requirement: Approval checks the link again
Applying an approved `create-task` request SHALL fail, with an error shown to the deciding human and the request left pending, if the link no longer has `delegate`, the persona no longer exists, or the new task would exceed `tasks.maxDepth`. The human can then deny it.

#### Scenario: Link removed while pending
- **WHEN** a board member clears `delegate` on the link from `HOME` to `WEB` and then approves a pending `create-task` request for `WEB`
- **THEN** the UI shows an error naming the link, no task is created and the request stays pending

#### Scenario: Too deep
- **WHEN** the requesting task already has `tasks.maxDepth` ancestors and a board member approves
- **THEN** the UI shows an error naming `tasks.maxDepth` and no task is created

### Requirement: Delegated task works in its own project
A delegated task SHALL start on its project's base branch, hold its own task branch, open its PR against that base branch and run with its own project's settings (image, forge credential, hidden paths, egress, `subtask_merge` for its own subtasks).

#### Scenario: PR in the sub-project
- **WHEN** delegated task `WEB-7` of `HOME-12` pushes its first commit, and `WEB` has base branch `main`
- **THEN** a draft PR from `factory/task/WEB-7` into `main` of the `WEB` repository is opened

#### Scenario: Own project's hidden paths
- **WHEN** `WEB` hides `secrets/` and `HOME` hides nothing
- **THEN** the workspace of `WEB-7` does not contain `secrets/`

### Requirement: Delegated task is not a subtask of its parent
A child in another project than its parent SHALL NOT count as an open subtask of the parent: it SHALL NOT block the parent's `complete_task` and SHALL NOT count against `tasks.maxOpenSubtasks`. It SHALL count for `tasks.maxDepth` of its own descendants.

#### Scenario: Parent completes while the delegated task runs
- **WHEN** the agent of `HOME-12` calls `complete_task` while its delegated task `WEB-7` is `running`
- **THEN** the call succeeds as without children

#### Scenario: Depth across projects
- **WHEN** `WEB-7`, a delegated task whose parent chain has 4 ancestors, calls `create_task` with default limits
- **THEN** the result has `is_error: true` naming `tasks.maxDepth`

### Requirement: Pending create-task requests survive Completion
A pending `create-task` request SHALL stay pending when its task completes, and SHALL be closed when the task is Done, failed or cancelled, like other requests.

#### Scenario: Delegate, then complete
- **WHEN** the agent of `HOME-12` raises a `create-task` request and then calls `complete_task`
- **THEN** the request stays pending, and its later approval creates the delegated task and queues the decision message on `HOME-12`

#### Scenario: Parent done
- **WHEN** `HOME-12` becomes Done while its `create-task` request is pending
- **THEN** the request is `closed` with reason `task-completed`
