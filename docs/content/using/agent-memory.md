---
title: Agent memory
linkTitle: Agent memory
weight: 4
---

A **memory** is a short text that Dark Factory keeps for a project and hands to every later run of
that project: "Test `foo` is flaky under RBE, retry once", "Release notes go to
`docs/content/releases`". Agents write memories with the tool `remember`, board members write them
in the **Memory** tab of the project settings. Memories are hints, not instructions: an agent
checks them against the repository before it relies on them.

Memories live in the control plane, not in the repository, so they survive a new sandbox and reach
every persona of the project.

## What a memory is

| Field | Rule |
|---|---|
| Id | `m<number>`, assigned by Dark Factory. |
| Summary | 1 to 200 characters on one line, no control or format characters. |
| Content | Plain text, 1 to 4096 bytes. Newlines and tabs are allowed. It is never rendered as Markdown: the editor highlights Markdown syntax, nothing else. |
| Scope | **Project** (all personas of the project) or **persona** (one persona within the project). Set on creation, not changed later. |
| Pinned | A board member's mark: the memory is reviewed and shown in full to every run. |

A project scope holds at most 500 memories, a persona scope at most 200. A run makes at most 20
successful memory writes (create, replace and delete together). Every write is scanned with the
secret rules of the push checks: a token or key in a summary, in a content or in the reason of a
delete rejects the write, naming the rule and the masked match.

## What a run gets

At the start of a run Dark Factory renders the **memory block** once and stores it with the run:

- **Pinned** memories in full, newest first, up to 8 KiB.
- The **index** of the other memories ("not reviewed"): one line per memory with id, scope, summary
  and author, newest change first. The agent reads the content of an index entry with `recall`.
- A header saying that memories are hints, and an end line. The whole block is at most 16 KiB;
  index entries that do not fit are counted in the block and found with `recall`.

The block is the same for every `Assign` of the run, also after a reconnect. Changes made during a
run reach the next run. A run sees the memories of its project scope and of its own persona, never
those of other personas. A chat run writes and reads memories like a task run.

The first prompt of the run carries the block. The transcript shows one line "Memory loaded" with
the counts; the block itself is not part of the transcript.

## Tools of the agent

| Tool | Use |
|---|---|
| `remember` | Creates a memory (`scope`, `summary`, `content`) or replaces one (`id`, with the new summary and content). |
| `recall` | Reads memories by id or searches them. |
| `forget` | Deletes a memory by id, with a reason. |
| `search_history` | Searches the tasks and transcript messages of the project (not memory specific, offered also when memory is off). |

An agent cannot replace or delete a **protected** memory: one that is pinned, or that a board
member created or last changed. Editing an agent's memory in the UI therefore protects it.

## Review memories

Open **Projects → project → Memory** (`?tab=memory`). The tab lists the memories of all scopes,
newest change first: summary, scope, author line (`agent Linus (DF-31 run 2)` or the board
member, with links to the task and the run), date, id and a pin marker. The number of memories
listed is below the list. Use the search box "Search summary and content" (it filters while you
type and on Enter) and, behind the **Filter** toggle, the filters **Scope**, **Author** and
**Pinned only**. The toggle shows how many of the three are in use, and the area is open when you
arrive with one set (`?tab=memory&scope=project&pinned=on`).

- **New** (and **New memory** on a tab without memories) and a click on a row open the form:
  summary, scope (new only), content, **Pinned**. The edit form also shows the last change and the
  **History** of the memory: every create, replace, edit, delete, pin and unpin with actor, time
  and the state before. The history stays after the memory is deleted.
- **Delete** asks for a confirmation ("Keep memory" or "Delete").
- A secret in the form is refused: "Secret found by rule `<rule>`: `<masked match>`. Remove it;
  nothing was saved."

Pin a memory when you checked it and want every run to read it in full.

## Undo the memory changes of a run

When an agent wrote something wrong, open the run in the task page, section **Memory**: it shows
how many pinned and indexed memories the run got, **Show block** (the stored block as plain text)
and, under **Changed**, the memories the run created, replaced or deleted. **Open in Memory tab**
leads to the tab filtered by that run (`?tab=memory&run=<run id>`).

There, **Undo memory changes of this run** asks for a confirmation and then sets each memory back to
its state before the run's first change to it: a created memory is deleted, a replaced one gets its
previous summary and content, a deleted one is created again with its original author. The restored
memories are protected, as a board member made the last change.

Undo skips a memory that anyone other than the run changed afterwards (decided by the change
records, not by comparing text), and a re-creation that would exceed the scope limit. The result
lists each skipped memory with its reason, for example "1 of 3 memory changes undone, 2 skipped".

## Switch memory off

The switch **Memory on** on the tab (default on) turns memory off per project. New runs then get an
empty block and are not offered `remember`, `recall` and `forget`. A run that started before keeps
its block and tools; its memory calls fail with "memory is off for this project". Board members can
still edit and delete memories while memory is off.

## Lifecycle

Deleting a project deletes its memories and their history. Deleting a persona deletes its persona
memories; the project memories it wrote stay, without the persona reference.

The skill `dark-factory-memory` (built-in, see [Skills](skills.md)) tells agents when to remember,
what to leave out and how to treat the block.
