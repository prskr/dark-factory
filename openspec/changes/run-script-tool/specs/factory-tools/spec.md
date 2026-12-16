## ADDED Requirements

### Requirement: run_script in the tool set
Task and chat runs SHALL receive `run_script` in `Assign.tools`, with a description that says to use it for several calls or for a large result of which only a part is needed. A `ToolCallRequest` for `run_script` that reaches the control plane SHALL get a tool error and execute nothing.

#### Scenario: Listed for tasks and chats
- **WHEN** a task run and a chat run connect
- **THEN** both `Assign.tools` contain `run_script`

#### Scenario: Forwarded by mistake
- **WHEN** the control plane receives a `ToolCallRequest` for `run_script`
- **THEN** the result is a tool error saying that `run_script` runs in the sandbox

### Requirement: Turn control refused for script calls
The control plane SHALL refuse a `ToolCallRequest` with a `script_id` for `complete_task`, `ask_question`, `request_approval` or `run_script` with a tool error, execute nothing and claim no `call_id`. Every tool whose result can end the run or make it wait for input SHALL be in this list. A `ToolCallRequest` whose `script_id` is not empty and not a UUID SHALL be refused the same way, without writing the value to the audit log.

#### Scenario: Script call to complete_task
- **WHEN** the control plane receives `complete_task` with `script_id` set
- **THEN** the result is a tool error, the task is not completed and no completion summary is stored

#### Scenario: Invalid script ID
- **WHEN** the control plane receives `comment_on_issue` with `script_id` `x`
- **THEN** the result is a tool error, no comment is posted and no audit entry contains `x`

#### Scenario: Harness call unchanged
- **WHEN** the control plane receives `complete_task` without `script_id`
- **THEN** it executes the call as before

### Requirement: Script calls audited with their script
For a `ToolCallRequest` with a `script_id`, the `tool_call.execute` audit entry SHALL carry `script_id` and `script_seq` in its details. The `call_id` SHALL stay the idempotency key, as for every call.

#### Scenario: Audit entry of a script call
- **WHEN** a script with ID `S` calls `comment_on_issue` as its first call
- **THEN** the audit entry `tool_call.execute` of that call has `script_id` `S` and `script_seq` 1 in its details

#### Scenario: Script call re-sent after a reconnect
- **WHEN** the stream drops during a script call to `comment_on_issue` and the runtime re-sends it with the same `call_id`
- **THEN** only one comment exists and the script receives the stored result
