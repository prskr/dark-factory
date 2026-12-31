---
title: Plan work in a chat
linkTitle: Chats
weight: 5
---

A **chat** is a conversation with one persona in one project. Use it to think a piece of work
through, ask about the code and hand the result to agents as tasks. A chat has no branch and no
pull request: it reads the repository, talks, and creates tasks for personas that write code.

## Start a chat

Open **Chats** in the navigation rail (on a phone, the middle entry of the bottom bar). The page shows
the project of the chat that was active last; the left column lists the projects with their number
of chats, then the chats of the selected project.

1. Choose **New chat** (the header button, or the round button on a phone).
2. The dialog shows the project (fixed), a message field and a persona picker. The picker lists
   every persona with its harness, model and description.
3. Write the first message and send. The chat gets the next key of the project, `DF-25-CHAT`: it
   shares the number counter with the tasks, so `DF-25-CHAT` and `DF-26` never clash.

The first message is yours, unchanged. The persona sets the **topic** of the chat in its first reply
(until then the list shows the start of your message in italics and
`<persona> sets the topic when the run starts`). While the [factory minion](factory-minion.md) is
on, it writes the topic from your first message instead, and the persona is not asked for one. You
can rename the topic in the details (**Overview**, **Topic**); a name you set is not replaced by
the persona later. The rename has a button **Generate topic from the first message** inside the
field, at its right end. It puts a suggestion into the field; it is stored only when you save it.
The button is disabled while the minion is off, and a failed call shows "The factory minion could
not write a topic. Try again." under the field.

A persona can have any number of chats in a project; agents cannot start chats.

## The chat list

Each entry shows the persona, the time of the last activity, the topic and the last message. The
status shows as a badge, except for an idle chat (`waiting`): after a reply it has no badge.

A chat that **needs you** (it has an open approval request) is listed first and carries an orange dot
instead of a badge; its project in the project list carries the dot as well. The other chats follow
by last activity, newest first. Answer the request on the chat's timeline or in
[Requests](requests.md); its link opens the chat page.

