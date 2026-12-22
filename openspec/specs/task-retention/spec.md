# task-retention Specification

## Purpose

Deletes old tasks and chats, by hand and after a retention period, so their transcripts, messages, artifacts and other large records leave the database, while a small tombstone keeps every reference to the task valid.

## Requirements

### Requirement: Deletable tasks
A task SHALL be deletable only when it is not deleted yet and it and every subtask below it at any depth that is not deleted yet are closed (`completed`, `cancelled` or `failed`; a chat: archived) and have no non-terminal run. Any other delete request SHALL be rejected with the reason. The check SHALL hold against concurrent changes of the task and its subtasks.

#### Scenario: Completed task
- **WHEN** a board member deletes `DF-1` in status `completed` without runs in progress
- **THEN** `DF-1` is deleted

#### Scenario: Open subtask
- **WHEN** a board member deletes completed `DF-19` while its subtask `DF-21` is `waiting`
- **THEN** the request is rejected with a reason naming `DF-21`

#### Scenario: Subtask reopened at the same time
- **WHEN** a board member deletes completed `DF-19` while another board member reopens its cancelled subtask `DF-21`
- **THEN** either the reopen commits first and the deletion is rejected naming `DF-21`, or the deletion commits first, `DF-19` and `DF-21` are deleted and the reopen is rejected

#### Scenario: Open task deeper in the tree
- **WHEN** a board member deletes completed `DF-19` whose completed subtask `DF-21` has a `running` subtask `DF-22`
- **THEN** the request is rejected with a reason naming `DF-22`

#### Scenario: Chat not archived
- **WHEN** a board member deletes `DF-12-CHAT` that is not archived
- **THEN** the request is rejected

#### Scenario: Run still finalizing
- **WHEN** a board member deletes cancelled `DF-3` while its last run is `finalizing`
- **THEN** the request is rejected

### Requirement: Manual delete
A board member SHALL be able to delete a deletable task on every instance, whether or not a retention period is set. The deletion SHALL take effect at once: the task becomes a tombstone in the same request, and its content is no longer served, except to an export that started before the deletion.

#### Scenario: Delete from the task page
- **WHEN** a board member deletes `DF-1`
- **THEN** `DF-1` shows as deleted and its transcript, messages and artifacts are no longer returned by any endpoint

#### Scenario: No retention configured
- **WHEN** the instance and the project have no retention period and a board member deletes completed `DF-1`
- **THEN** `DF-1` is deleted

### Requirement: Tombstone
A deleted task SHALL keep its key, kind, project, persona, status, title, branch, base branch, PR number, PR URL, PR title, parent, base task, creator and timestamps, and SHALL record when and by whom (board member or retention policy) it was deleted. Its description, completion summary, status line and PR body SHALL be cleared.

#### Scenario: Deleted task keeps its identity
- **WHEN** `DF-1` with PR #42 and a 3 KB description is deleted
- **THEN** `DF-1` still has its title, status and PR #42, and its description is empty

### Requirement: Run tombstones
The runs of a deleted task SHALL keep their number, state, outcome and timestamps. Their detail text and completion summary SHALL be cleared.

#### Scenario: Run kept
- **WHEN** `DF-1` with runs 1 and 2 is deleted
- **THEN** both runs still exist with their numbers and outcomes, and memory provenance naming run 2 still resolves

### Requirement: Purge of task content
At the first hourly scan at least 15 minutes after the deletion in which no export of the task is still running, the control plane SHALL remove the deleted task's transcript items, messages, artifacts, session snapshot, tool and MCP call records, agent requests, Git push records, per-request usage records, task-scoped egress rules, history-search rows, the task summary and per-run skill and memory copies, delete its volume if one exists, and then mark the task as purged.

#### Scenario: Purge after delete
- **WHEN** `DF-1` with 40,000 transcript items and 3 artifacts was deleted 20 minutes before a scan
- **THEN** after that scan no transcript item, message or artifact of `DF-1` is stored and `DF-1` is marked purged

#### Scenario: Deleted just before a scan
- **WHEN** `DF-1` was deleted 5 minutes before a scan
- **THEN** that scan leaves its content and the next scan purges it

#### Scenario: Volume still present
- **WHEN** `DF-2` is deleted 2 days after it was cancelled and its volume still exists
- **THEN** the purge deletes the volume

