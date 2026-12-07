---
name: backlog
description: The product backlog of Dark Factory lives in Kaneo (project "Dark Factory", task keys `DF-<n>`), not in a file. Use when writing or checking an out-of-scope item or non-goal of an OpenSpec change, when recording a follow-up or deferred work (implement-change finish, archiving a change), when looking up whether work is already planned, or when an artifact must name a backlog target.
---

# Backlog in Kaneo

Work that is thought of but not implemented is a Kaneo task in project **Dark Factory**. Tech debt is separate (`docs/tech-debt/`); this skill covers features and follow-ups only.

## Where

- Kaneo MCP tools: `mcp__kaneo__*`. Load them with ToolSearch (`select:mcp__kaneo__search,mcp__kaneo__list_tasks,mcp__kaneo__create_task,mcp__kaneo__create_label,mcp__kaneo__get_task_by_ticket_id`).
- Workspace `Private` (`K9d3Dn818db2GwwFgl45nEDxQrp2b6mV`), project `Dark Factory` (`tmhz2ndabdxs7lfjyycsuxcn`). `search` needs `workspaceId`; without it Kaneo answers "Workspace ID could not be determined".
- A task is named by its key `DF-<n>` in every artifact, doc and commit.

## States and labels

| Kaneo state | Meaning |
|---|---|
| `planned` | backlog: accepted as a follow-up, not scheduled |
| `to-do` | scheduled next |
| `in-progress`, `in-review`, `done` | being built, PR open, merged |

Every `planned` task carries exactly one maturity label:

| Label | Meaning | Color |
|---|---|---|
| `idea` | direction only | `#9ca3af` |
| `decided` | decision recorded (ADR or change), no design | `#3b82f6` |
| `designed` | design written | `#22c55e` |
| `verification` | a manual check, not a feature (state `to-do`) | `#f59e0b` |

In this Kaneo a label is a row bound to one task, not a shared definition. Label a task with `create_label` (`name` and `color` from the table, `workspaceId` above, `taskId` of the task). Never use `attach_label_to_task` with an existing label id: it moves that label off the task that had it. To change a maturity, delete the task's old label (`delete_label`) and create the new one.

## Finding a follow-up

Before proposing a task, check that the backlog doesn't already have it: `search` with two or three key terms, then `list_tasks` of the project if the search is empty. A match means the artifact names that `DF-<n>`; a matching task without its label gets the label created on it, not a second task; extend the task's description with a comment (`create_task_comment`) only when the change adds a real detail.

## Proposing follow-ups

A follow-up becomes a task only after the user approves it.

1. Collect the follow-ups: out-of-scope items and non-goals marked as real follow-ups, features cut during review rounds.
2. Drop the ones the backlog already has (see "Finding a follow-up"); note their `DF-<n>`.
3. Show the user one table: title, label, description (one or two sentences), reference. Ask with `AskUserQuestion`: "Create all (Recommended)" / "Create some (say which)" / "Create none".
4. For each approved item: `create_task` with `projectId` above, `priority: "no-priority"` and `status: "planned"` (`"to-do"` for a `verification` item), then create its label on it. Keep the returned `DF-<n>` even if creating the label fails, and report the label as pending. Description format:

   ```markdown
   <what and why, the conditions or dependencies, identifiers in backticks>

   References: `openspec/changes/archive/<date>-<name>` (<section>), ADR-00NN
   ```
5. Write the new `DF-<n>` keys back where the follow-up was named (the change's proposal or design), so the archived change points at its follow-ups.

An item the user rejects is written as "rejected" in the artifact.

## Without Kaneo

If the Kaneo tools are missing or `create_task` fails, don't write the follow-ups anywhere else. List them in your report as "Backlog tasks not created" with the table of step 3, and tell the user to connect Kaneo (`/mcp`).
