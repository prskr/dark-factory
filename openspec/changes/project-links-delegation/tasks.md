# Tasks

Start after `project-links-read-only-repos` is merged. Tests that need PostgreSQL use `df-test-postgres` (skill `rust`); state in the report which ones could not run without a container socket.

## 1. Delegate flag on project links

- [ ] 1.1 Align with the merged `project-links-read-only-repos`: replace the working table and column names in `design.md` (D2), the specs and these tasks with the sibling's real names, and note any difference in `design.md`. Verify: `openspec validate project-links-delegation --strict` passes and no working name is left (`grep -rn "<links>" openspec/changes/project-links-delegation` finds nothing).
- [ ] 1.2 Write a failing `df-db` test for a link with `delegate` only and for the `read OR delegate` check, then add the forward-only migration (column `delegate BOOLEAN NOT NULL DEFAULT false`, check of D2), regenerate `.sqlx/`, and make the test pass.
- [ ] 1.3 Add `delegate_link(executor, from_project, to_key) -> Option<ProjectId>` in the sibling's link module; tests: direct link with `delegate` found; link with only `read`, missing project, reverse direction and two-hop link (`HOME`→`WEB`→`OPS`) all give `None` ("Delegate flag of a project link": all three scenarios).
- [ ] 1.4 Link editor: `delegate` checkbox per link, removal when both flags are cleared, audit entry with old and new flags. Router tests for "Allow delegation", "Both flags cleared" and "Delegate only" (`configuration-management`); the "Delegate only" test also asserts that `Assign` of a `HOME` run has no read-only repo for `OPS`.

## 2. Approval type `create-task`

- [ ] 2.1 Write failing `df-db` tests for `validate` and `fingerprint` (empty prompt rejected, title sanitized, identical payloads merge into one pending request: "Identical requests merge"), then add `crates/df-db/src/create_task_request.rs` with `CREATE_TASK = "create-task"`, the payload of D4, `scopes() = &[Scope::Task]`, and register it in `ApprovalTypes::builtin()` and the test registry `crates/df-web/src/testkit.rs`.
- [ ] 2.2 Implement `apply` (D4): re-check the link, resolve the persona, `create_task_on_tx` in the target project with the requester as parent and its agent as creator, depth limit only. Tests: "Approved" (task in `WEB` with parent, persona, title, prompt and issue), "Denied" (no task), "Payload fixed", "Link removed while pending" (error, request stays pending), "Too deep" at approval.
- [ ] 2.3 Implement `lock()` to take the target project's row lock before the task lock, and check the order against the `lock()` of `NetworkAccess`, `PushCheckException` and `CreateIssue`; test that two concurrent approvals of requests of one home task for the same target both create a task with distinct keys.
- [ ] 2.4 First check whether a value `apply` writes into the request's decision JSON survives `record_decision` (`crates/df-db/src/requests.rs`); record the result in `design.md` D4. Then store `{task_key}` and make `decision_message` append "Created <key>." for this type. Test: the decision message of "Approved" names `WEB-7`. If the value can't survive without changing `decide`, fix TD-85 in this task and delete `docs/tech-debt/TD-85.md`.
- [ ] 2.5 Keep pending `create-task` requests open on Completion and close them on Done, mark-done, failed and cancelled (D6). Tests: "Completed with a pending delegation", "Failed with a pending delegation", "Delegate, then complete" (approval after Completion creates the task and wakes the `in_review` home task) and "Parent done" (`project-delegation`, `agent-requests`).
- [ ] 2.6 Request card for `create-task` in `crates/df-web/src/components/request_card/` (requesting task, target project key and name, persona handle and display name, title, issue, prompt in Preview and Markdown tabs, actions outside the tabs), reusing the tab component of `create_issue.rs`. Router tests "Card content" and "Hidden link target in the prompt"; an e2e test that the Markdown tab is one click away and the actions stay visible on a phone viewport.
- [ ] 2.7 Update the published docs: `docs/content/using/requests.md` (the `create-task` card and what approving does). Verify with `just docs-build`.

## 3. `create_task` with `project`