### Requirement: Purge in batches
The purge SHALL remove content in bounded batches, each in its own transaction, and SHALL resume where it stopped after a restart or a leader change. A failure while purging one task SHALL be logged and SHALL NOT stop the purge of other tasks.

#### Scenario: Leader change during a purge
- **WHEN** the leader stops while `DF-1` is half purged
- **THEN** the next leader's scan purges the rest of `DF-1` and marks it purged

#### Scenario: Volume provider unavailable
- **WHEN** deleting the volume of `DF-1` fails and `DF-2` is also waiting for its purge
- **THEN** `DF-2` is purged in the same scan and `DF-1` is tried again in the next scan

### Requirement: No new content for deleted tasks
After a task is deleted, the control plane SHALL store or change no transcript items and store no new messages, artifacts, session snapshots or usage records for it. Background jobs for a deleted task (for example pull request sync) SHALL finish without effect.

#### Scenario: Pull request sync after delete
- **WHEN** a pending pull request sync job of deleted `DF-1` runs
- **THEN** it ends without error and no transcript item of `DF-1` is stored

#### Scenario: Late usage report
- **WHEN** a gateway reports a usage record for a run of deleted `DF-1`
- **THEN** the record is ignored and the usage totals of `DF-1` do not change

### Requirement: References to deleted tasks stay valid
Memories and their history, parent and base task references, dependencies, audit entries, lifecycle events and usage totals that refer to a deleted task or its runs SHALL stay unchanged.

#### Scenario: Memory from a deleted task
- **WHEN** a memory was created by run 2 of `DF-1` and `DF-1` is deleted
- **THEN** the memory stays and its provenance still names `DF-1` run 2

#### Scenario: Dependency on a deleted task
- **WHEN** `DF-24` depends on completed `DF-23` and `DF-23` is deleted
- **THEN** the dependency of `DF-24` stays satisfied

### Requirement: Deleted tasks are final
A deleted task SHALL take no messages, SHALL NOT start runs, and SHALL NOT be reopened, unarchived, renamed or marked done. A deletion SHALL NOT be undone.

#### Scenario: Message to a deleted task
- **WHEN** a board member or an agent queues a message on deleted `DF-1`
- **THEN** the request is rejected and nothing is queued

#### Scenario: Reopen a deleted subtask
- **WHEN** `DF-21` was deleted together with its parent `DF-19` and a board member reopens `DF-21`
- **THEN** the request is rejected

### Requirement: Agent reads of deleted tasks
Factory tools that read another task's content SHALL fail for a deleted task with an error that says the task was deleted.

#### Scenario: Read an artifact of a deleted task
- **WHEN** an agent calls `read_artifact` for related task `DF-1`, which was deleted
- **THEN** the tool returns an error saying `DF-1` was deleted

### Requirement: Retention period
The instance SHALL have a task retention period in days, off by default. A project SHALL be able to override it with another period or with "never". A deletable task SHALL be due when it has been closed (or archived) for at least the effective period and is not exempt, subject to the grace after a period change.

#### Scenario: Off by default
- **WHEN** an instance runs with the default configuration
- **THEN** no task is deleted automatically

#### Scenario: Project override
- **WHEN** the instance period is 180 days and project `DF` sets 30 days, set more than 7 days ago
- **THEN** a task of `DF` closed 31 days ago is due and a task of another project closed 31 days ago is not

#### Scenario: Project never
- **WHEN** the instance period is 180 days and project `OPS` sets "never"
- **THEN** no task of `OPS` is deleted automatically

### Requirement: Grace after a period change
When retention is turned on or a period is shortened, no task SHALL become due earlier than 7 days after the change. During that time the tasks that will become due SHALL show their deletion date.

#### Scenario: Retention turned on
- **WHEN** an operator sets the instance period to 180 days and `DF-1` was closed 400 days ago
- **THEN** `DF-1` is not deleted in the first 7 days, its page shows the deletion date meanwhile, and it is deleted in the first scan after the 7 days

#### Scenario: Project period shortened
- **WHEN** an admin changes project `DF` from 180 to 30 days and `DF-5` was closed 60 days ago
- **THEN** `DF-5` is due 7 days after the change, not at once

#### Scenario: Project switches to the instance default
- **WHEN** the instance period is 30 days and an admin changes project `DF` from "never" (or from 180 days) to the instance default, and `DF-6` was closed 60 days ago
- **THEN** `DF-6` is due 7 days after the change, not at once