From 768 px the left column collapses to a strip with one avatar per persona that has a chat in the
project. An avatar opens the persona's chat that needs you, otherwise its most recently active chat.
The details column on the right collapses to a strip as on the task page. Both choices are
remembered in this browser. When you open a chat from the list with the keyboard, focus moves to
the chat's header, which a screen reader reads as the key and the topic. A failed action shows a
toast; see [When something fails](tasks.md#when-something-fails).

## Talk to the persona

The center shows the transcript, rendered like a task's (tool call groups, thinking rows and tool
details included, see [Reading the transcript](tasks.md#reading-the-transcript)), and the message
box. Messages reach the
persona at the next turn boundary; **Stop** (in the run card of the details) stops the active run
and the message box offers **Interrupt** while a turn runs. A chat has no **Cancel** and no **Mark
done**: it is never completed.

A chat run differs from a task run:

- **Read-only checkout.** The workspace is the project's base branch, reset to the remote base
  branch at the start of every run. Edits and untracked files of an earlier run are gone, and the
  Git proxy rejects every push of a chat run (`df:read-only`). There is no task branch, no WIP
  branch and no pull request.
- **No volume.** A chat has no PersistentVolumeClaim. `/data` of its sandbox is scratch space on
  the node's disk that ends with the pod, limited by `sandbox.readOnlyDataSizeLimit` (default
  `10Gi`; a pod above it is evicted). A run starts without waiting for storage, and clones the
  repository again when it starts in a new pod. A run that starts within the keep-alive window of
  the run before reuses its pod.
- **The session is restored.** When a run ends, the runtime packs the files of the harness session
  and the control plane stores them with the chat. The next run restores them into its fresh home
  directory before the harness starts and resumes the session, so the conversation continues with
  its full history. What the control plane stores is the harness session of the last run only, up
  to 8 MiB compressed; the files in your repository checkout are not part of it. Between runs you
  lose the checkout (it is cloned again), files the agent wrote outside the session directories,
  and everything in `/tmp`.
- **Chat instructions.** The persona's system prompt is followed by fixed instructions that say
  this: it talks to a board member, the checkout is read-only, work that needs a branch goes into
  tasks, what later runs need belongs in [memory](agent-memory.md) (`remember`), and the chat is
  never completed. A chat run that started while memory was off for the project gets the
  instructions without the memory clause, because it has no memory tools.
- **Tools.** A chat run is offered `set_task_title`, `report_progress`, `create_task`,
  `list_personas`, `send_message`, `cancel_subtask` (for the tasks the chat created),
  `ask_question`, `answer_question`, `request_approval`,
  `list_issues`, `create_issue`, `search_history`, the [memory](agent-memory.md) tools `remember`,
  `recall` and `forget` (not when memory was off for the project at the start of the run), the
  [job tools](../architecture/agent-runs.md#jobs) `run_job` and `cancel_job` and the
  [artifact](artifacts.md) tools ([issue tools](#file-and-list-issues) are offered in chats only).
  It is not offered `complete_task`, `update_pull_request`, `comment_on_issue` and the pull request
  tools; a call to one is answered with an error and changes nothing.
- **Questions.** The persona asks with `ask_question` when you should choose or decide
  (see [question kinds](requests.md#question-kinds)). The question card appears on the chat
  timeline and in the Requests inbox, and the chat needs you until it is answered. A message you
  write in the chat is delivered but does not answer or close the question. A subtask of a chat
  asks the chat by default and the persona answers with `answer_question` (see
  [questions to the parent](requests.md#questions-to-the-parent-task)). Archiving a chat closes
  its pending questions with the reason `chat-archived` and readdresses the questions of its
  subtasks to the humans; only a pending approval request still blocks archiving.
- **Context.** When a run cannot resume the harness session of the run before and starts a new one
  with the summary of the transcript, the transcript shows a **context_compacted** notice (a bot
  icon, one line). Expand it to read the summary the session started with: the title and description,
  your messages, the agent's messages and one line per tool call with its command, paths or search
  pattern; the calls of the last two turns also show their output, cut short. When the summary was
  cut to its size cap, a line after the header says how many older entries are left out. The agent
  gets the summary in a block marked as background, not as a new request; the notice shows the
  summary without that frame. In a project with the
  [minion strategy](factory-minion.md#continuation-summaries) the notice starts with the section
  **Summary of earlier runs (factory minion)**, the stored summary, followed by **Recent activity**,
  the entries in the form above; until a stored summary exists it shows the mechanical one. Tasks show the same
  notice. A chat run starts with the summary when it has no stored session: the first run after an
  upgrade from a version with chat volumes, a run before it lost its pod or its sandbox before its
  files were reported (the session is stored only when a run ends), a session over 8 MiB, or an
  archive that could not be restored. The runtime then adds a notice with the reason
  (`harness.session_restore_failed`, `harness.session_state_too_large`,
  `harness.session_state_skipped`).

## File and list issues

Ask the persona what is open, or to file an issue. Both tools act on the project's own repository
only; there is no repository argument.

- `list_issues` returns the issues (never pull requests) with number, state, title, labels, URL and
  the first 200 characters of the body. Filters: `state` (`open` by default, `closed`, `all`),
  `labels` (all must match) and `query`, a literal text searched in titles and bodies (quotes in it
  are dropped, search qualifiers have no effect). `limit` is 30 by default and at most 100. The
  result carries `next_cursor` for the next page and `truncated` when more issues match than were
  returned. Titles and bodies come from other people and are untrusted input for the agent.
- `create_issue` posts nothing. It raises a [`create-issue` request](requests.md) with the exact
  title, body and labels and returns at once; the agent keeps working.

The request card shows the title in bold, the labels and the body in one box with two tabs:
**Preview** (rendered as the forge shows it, selected first) and **Markdown** (the stored text,
for link targets and HTML comments that rendering hides). Raw HTML in the body is shown as text. The
text of a request cannot change; to change it the agent raises a new request. The comment field
(**Note to the agent on denial**) is sent with a denial, in the decision message to the agent,
and never goes to the issue.

- **Approve** creates the issue from the stored text. The agent gets the decision message with the
  title, and when the forge answered, a second message with the issue number and URL, or the
  forge's error (for example a label the repository does not have). The decided card shows
  "Approved by *name* · created issue #N" with the number linked to the issue.
- **Deny** creates nothing; the agent gets the usual decision message with your note.
- The forge is called after the decision is stored. A rate limit or an unreachable forge is retried
  for up to an hour; if it still fails then, the last error is reported like any other: the agent
  gets it in a message and the approved card says "Approved by *name* · the issue could not be
  created: *error*". No issue number is recorded then; if the forge created the issue before the
  connection failed, it exists without being reported. The agent can raise a new request, which can
  then duplicate such an issue. A duplicate can also appear when an automatic retry follows a lost
  forge answer, even if that retry succeeds and the card reports one issue.

The agent links the new issue to a task by passing its number to `create_task` with `issue`
([Delegation](delegation.md#link-an-issue)).

## Memory

A chat run gets the [memory block](agent-memory.md#what-a-run-gets) of its project and persona in
its first prompt, and its agent can use `remember`, `recall` and `forget`, with the same limits and
protection as a task run. A project memory written in a chat reaches the next run of every persona
of the project. The chat page shows the same **Memory** section in the run details as the task
page, and the Memory tab can undo the memory changes of a chat run.

## Delegate work

The persona hands work to other personas with `create_task`; the created tasks have the chat as
their parent ([Delegation](delegation.md)). The transcript shows each call as
`Created DF-20 · <title> · <persona>`. The **Subtasks** tab of the details lists the direct subtasks with their
status and "0 of 2 done", and the task details show the chat as the parent
(`DF-12-CHAT · Linus · Task dependencies plan`, linked to the chat). When a subtask ends, the chat
is woken with a message, as a task parent is.

## Artifacts

A chat's [artifacts](artifacts.md) are in the **Artifacts** tab, one card each, scrolling below the
tab bar. A Markdown artifact opens next to the transcript from its row in the transcript or from
its card; drag the divider to resize the two parts. On a phone the artifact opens full screen with a
way back to the chat.

## Archive a chat

A finished conversation is archived, not completed. **Archive** (in the details next to the
status) records who and when, keeps the chat's status and takes it out of the list. It is not
possible while the chat is `queued` or `running`, or has an open approval request: the button is
disabled and says why.

- **A run in its keep-alive window is released.** If the agent still waits for your next message,
  archiving ends that run and frees its chat slot, as an expired keep-alive does. The run reports
  its session files when it ends, so they are stored and a later unarchive resumes the session.
  Archiving keeps the status, but a message queued while the chat is archived (a finished subtask,
  for example) changes it: an archived chat whose idle run is still connected shows `running` until
  the released run ends, then `queued`. No run starts until you unarchive it, and that run starts a
  new sandbox.
- **Subtasks are not touched.** A running subtask keeps running. When one ends, its message is
  still queued on the archived chat, but no run starts.
- **An archived chat takes no messages from you.** Its page shows **Unarchive** in place of the
  message box.
- **Unarchive** clears the record. If messages wait, the chat becomes `queued` and a run delivers
  them.
- **Delete** (in the archive modal, see below) removes an archived chat like a closed task:
  transcript, messages, artifacts, workspace and each run's detail text and summary are removed;
  topic, persona, key, run numbers, outcomes and times, and usage stay as a tombstone, so the
  parent links of its subtasks stay valid. A chat that is not archived offers no Delete; archive
  it first.

**Archived chats** at the end of the list opens the archive of the project: a searchable list (topic,
persona and messages) with persona, topic, key, last message, number of artifacts and archive
date. Next to the count a toggle switches between **Archived** and **Deleted**; on **Deleted** the
title reads "Deleted chats" and the list shows the project's deleted chats with persona, key and
deletion date, each opening its deleted chat page; the search there covers topic and persona only,
not messages, because a deleted chat's content is no longer served. Selecting an archived chat
turns the list into a sidebar next to the chat's **Transcript** (read-only) and **Artifacts**
(cards, several per row; opening one shows it rendered, with a way back to the cards), with a
three-dot menu holding **Unarchive**, **Export** and **Delete**. A deleted chat has no pane in the
modal: its tabs answer `410 Gone`, like every other content route of a deleted chat.
**Unarchive** closes the modal and opens the chat. **Delete** is disabled with the reason when the
chat is not deletable; otherwise it opens the confirmation "Delete `<KEY>`?", which names what is
removed and what stays, lists the chat's subtasks under "Deleted with it" (absent when the chat
has none), says that it cannot be undone, and offers **Export first** (downloads `<KEY>.zip`
before you delete). The deletion takes the whole subtree: every subtask of the chat at
every depth is deleted with it, each with its own audit entry. A deleted chat leaves the archived
list and appears under **Deleted**. A deleted chat's page shows its topic, persona, key, archive
date and the banner "Deleted on `<date>` by `<name>`; transcript, messages and artifacts were
removed.", without actions; its actions (rename, stop, archive, unarchive) answer `410 Gone`. The
stored session state of an archived chat stays, whatever `volumes.retainAfterCloseSeconds` says:
that setting only concerns task volumes.

## Export

A board member downloads a chat as one zip archive: **Export** in the three-dot menu of the chat
header (or of a selected chat in the archive modal) opens the warning and **Download** saves
`<KEY>.zip`; the endpoint is `/chats/<KEY>/export`. The layout is the
[export of a task](tasks.md#export): `manifest.json` with the chat's fields and runs,
`transcript.jsonl` with every transcript item, the readable `conversation.md`, the artifacts under
`artifacts/` and the blobs under `blobs/`. The archive may contain secrets from the transcript,
and no import is promised. A deleted chat refuses the download (`410 Gone`); a download that makes
no progress for 10 minutes is aborted, as for a task.

## Limits

Chat runs count against `runs.maxConcurrentChats` (default 2), not against `runs.maxConcurrent`: a
chat does not wait behind long task runs. After a turn the run waits `runs.chatKeepAliveSeconds`
(default 1800, 30 minutes) for your next message, in the same pod, before the control plane
releases it; `runs.keepAliveSeconds` stays for every other task. The window is bounded by
`runs.maxWallClockSeconds`, which counts idle time. When a chat is queued and both chat slots are
taken, the chat run that has been idle the longest after a turn is released. A chat run that waits
for a [job](../architecture/agent-runs.md#jobs) is not idle: it keeps its slot and is not released
until the job has ended. The released chat keeps its status and the next message starts a new run,
which resumes the harness session from the stored files. See the
[configuration reference](../reference/agent-channel/configuration.md).