- [ ] 3.1 Add `project` (string, project key) to `create_task` in `contract/mcp/factory-tools.v2.json` and rewrite its description and the `issue` description as "Description names the delegation" requires; descriptor test for that scenario.
- [ ] 3.2 In `crates/df-agent-channel/src/tools/delegation.rs`, branch on `project` (D3): own project unchanged; otherwise refuse `base_task`, `branch`, `depends_on` and `read_only` (if `read-only-subtasks` is merged), resolve the link, check persona and `issue` on the target project, check `tasks.maxDepth`, raise the request non-blocking and return `{request_id, state}`. Tests for every scenario of "create_task in a linked project raises a request" and "Arguments of a delegation", plus "Delegation too deep" and "Delegation with many open subtasks" (`task-tree`), with a fake forge for the issue checks.
- [ ] 3.3 Refuse type `create-task` in `request_approval` next to `create-issue` (`crates/df-agent-channel/src/tools.rs`); test "Generic tool".
- [ ] 3.4 Instructions: list delegate links of the run's project in the system prompt built by `crates/df-agent-channel/src/assign.rs` (D9). Tests "Home project", "No links" and "Link added later" (`run-orchestration`; the live-run half calls `create_task` after adding the link).
- [ ] 3.5 Update the agent playbook (`product/agent-playbook.md` §1 "Delegating") and the built-in skill `crates/df-core/skills/dark-factory-basics/SKILL.md`: delegating to a linked project, that it is a request, that the key arrives in the decision message, and that the delegated task does not block `complete_task`. Keep both texts the same; verify with `cargo nextest run -p df-core` (built-in skill tests).
- [ ] 3.6 Update the published docs: `docs/content/using/delegation.md` (new section "Delegating to a linked project"), the rows `tasks.maxDepth` and `tasks.maxOpenSubtasks` in `crates/df-agent-channel/docs/configuration.md` (depth counts across projects; delegated tasks don't count as open subtasks), and the project settings page where the sibling documents project links. Verify with `just docs-build`.

## 4. Delegated task as a child in another project

- [ ] 4.1 `open_subtasks` (`crates/df-db/src/tasks/tree.rs`): add the same-project condition (D5). Tests "Delegated task running" (`task-tree`) and "Parent completes while the delegated task runs" (`project-delegation`), and "Depth across projects".
- [ ] 4.2 `child_task_id` (`crates/df-db/src/tasks.rs`): drop the project filter (D8). Tests "Delegated task" (`factory-tools` send_message), "Delegated task in another project" and "Task of a linked project that is not a child" (`task-delegation`).
- [ ] 4.3 `merge_subtask_pr` (`crates/df-agent-channel/src/tools/delegation/merge.rs`): specific error for a delegated task (D8). Test "Delegated task" (`factory-tools` merge_subtask_pr) asserts the fake forge got no merge call.
- [ ] 4.4 Cancel cascade (`cancel_task` in `crates/df-db/src/tasks.rs`): stop at the project boundary (D7). Test "Delegated task goes on" in `crates/df-db/src/tasks/cancel_tree_tests.rs`.
- [ ] 4.5 Tests for behavior that needs no code change, each failing if the cross-project path breaks: "Delegated task completes" and "Question to the home task" (`task-delegation`), "Home task reads a delegated task's report", "Delegated task reads the home brief" and "Other task of the linked project" (`task-artifacts`, through `read_artifact`), "History of a delegated task" (`factory-tools`), "PR in the sub-project" and "Own project's hidden paths" (`project-delegation`: `Assign` of the delegated task has the `WEB` base branch, task branch and hidden paths).
- [ ] 4.5a If `cancel-subtask-tool` is built (it adds `cancel_subtask`): add the scenario "a delegated task is refused" to `factory-tools` "cancel_subtask", with a test through the real tool call (`tools::execute`, `crates/df-agent-channel/src/tools/delegation/cancel_tests.rs`), and make sure the message about a stalled delegated task doesn't offer `cancel_subtask` (`cancel-subtask-tool` design D4). Verify: `cargo nextest run -p df-agent-channel cancel`.
- [ ] 4.6 Update the published docs: `docs/content/using/tasks.md` (delegated tasks in the task list and lifecycle: not blocking, not merged by the parent, not cancelled with it) and `docs/content/using/artifacts.md` (reading across a delegation). Verify with `just docs-build`.

## 5. Task UI

- [ ] 5.1 `list_task_items` top-level filter in `crates/df-db/src/task_views.rs` (D10). `df-db` test and an e2e test "Delegated task in its project" (`task-ui`).
- [ ] 5.2 "Delegated" marker and project name on child rows (open row, scoped list, Subtasks tab) and the chip count. E2e test "Open home task".
- [ ] 5.3 "Delegated from" with the parent's project in the task details. Router test "Delegated task opened".
- [ ] 5.4 Seed a home project with a delegate link and one delegated task in the e2e fixtures (`crates/df-e2e/src/data.rs`, `seed.rs`) for 5.1–5.3, following skill `e2e`.
- [ ] 5.5 Update the published docs: `docs/content/using/tasks.md` (marker and "Delegated from"). Verify with `just docs-build`.

## 6. Integration

- [ ] 6.1 E2e test of the whole flow in its own test: a `HOME` task with the fake agent calls `create_task` with `project: "WEB"`, a board member approves in the inbox, `WEB-n` appears in `WEB`'s list with parent `HOME-n`, and the home task receives the decision message naming the key.
- [ ] 6.2 Run `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `openspec validate project-links-delegation --strict` and `just docs-build`; all pass.