#### Scenario: Period made longer
- **WHEN** an admin changes project `DF` from 30 to 90 days
- **THEN** a task closed 100 days ago stays due at once, with no added grace

### Requirement: Closed time
The closed time of a task SHALL be set when it enters `completed`, `cancelled` or `failed` (a chat: when archived) and SHALL be cleared when it leaves that state. Retention SHALL count from the closed time.

#### Scenario: Reopened task
- **WHEN** `DF-3` was cancelled 200 days ago, reopened, and cancelled again 10 days ago, with a period of 180 days
- **THEN** `DF-3` is not due

### Requirement: Automatic deletion
The leader's hourly scan SHALL delete every due tree as the retention policy, in the same way as a manual delete of the task at its top, the task without a parent task. A tree SHALL be due when that task is due, every task in it is closed, and no task in it is kept. A task with a parent task SHALL NOT be due on its own, also when the parent is a chat.

#### Scenario: Due task
- **WHEN** the period is 90 days, set long ago, and `DF-1` without subtasks has been `completed` for 91 days
- **THEN** `DF-1` is deleted within the next hour with the retention policy as deleter

#### Scenario: Not deletable when due
- **WHEN** completed `DF-19` is due but its subtask `DF-21` is running
- **THEN** neither is deleted, and the tree is checked again in the next scan

#### Scenario: Subtask closed recently
- **WHEN** the period is 90 days, `DF-19` was completed 91 days ago and its subtask `DF-21` was completed 2 days ago
- **THEN** the scan deletes `DF-19` and `DF-21`

#### Scenario: Subtask closed long ago
- **WHEN** the period is 90 days, subtask `DF-21` was completed 200 days ago and its parent `DF-19` 30 days ago
- **THEN** neither is deleted

### Requirement: Deletion preview
From 7 days before its due date, a task SHALL show the date it will be deleted, and the project settings SHALL list the tasks due in the next 7 days.

#### Scenario: Due in five days
- **WHEN** `DF-1` will be due in 5 days
- **THEN** its page says "Will be deleted on <date>" and the project's retention list contains `DF-1`

### Requirement: Keep a task
A board member SHALL be able to exempt a task from automatic deletion and remove the exemption again. A kept task SHALL keep its whole tree from automatic deletion. An exempt task SHALL still be deletable by hand.

#### Scenario: Kept task
- **WHEN** a board member marks `DF-1` "Keep" and its due date passes
- **THEN** `DF-1` is not deleted automatically

#### Scenario: Kept subtask
- **WHEN** subtask `DF-21` is kept and its tree under `DF-19` becomes due
- **THEN** neither `DF-19` nor `DF-21` is deleted automatically

#### Scenario: Keep during a scan
- **WHEN** the scan has selected due `DF-1` and a board member marks `DF-1` "Keep" before the scan deletes it
- **THEN** `DF-1` is not deleted

### Requirement: Subtasks are deleted with their parent
Deleting a task SHALL delete its subtasks at every depth in the same transaction, each as its own tombstone with its own audit entry. Deleting a subtask SHALL delete its subtree and SHALL NOT delete its parent.

#### Scenario: Parent deleted
- **WHEN** `DF-19`, its subtask `DF-21` and `DF-21`'s subtask `DF-22` are completed and a board member deletes `DF-19`
- **THEN** `DF-19`, `DF-21` and `DF-22` are deleted, with one `task.delete` audit entry each

#### Scenario: Subtask deleted alone
- **WHEN** `DF-19` and its subtask `DF-21` are completed and a board member deletes `DF-21`
- **THEN** `DF-21` is deleted, and `DF-19` stays and links `DF-21` with the "deleted" marker

### Requirement: Deletion audit
Each deletion SHALL write an audit entry `task.delete` with the task key, kind and project, and as actor the board member or the retention policy with the effective period.

#### Scenario: Automatic deletion audited
- **WHEN** the retention scan deletes `DF-1` under a 90-day period
- **THEN** an audit entry `task.delete` for `DF-1` names the retention policy and 90 days

#### Scenario: Keep audited
- **WHEN** a board member marks `DF-1` "Keep"
- **THEN** an audit entry `task.retention_hold` names the board member and `DF-1`
