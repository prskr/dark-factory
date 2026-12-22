---
title: Task retention
weight: 7
---

Nothing in Dark Factory is deleted by default: transcripts, messages, artifacts and usage records
of every task stay in the database. Task retention changes that for closed tasks and archived
chats, optionally and predictably. This page describes what an operator configures and what the
control plane does with it.

## Turn it on

Set the instance period in the Helm values (default `0`, off):

```yaml
taskRetention:
  deleteAfterDays: 90
```

A closed task or archived chat becomes **due** this many days after its closed time, and the
leader's hourly scan deletes it then. The period applies to every project unless the project
overrides it with its own period or with *never* (the group **Task retention** of the project
settings, **Settings → Projects → project → General**). Only a user with the role `admin` changes
the project period (it can delete many tasks at once); other board members see it read-only. See
the [chart README](https://github.com/prskr/dark-factory/blob/main/deploy/helm/dark-factory/README.md)
for the value and its default.

## The grace after a change

Turning retention on, or shortening a period, never deletes earlier than **7 days** after the
change: the due date of every affected task is at least the change time plus 7 days, so the
deletion dates can be shown for a week first. A change that only lengthens the period or turns
retention off stores the new value without starting a grace.

## The preview

From 7 days before its due date, a task shows the date in the **Retention** block of its details
("Will be deleted on `<date>`"), and the project settings list the trees due in the next 7 days
("Due in the next 7 days") with their dates and a **Keep** button. The date shows only for a tree
that is fully closed and deletable: automatic deletion looks at whole trees, counted from the task
that has no parent, and a tree is due when that task is due, every task in it is closed and none is
kept. A subtask is never due on its own — it is deleted with its tree, a subtask of a chat with the
chat. **Keep** exempts a whole tree from automatic deletion; the Retention block of a task of a
kept tree names the task that holds the exemption ("Kept by `<KEY>`") and offers **Keep**, which
sets this task's own exemption; only the holder offers **Remove exemption**. A kept task is still
deletable by hand.

## What a scan does

Once per hour, on the replica holding the leader lease:

1. **Tombstone due trees.** A tree (the task without a parent and its subtasks at every depth) is
   due when that task is due, every task in it is closed and has no non-terminal run, and no task
   in it is exempted. Every task of the tree gets a tombstone and a `task.delete` audit entry
   naming the retention policy and the effective period.
2. **Purge deleted tasks.** A task deleted at least **15 minutes** ago, without a running export
   lease, is purged oldest first: the tables that grow with the task's history — transcript items,
   tool calls and usage records — are emptied in batches of 1,000 rows, each batch in its own
   transaction, and the other tables are cleared one transaction per table. Its volume is deleted
   if it still exists, and the task is marked purged. A failure on one task is logged and the scan
   goes on with the next; the failed task is tried again at the next scan. An export still running
   when the replica stops — past the 30-second shutdown grace, or after a crash — is aborted and
   records no outcome; its lease holds the purge off until it expires, within 5 minutes.
3. **Remove expired export leases and sweep stored blob keys** that no artifact or session
   snapshot references any more and that are older than 24 hours.

Every step is idempotent: a stop or a leader change resumes at the next scan.

## What stays and what is removed

A deleted task keeps a **tombstone**: key, kind, project, persona, status, title, branch, pull
request link, parent, creator and timestamps, and who deleted it and when. Its runs keep their
number, state, outcome and timestamps. Memories and their provenance, dependencies, a routine's
link to its last task, audit entries and the usage totals stay valid.

The purge removes the transcript items, the task summary, the queued and delivered messages, the
artifacts and their stored content, the session snapshot, the tool and MCP call records, the agent
requests, the Git push records, the per-request usage records (summed into per-run and per-minion
totals first, so the usage shown for the task does not change), the per-run skill and memory
copies, the task-scoped egress rules, and the volume if it still exists. Transcript blobs stay
until a later release removes the ones no task references.

From the deletion on, also before the purge, the content is no longer served: the endpoints that
served it — the live stream, the messages, the artifacts and the artifact images — answer
`410 Gone`, and the history search excludes the task. The task and chat pages themselves render
the deleted view (the tombstone with its runs and usage) instead of the transcript, and the
actions on a deleted task or chat (rename, mark done, stop, cancel, reset workspace, archive,
unarchive) answer `410 Gone` too. No new content is written for a deleted task: no transcript
items, messages, artifacts, session snapshots, usage records, task summaries or task-scoped egress
rules, and background jobs for it finish without effect.

## Space

Purged rows leave space that autovacuum reuses; the database files do not shrink. There is no
`VACUUM FULL`.

## No undo

A deletion is final. The tombstone keeps the task's identity and every reference to it valid, but
the cleared texts and the purged content are gone; restore the database backup to undo a deletion.

## Deleting by hand and exemptions

- A deletion by hand is independent of retention: it needs no period, and retention only adds
  automatic deletion on top.
- A task exempted from automatic deletion (**Keep**) keeps its whole tree; a deletion by hand
  ignores the exemption.
- A deletion takes the whole subtree: every subtask at every depth is deleted with its parent,
  each with its own audit entry.

## Rolling back after the artifact move

The release moves artifact content and session snapshots into the table `stored_blobs` behind a
`blob_key` column, and keeps the old `content` and `data` columns for the rolling update. Rows
written by the new release carry only the `blob_key`; before rolling back to a release without
the move, copy the content back:

```sql
UPDATE task_artifacts a SET content = s.data
FROM stored_blobs s
WHERE a.blob_key = s.key AND a.content IS NULL;

UPDATE task_session_states t SET data = s.data
FROM stored_blobs s
WHERE t.blob_key = s.key AND t.data IS NULL;
```

After the contract step of a later release, which drops the old columns, rolling back to a release
before this one is not supported; restore the database backup instead.
