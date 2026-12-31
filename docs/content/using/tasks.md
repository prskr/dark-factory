---
title: Tasks
weight: 2
---

A task is a piece of work for one persona in one project. Its code lives on the branch
`factory/task/<KEY>` (or an [existing branch](existing-branches.md) an agent started the task on); the
agent opens a draft pull request with its first commit and you review it in your forge.

## Create a task

**New task** (the green button) opens the composer: pick the project, describe the work, pick the
persona and send. The task gets the next key of the project (`DF-12`) and starts as soon as a run
slot is free. Without a title, the first sentence of the description is used until the agent sets a
better one; you can rename a task at any time. While the [factory minion](factory-minion.md) is on,
it writes the title from the description instead (source `generated`), and the agent is not asked
for one. In the inline rename, the button **Generate title from the description** puts a suggestion
into the field; it is stored only when you save it.

The **+** button below the description opens the options: a **linked issue** (shown as an
`Issue #7` chip) and an **existing branch** (shown as a `Branch renovate/serde-1.x` chip, with a
remove button). With a branch the task works on it instead of its own `factory/task/<KEY>` branch,
and an open pull request from it is attached
([details](existing-branches.md#from-the-composer)). If the branch is taken or not usable, the
composer stays open with the error above the buttons and keeps everything you entered.

The composer remembers the project and the persona of your last task in this browser. It
preselects them when it opens, unless the task list is filtered to a project (that project wins) or
the remembered one is no longer offered. It works without browser storage and then opens with its
defaults.

## Follow and steer it

The task view has three columns: the task list, the transcript and the details. The list and its
counts hold tasks only; [chats](chats.md) have their own pages under **Chats**.

- **Transcript**: the agent's messages and tool calls (commands, file reads and edits) live, as they
  happen. Forge activity appears in between: pushes to the task branch (with the commit range, or
  the reason if the push was rejected), and the pull request being opened and marked ready, with a
  link to it. Stored artifacts appear as a row with the artifact name (see
  [Artifacts](artifacts.md)). A forge event that woke the task appears as a row too
  ([webhook rows](#reading-the-transcript)). These rows come from the control plane and
  the gateway, not from the agent, and are never sent to the agent. Tool calls, thinking and the
  other rows are described under [Reading the transcript](#reading-the-transcript).
- **Messages**: type into the message box at any time. A message reaches the agent at the next
  turn boundary, without restarting anything; while it waits it is shown as queued and can be
  edited or removed. A message to a finished task reopens it. A message to a task that awaits its dependencies is
  delivered in its first run.
- **Details**: what the agent is doing now, the pull request (with an **attached** marker when it
  was opened outside the factory) and issue links, project, persona
  (the project links to its [settings page](setup.md#projects), the persona to the persona list),
  branch, who created the task and its parent (for a task an agent created), the
  [dependencies](delegation.md#in-the-task-view) and the list of runs with model and token usage. The tokens are summed per model from the
  [gateway's usage records](../security/inference-endpoint.md#usage); requests whose response carried
  no usage are counted separately ("2 requests without usage") instead of as zero. Below them a
  run card shows **Context**, how full the harness's context window was at its last report
  ("142k / 200k, 71%", exact values as tooltip) with a bar: neutral below 50%, orange from 50%,
  red from 95%, full at 100% when the window is exceeded. It is the harness's own figure, not the
  gateway's token sum; a run whose harness never reported one shows no bar. It updates while the page is
  open and stays on an ended run. Chat runs show it as well. Each run card has a badge with the
  run's state: **Pending**, **Provisioning**, **Connecting**, **Preparing**, **Running**,
  **Waiting for input**, **Waiting for job** (the turn ended while a
  [job](../architecture/agent-runs.md#jobs) is pending; there is no Interrupt button),
  **Finalizing**, **Succeeded**, **Failed** or **Cancelled**. The task description is a collapsible
  section: **Description** with a chevron shows only its header while closed, and the first three
  lines of the text when opened.
  A task that builds on another task's branch shows it as **Base task** below the parent, as a link
  (`DF-20 · Implement`).
  A [read-only subtask](delegation.md#read-only-subtasks) shows a neutral **Read-only** chip on the
  row of the "Now" label and no **Branch** row: it holds no branch.
- **Subtasks**: a task with subtasks gets a Subtasks tab next to Overview. It shows how many of the
  direct subtasks are done (in review or done, cancelled ones left out), as "2 of 3 done" with a
  percentage and a progress bar, and one row per subtask with a status ring, the title, its key
  and status, and a done/total chip when the subtask has subtasks of its own. The same chip sits
  next to the key of a task row in the list (`2/3`); the list shows subtasks
  [below their parent](#subtasks-in-the-list). Both update live
  ([delegation](delegation.md#in-the-task-view)).
- **Artifacts**: once the agent has written an [artifact](artifacts.md), the details get an
  Artifacts tab with a card per artifact; an artifact opens next to the transcript.

When you select a task in the list with the keyboard, focus moves to the task's header, which a
screen reader reads as the key and the title.

The transcript shows the author of each message. The author of an agent message is its persona:
the display name with the `@handle` ("Linus @linus · 10:42") and the persona's
[avatar](setup.md#personas), taken from the persona as it is now, so a renamed persona also renames
its old messages. Every row of the task list shows the avatar of the task's persona before the time
(its label is the display name), and the persona in the details is the avatar, the display name and
the `@handle`, linked to the persona list. In the queued-message stack, messages from agents and
the system are prefixed with their name; your own messages have none. System authors use
readable names instead of internal reason codes: **Task assignment**, **Resume**, **Request
decision**, **Push check**, **Forge events**, **Subtask update**, **Subtask stalled** and **Job**
(the end of a [job](../architecture/agent-runs.md#jobs)). Other system authors show
**Dark Factory**.
[Request decisions](requests.md#what-happens-on-a-decision) appear on their cards; their delivery
messages are hidden by default.

## Reading the transcript

The transcript is the same in a task and in a [chat](chats.md). It keeps the agent's messages and
yours in view; everything the agent does in between is collapsed into rows.

- **Tool call groups**: two or more consecutive tool calls form one row, "12 tool calls", with the
  number of failed calls as "· 2 failed" in the error color and, while a call is in progress, a
  spinner with "running". Thoughts and notices that come after the first call of the streak are part
  of the group; a thought before it stays outside, and the count only counts tool calls. Any
  other row ends the group: an agent or user message, a push or pull request row, an
  artifact row and the divider of the next run. An agent message whose text is only whitespace
  has no bubble, live or after a reload, and does not end a group; its bubble appears within
  about a second once the message has text that is not whitespace. A question or approval card
  that is raised during a streak appears after the group, so the group keeps growing above it.
  A single tool call looks like a plain tool row. Click or tap the group row (or focus it and
  press Enter) to open the calls nested below it, each collapsed and expandable. A group and its
  open rows stay as you left them while new calls arrive, and a reload shows the same groups as
  the live view.
- **Thinking**: the agent's reasoning is a row with a brain icon, "Thinking" and the first line as
  a preview. Opening it shows the whole thought, as plain text while it streams and as Markdown
  (with highlighted code) once its turn ended.
- **Interrupted and truncated items**: a message, thought or tool call that was unfinished when
  its turn was interrupted or its run ended (a lost sandbox, a stop, a failure) stays in the
  transcript with the note "interrupted" in the color of a waiting status: at the end of the line
  under a message (`Linus · 10:53 · interrupted`), in place of the status of a tool call, and
  before the chevron of a thought. The head of a tool call group counts them, "· 1 interrupted",
  and shows no running spinner for them. Its text so far is shown, rendered as Markdown. A
  message or thought that was cut at the limit of 1 MiB shows "truncated" in the same place. The
  row "Interrupted by *name*" (or the reason the run ended, such as "Sandbox lost: *detail*")
  follows the interrupted items.
- **Tool call details**: a tool call row loads its content when it is opened — the page needs
  JavaScript for it, and without scripts the row stays without its content. If the load fails
  (no connection, a server error), the opened row keeps a **Load content** button that tries
  again, and closing and reopening the row tries again too. A call that changes while its row is
  open shows its new content in the live update. An opened tool call shows labelled sections.
  **Input** is the call's JSON, indented and highlighted; when it has a `command` string, the
  command comes first as a highlighted shell line and the JSON leaves it out (a `command` that is
  not a string stays in the JSON); when the command is the only field, no JSON block follows.
  **Output** is rendered as Markdown (highlighted code,
  tables, lists) once the call is completed or failed, and stays plain text while it runs.
  **Result** is the raw result as indented JSON. Input that is not valid JSON is shown as plain
  text. The safety rules of [agent messages](#agent-messages-markdown-code-and-diagrams) apply:
  nothing in a tool call runs in the page. The browser's search finds only the content of the rows
  that are open.
- **File changes**: an edit that carries a diff shows one block per file instead of its **Input**
  and **Result**; text output, if any, stays. The header has the file path, a **New file** badge
  when the file was created, and the counts of added (`+3`) and removed (`−2`) lines. Below it is
  a unified line diff: changed lines with up to 3 unchanged lines around them, added lines marked
  `+` on a green tint and removed lines marked `-` on a red tint. Unchanged lines between two
  changes collapse into one row, "⋯ 11 unchanged lines"; a bare "⋯" separates the changes of two
  diffs of the same file, whose distance is unknown. Consecutive diffs of one file share a block
  and their counts add up. The code is highlighted by the file extension in the
  [code theme](../reference/agent-channel/configuration.md), with each line colored in the context
  of its whole text; an unknown extension, a text above 64 KiB, or a text whose highlighting uses
  up its time budget shows plain lines.
  Inside a change, the words that differ are on a stronger tint of the line's color: the n-th
  removed line of a change is paired with its n-th added line, and the words (a run of letters,
  digits and `_`, a run of whitespace, or one other character) that differ between the two are
  emphasized, keeping their syntax colors. A pair that shares less than half of its text
  (indentation not counted) and a line without a partner show the line tint only. A long line
  scrolls inside the block, the page does not. Lines carry no line numbers. The runtime
  keeps at most 64 KiB per side of a diff and 1 MiB per event: a block with the note
  **Shortened: parts of the file are not shown** holds only the changed lines and their
  surroundings (or the first 64 KiB of a new file), and a block that says **This change is too
  large to show** has the path only. A block that merges several diffs of one file says **Part of
  this change is too large to show** instead when one of them kept no text. An edit without a diff
  shows its input and output like any other tool call.
- **Forge events**: when a [forge webhook](../integrations/forges/webhooks.md) wakes the task, the
  row appears when the message is delivered to the agent, with the webhook icon and a link to the
  pull request or CI check, for example "alice requested changes on PR #41" or "CI check test
  failed on factory/task/DF-12". Review and comment text is not shown (the agent reads it with
  `read_pull_request_feedback`). The link is only shown for an `http` or `https` URL. While the
  message waits in the queued stack it shows the same sentence after the prefix **Forge events**.
  Events that woke the task before this row existed keep their message bubble.

## Agent messages: Markdown, code and diagrams

An agent message is plain text while it streams and is rendered as Markdown when its turn ends.

- **Safety**: the text is untrusted. HTML in it is shown as text, images appear as links (the
  browser loads nothing an agent names), links with unsafe schemes are dropped and every link opens
  with `rel="noopener noreferrer nofollow"`.
- **GitHub Markdown**: tables, ~~strikethrough~~, task lists (`- [x]`, shown as disabled
  checkboxes) and bare URLs (`https://…`, `www.…`) are rendered. A bare URL becomes an ordinary
  link: unsafe schemes are not linked and the `rel` above applies. The same renderer shows
  request cards, the requests inbox, tool output and [artifacts](artifacts.md).
- **Tables**: a table is as wide as its content and scrolls sideways inside its own box when it is
  wider than the column; the page never scrolls sideways. Cells wrap at spaces, so a long word or
  URL widens the table instead of breaking in the middle. Every row has a faint line, and the header
  row is bold. Inline code has a chip of its own on every surface; in an agent bubble the chip
  nearly matches the bubble in the dark theme, the text stays readable.
- **Code**: a fenced block is highlighted when its info string names one of the 30 supported
  languages, by name, alias or file extension (` ```rust `, ` ```rs `; the
  [configuration reference](../reference/agent-channel/configuration.md) lists the names).
  Blocks without a language, with an unknown one, over 64 KiB or past the time budget of the text
  stay plain; the language is never guessed from the content. The budget is 500 ms of parsing and
  querying per rendered text (a Markdown text with all its fences, one file, both sides of a
  diff): what does not finish in time stays plain, and so does everything after it in the same
  text. The theme follows the browser's light or dark color scheme; the operator picks the themes
  with `web.codeTheme.light` and `web.codeTheme.dark`, whose valid names the
  [configuration reference](../reference/agent-channel/configuration.md) lists. Only the default
  theme (`Dark Factory`) is checked for the minimum contrast, on the tinted lines and words of a
  diff too; another theme can miss it.
- **Diagrams**: a ` ```mermaid ` fence is drawn as a diagram in the browser, in a light or dark
  theme following the color scheme. The diagram runs isolated from the page (sandboxed iframe), so
  its source cannot run script in the page. A diagram that cannot be parsed stays a code block
  with a one-line error. The diagram renderer (about 3 MB) is loaded only on pages that contain a
  diagram. Without JavaScript the diagram source is shown as a code block.

## Your messages: Markdown

The visible text of your messages is rendered as Markdown with the same safety rules and code
highlighting as agent messages (fenced code, ` ```mermaid ` diagrams). A single line break in
your text stays a line break; blank lines separate paragraphs, and several in a row count as
one. Text that looks like Markdown (`*`, `_`, a `#` at the start of a line, a list) is formatted as
Markdown. Hidden blocks ("Instruction for the agent") and the stack of queued messages stay plain
text.

## Status

| Status | Meaning |
| --- | --- |
| `awaiting_dependencies` | Created with an unsatisfied [dependency](delegation.md#dependencies); it has no run, branch or sandbox and becomes `queued` when the last dependency is satisfied |
| `queued` | Work is pending; a run starts when a slot is free or the resume time has passed |
| `running` | A run is working on it |
| `waiting` | The agent finished its turn and waits for you; the sandbox stays alive for a while (`runs.keepAliveSeconds`) |
| `blocked` | A blocking question or approval was not answered in time; answering resumes the task |
| `in_review` | The agent called `complete_task`; the pull request is ready for review |
| `rate_limited` | The model provider's usage limit was hit; the task resumes automatically at the shown time |
| `limit_reached` | A budget of the run, or the harness's token or turn limit, was reached; a message continues it |
| `completed` | Marked done by a human, its pull request was merged, or it was closed with its parent task that became Done; a [subtask without a pull request](delegation.md#subtasks-without-a-pull-request) becomes `completed` when its run ends after `complete_task` (it has no pull request to wait for), unless a message is undelivered at that moment (then `queued`), and a message queues it again |
| `cancelled` | Cancelled by a human, with its parent task that became Done, or by the agent of its parent task with `cancel_subtask` |
| `failed` | The run failed and automatic retries are exhausted |

The list's filters group them: *Active* (the default) is every task that is not done, *Done*
(`completed`, `cancelled`, `failed`) holds the rest, *All* shows both, and *Deleted* lists the
deleted tasks with their final status and deletion date (see [Delete a task](#delete-a-task)). The
*Waiting* counter of a project (`awaiting_dependencies`, `waiting`, `blocked`, `in_review`,
`limit_reached`) links to the narrower `?status=waiting` filter, which has no chip. The counters'
links (`waiting`, `queued`, `running`) list every matching task, subtasks included, as flat rows
without a disclosure control.

## Subtasks in the list

With *Active*, *Done* or *All* selected, the list shows top-level tasks only: tasks without a
parent and tasks created in a [chat](chats.md). The status and project filters select among them.
*Deleted* lists every deleted task instead, top-level tasks and subtasks alike, each subtask as its
own row. *Active* also keeps a top-level task in a final status while a task below it
[needs you](#what-needs-you), so a finished feature with an open question stays in sight.

- **Open a task.** A task with subtasks has a chevron in the left gutter of its row (`›` closed, `˅`
  open; named "Show subtasks of DF-12" or "Hide subtasks of DF-12"). It lists the task's direct
  subtasks right below it, indented one level and in the list's sort order, whatever the status
  filter. The open rows are part of the URL (`open=DF-12,DF-14`), stay open across live updates and
  reloads, and are kept by the status chips and the sort. A task whose subtasks are all cancelled
  has the chevron and lists them, but shows no `done/total` chip.
- **Go deeper.** A listed subtask that has subtasks of its own has a chevron too ("Open subtasks of
  DF-17"). It scopes the list to that task (`parent=DF-17`): the task first, its direct subtasks
  below it, and a breadcrumb instead of the chips and the project menu, for example
  `Tasks › DF-12 › DF-17`. "Tasks" leads back to the list with the status, project and sort from
  before, the top-level task to that list with the task open, every other ancestor to the list scoped
  to it, and the last key is plain text. The scoped list updates live. An unknown key shows the
  top-level list.

Opening a task does not open it in the task view: select the row for that. Opening `/tasks/DF-22`
directly shows the top-level list; the details name the task's parent as a link.

### Status cues on a row

A row shows no badge for `running` and for `completed`, and a completed task's title is struck
through. Every other status keeps its badge (`queued`, `failed`, `cancelled`, `rate limited`, ...).
A task that needs you shows a dot before its key (named "Needs you") instead of a badge.

A row whose own task does not need you but has a task below it that does shows the dot next to its
own cue and the status line "1 subtask needs you" ("2 subtasks need you"), at any depth, so a
collapsed row still tells. A resume time ("Resumes at ...") replaces that line. The dot updates live.

### What needs you

A task needs you when it is `waiting`, `blocked` or `limit_reached` (a limit does not resume by
itself; a message continues it), or when it is `in_review`, except:

- a subtask in review with no pull request and no pending job that opens one (a subtask on an
  [existing branch](existing-branches.md), or one whose pull request job gave up), and
- a subtask whose pull request its parent agent merges: the project's **Subtask merges** setting is
  *Parent agent*, the subtask's base task is its parent, and the parent is not done, failed or
  cancelled ([delegation](delegation.md#merge-subtask-pull-requests)). With *Human* merges, or after
  the parent was cancelled, you merge it and it needs you.

A top-level task in review needs you with or without a pull request.

## Sort order

The sort menu next to the project menu in the title row of the task list (an icon button named after the
current sort; on a phone it sits left of the avatar) offers:

| Option | Order | URL |
| --- | --- | --- |
| Recently updated (default) | last update, newest first | no `sort` |
| Least recently updated | last update, oldest first | `sort=updated-asc` |
| Newest created | creation, newest first | `sort=created` |

The sort is part of the URL and stays when you pick a status chip, a project or a task; an unknown
value uses the default. The list updates live, so a task moves to its new place when it is updated.

A task's last update is its creation, its latest status change or its latest rename. Agent output and
queued messages that do not change the status do not count, so a task that only works in
`running` stays where its last status change put it.

## Interrupt, stop, mark done, cancel

**Interrupt** is the button in the message box while the agent works on a turn (the run is
`running`). It ends the current turn only; the run, the agent's session and the workspace stay as
they are. Nothing the turn already did is rolled back: commits, created tasks and raised questions
stay. The transcript ends the turn with the row "Interrupted by *your name*".

- If messages are queued, they start the next turn right away. To steer the agent, write the
  message first, then press Interrupt. The button shows while the message box is empty; with text
  in it, the round button sends.
- Without queued messages, the run waits for your next message, as after a normal turn end.
- The next turn's input starts with "Your previous turn was interrupted by *your name*." so the
  agent knows why it stopped. A Dark Factory tool call that was still open (for example
  `ask_question`) returns as cancelled.
- The button interrupts the turn you see running. It only works while a turn is open: after the
  agent finished its turn but before it reports waiting (it pushes commits first), the page shows
  "No turn is running".
- An interrupted turn counts as a normal turn: it is no failure, uses no automatic resume and does
  not change the task's status by itself. It counts toward the run's turn budget.
- Exceptions: Interrupt sends a cancel notification (ACP `session/cancel`) and waits up to 5
  seconds for the harness to end the turn.
  - If the harness fails the cancel or does not answer within 5 seconds, the turn ends as an
    error, the run fails and the transcript shows no "Interrupted by" row.
  - If the answer is a provider rate-limit error, the turn and the run end as rate limited.
  - If the turn completed on its own as you pressed the button, it counts as an ordinary turn,
    without the row.
- It is best effort and not stored. If the turn ended just before, or the agent's runtime is
  reconnecting, the page shows "No turn is running" (or the turn simply continues) and nothing is
  sent later. Use **Stop run** if the agent does not react.

From the status menu in the details:

| Action | Effect |
| --- | --- |
| **Stop run** (also the button in the run row under *Runs*) | Ends the current run; the agent finalizes (pushes, snapshots) and the task waits for your next message. |
| **Mark done** | The task becomes `completed` and its pull request is marked ready for review (a background job, retried if the forge is down). Before it locks anything, the control plane asks the forge for the state of each subtask's pull request, and its open subtasks are closed with it, at every depth ([what happens to them](delegation.md#completing-with-open-subtasks)): a subtask in review without a pull request becomes `completed`, every other unfinished subtask is `cancelled` (its run stops and queued messages are discarded), a subtask whose pull request was merged on the forge becomes `completed`, one whose pull request was closed without a merge is `cancelled`, and one with an open pull request or without an answer stays open. When the closing would cancel subtasks or the forge gave no answer about one, a confirmation dialog lists them first and nothing changes until you accept it. Subtasks already `completed`, `failed` or `cancelled` do not change, and nothing below a subtask that stays open is touched. Open subtasks do not stop you, unlike the agent's `complete_task`. |
| **Cancel task** | Stops the run, discards queued messages and closes pending requests. The pull request stays as it is. A new message reopens the task. Its subtasks, and theirs, that are not done, failed or cancelled are cancelled the same way, each with its own audit entry; no wake-up message is queued inside the subtree, and the task's parent is woken. The agent of a task's parent can cancel it too with [`cancel_subtask`](delegation.md#cancel-a-subtask), with the same effects, but then the parent is not woken. |

The confirmation dialog of **Mark done** lists the subtasks the closing would cancel, with the
reason (unfinished, or its pull request was closed without a merge), and the subtasks whose pull
request the forge did not answer. Accepting closes them by their state at that moment, without
another question. A subtask whose pull request has no answer stays open: try again later, or
mark it done by hand.

All of them, and Interrupt (`run.interrupt`), are audited with your name and need the same permission.

The three-dot menu at the end of the task header holds the actions that are not status changes:

| Action | Effect |
| --- | --- |
| **Export** | Opens the [export warning](#export) and downloads the task as one zip archive. |
| **Reset workspace** | Deletes the task's volume (not possible while a run is active). Committed work and the WIP snapshot stay in Git; the next run clones again. Not offered for a chat or a read-only subtask, which have no volume; a request for one is refused. |
| **Delete** | Opens the [delete confirmation](#delete-a-task). Disabled with the reason when the task is not deletable. |

## Sidecar logs

While the task's current run has a pod with [sidecars](sidecars.md), the Overview of the task page
lists them after the properties, each with its state and restart count (desktop only). The section
starts collapsed, like **Runs**: its header shows the number of sidecars, and you open it to see the
rows. **Log** opens
the last 500 lines (at most 256 KiB) of that sidecar, without escape codes; **Refresh** loads them
again. The log is not followed and not stored: once the pod is gone, the section says **Logs are
gone with the sandbox.** Reload the page to update states and restart counts.

## When something fails

When an action or a partial load fails (for example removing a queued message of a task that no
longer exists, or a server error while selecting a task in the list), a toast appears in the
corner of the page with the status, the title and the reason, such as **404 Not found** and "The
task does not exist.". The page stays as it was: the region you acted on keeps its content, the
URL does not change and focus stays where it was. A toast stays until you dismiss it with its
**Dismiss** button or the next toast replaces it. A screen reader announces it. When the action
was in a dialog that stays open (a confirmation), the toast shows above the dialog and the dialog
stays open.

If the browser gets no answer at all, the toast says **Could not reach the server** and "Check your
connection and try again."; what you typed stays in the input. Live updates reconnect on their own
without a toast.

Forms that are not valid (an empty description in the composer) show their message in place, with
no toast. Opening a page by its URL, reloading it or going back to it shows the full error page
with the links **Home** and **Log out**.

## Delete a task

A board member deletes a task from the three-dot menu of its header: **Delete** opens the
confirmation "Delete `<KEY>`?". Delete is offered on every instance, whether or not a retention
period is set; it is disabled with the reason when the task is not deletable (a subtask still
running, a run not finished). A deletion by hand is independent of retention: it needs no period,
and [retention](#retention-and-keep) only adds automatic deletion on top.

The confirmation names what is removed and what stays, lists the whole subtree deleted with the
task, and says that it cannot be undone:

- **Removed:** transcript, messages, artifacts, workspace, description, completion summary, status
  line, PR body, and each run's detail text and summary.
- **Stays:** title, status, PR link, run numbers, outcomes and times, and usage. The task keeps its
  key, kind, project, persona, parent, base task and timestamps, and records when and by whom it
  was deleted.
- **Deleted with it:** every subtask at every depth is deleted in the same transaction, each with
  its own audit entry (`task.delete`). Deleting a subtask deletes its own subtree and leaves its
  parent.

**Export first** downloads the [export](#export) of the task before you delete; Delete stays
disabled until the download has finished, and an export that failed offers Export first again.

A deleted task's page shows a banner "Deleted on `<date>` by `<name>`; transcript, messages and
artifacts were removed." above its runs and usage, without transcript, message input, artifacts or
actions. Its content endpoints (live stream, messages, artifacts, artifact images, new exports)
answer `410 Gone`, as do its actions (rename, mark done, stop, cancel, reset workspace). In the
task list a deleted task appears only under the **Deleted** chip, with its final status and
deletion date; open rows and the project counters leave it out, and links to it (parent, subtasks,
dependencies, memory provenance) carry a "deleted" marker. A deleted task refuses changes: no
message, reopen, rename or run.

### Retention and Keep

When a retention period applies to the task's tree (its own or the instance default, see
[Project retention](setup.md#projects)), the details show a **Retention** block below the
properties. From 7 days before the due date it says "Will be deleted on `<date>`", but only when
the whole tree is closed and deletable. A subtask is never due on its own; it is deleted with its
tree (a subtask of a chat with the chat). **Keep** exempts the whole tree from automatic deletion:
the task that holds the exemption shows "Kept; not deleted automatically" with **Remove exemption**
to undo, and every other task of the kept tree names the holder ("Kept by `<KEY>`") and offers
**Keep**, which sets this task's own exemption. A kept task is still deletable by hand. The project
settings list the trees due in the next 7 days with their dates and a **Keep** button. The leader's
hourly scan deletes every due tree as the retention policy; a change that turns retention on or
shortens a period never deletes earlier than 7 days after the change, so the dates can be seen
first.

## Export

A board member downloads a task as one zip archive: **Export** in the three-dot menu of the task
header opens the warning (the archive may contain secrets, and no import is promised) and
**Download** saves `<KEY>.zip`; the endpoint is `/tasks/<KEY>/export` (for a chat,
`/chats/<KEY>/export`). The archive holds the task only, not its subtasks or other related tasks,
and a deleted task refuses the download (`410 Gone`).

| Entry | Content |
| --- | --- |
| `<KEY>/manifest.json` | The format (`dark-factory-task-export`) and its version (currently 1), the export time and the exporting board member, and the task's key, kind, title, description, persona, project, status, creation and close times, parent key, pull request link, and per run its number, outcome, start and end time and usage per model |
| `<KEY>/transcript.jsonl` | One line per transcript item in id order: id, run number, turn id, revision, kind, state, time, schema version and the stored payload unchanged; blobs stay `sha256` references |
| `<KEY>/conversation.md` | The readable conversation: your messages (visible text) and the agent's replies, grouped by run with author and time; interrupted items are marked "(interrupted)". Thoughts, hidden content (wake-up messages, instructions) and tool calls are only in `transcript.jsonl` |
| `<KEY>/artifacts/<name>` | Each artifact's bytes, the name unchanged |
| `<KEY>/blobs/<sha256>` | The binary blobs the transcript refers to (for example a pasted screenshot); `transcript.jsonl` carries their MIME type |

The download streams while the archive is built, so a large transcript does not load into
memory. Every item that existed when the export started is included, in the state it has when
it is read; items added later are not. If the task is deleted while the download runs, the
archive still completes; if a piece of content goes missing meanwhile, the download breaks off
instead of delivering an incomplete archive. A download that makes no progress for 10 minutes
(the client accepts no bytes) is aborted the same way — the archive breaks off and the export
counts as failed; a slow download that keeps reading is not cut off.

**Secrets:** the archive contains everything the transcript and the artifacts contain,
including secrets that were pasted or printed. Store it accordingly. Each export is audited
(`task.export`) with your name.

**No import:** the format is versioned (`version` in `manifest.json`), but there is no way to
read an archive back into Dark Factory.

## Where the work is

| Where | What |
| --- | --- |
| `factory/task/<KEY>` | Commits of the agent, pushed after every turn; a rebase is pushed with lease if the project's branch rewrite policy allows it ([details](existing-branches.md#rebase-with-lease)) |
| `factory/wip/<KEY>` | Snapshot of uncommitted files at the end of each run (secrets such as `.env` and keys excluded) |
| Draft pull request | Opened on the first commit ahead of the base branch; marked ready when the task completes. Forge failures are retried for an hour. A pull request that was opened outside the factory is *attached*: it is commented on but never changed ([details](existing-branches.md#attached-pull-requests)) |
| Task volume | Cache of the checkout between runs; deleted 7 days after the task closed or after 30 days without a run |
