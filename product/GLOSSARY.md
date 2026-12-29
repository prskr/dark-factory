# Dark Factory

A single-tenant control plane that delegates tasks to coding agents running in Kubernetes sandboxes and lets humans follow and steer their work.

## Language

### Tasks

**Completion**:
The agent's declaration that its work on a task is finished for now; the task then waits for review, except a read-only subtask, or a subtask that is no top-level task, has no pull request, never pushed the branch created for it and is no other task's **Base task**: these are Done at once (or queued again when a message for them is waiting). A task can complete several times.
_Avoid_: Done, finished

**Done**:
The final state of a task whose pull request was merged, that a board member marked done, of a subtask whose Completion makes it Done at once (see **Completion**) and that has no message waiting, or of a subtask in review without a pull request whose parent task, or a task above it, became Done by a merge or by a board member.
_Avoid_: Completed, merged

**Closed task**:
A task in `completed`, `cancelled` or `failed`. Only a closed task can be deleted, and a retention period counts from its closed time; a chat is deletable once it is archived.
_Avoid_: Finished task, ended task

**Closed time**:
The time a task entered `completed`, `cancelled` or `failed` — a chat: the time it was archived — set again on every re-entry and cleared when the task leaves that state. A retention period counts from the closed time, not from the last update.
_Avoid_: Completion time, last update

**Parent task**:
The task another task reports to: it is woken whenever that task ends or stalls, except when its own agent cancelled it, and receives its escalated questions.
_Avoid_: Creator, owner, supervisor

**Stall**:
The agent of a task with a parent task ends its turn without a Completion, and nothing else will continue the task: no message or request is open, no human is involved, and it has no open subtask. The parent's agent is told of the first two stalls in a row; after the third a human has to look.
_Avoid_: Stop (a human's request), stopped subtask, hang, idle

**Question**:
A request from an agent for a decision, of one question kind, addressed to its parent task's agent or to a human. Answering it only delivers the structured answer to the asking agent. A question to a parent task that has reached a final state, or to an archived chat, goes to a human instead.
_Avoid_: Escalation request, query, ask

**Question kind**:
What answer a question takes: single choice (one option, or Other), multiple choice (several options within limits, Other counting as one) or text (a free Markdown answer). A choice question may also allow an Other answer in the answerer's own words.
_Avoid_: Question type, answer type

**Option**:
One answer a choice question offers, with an id chosen by the asking agent and a label shown to the answerer.
_Avoid_: Suggested answer, choice, alternative

**Subtask**:
A task whose parent task is set and belongs to the same project.
_Avoid_: Child task, sub-task

**Delegated task**:
A task in a linked project whose parent task is in the project that links to it, created when a board member approves an agent's request for it. Its parent is woken by it, as by a subtask, but does not wait for it or merge its work.
_Avoid_: Cross-project subtask, remote task, sub-project task

**Read-only subtask**:
A subtask that works in a read-only checkout of its base task's branch: it holds no branch, gets no pull request of its own and can't push. Its purpose, such as a review or research, comes from its prompt.
_Avoid_: Review task, read-only task, reviewer task

**Top-level task**:
A task without a parent task in its own project, or whose parent task is a chat. A subtask of a chat and a delegated task are top-level tasks.
_Avoid_: Root task, parent-less task

**Needs you**:
A task or chat waits for a human. A task needs you when its agent waits for a message or ran into a limit, a blocking question or approval went unanswered, or its pull request is in review and no agent may merge it. A chat needs you while one of its requests waits for a decision.
_Avoid_: Waiting (a status), needs me, action required

**Routine**:
A schedule that creates a new task with a fixed persona and prompt in a project each time it fires, unless the task from its previous firing is still open.
_Avoid_: Cron job, scheduled task, recurring task

**Base task**:
The task whose branch another task's branch starts from, so that task's workspace contains the base task's work.
_Avoid_: Source task, upstream task

**Dependency**:
A condition under which a task may start for the first time: another task of the same project reaching its first Completion, or reaching Done.
_Avoid_: Blocker, blocked by, prerequisite

**Delegation**:
An agent handing part of its work to another persona by creating a task whose parent task is its own: a subtask in its own project, or a delegated task in a linked project.
_Avoid_: Sub-agent, hand-off

**Deleted task**:
A task that a board member or the retention policy deleted. Its transcript, messages, artifacts and other content are no longer served and are purged; it takes no messages, runs or changes, and it keeps its identity as a tombstone, so every reference to it stays valid.
_Avoid_: Removed task, erased task

**Tombstone**:
What a deleted task keeps in place of its content: key, kind, project, persona, status, title, branch, pull request link, parent and timestamps, and who deleted it and when. Its runs keep their number, state, outcome and timestamps.
_Avoid_: Stub, placeholder, ghost

**Retention period**:
How long a closed task or archived chat is kept before the retention policy deletes it automatically: an instance-wide period that a project overrides with its own period or with *never*; off by default, and a change never deletes earlier than 7 days after it. Automatic deletion looks at whole trees, counted from the task that has no parent task: a tree is due when that task is due, every task in it is closed and none is kept. A subtask is never due on its own; it is deleted with its tree — a subtask of a chat with the chat.
_Avoid_: Retention time, TTL, expiry

**Keep**:
A board member's exemption of a task from automatic deletion (the button **Keep**, **Remove exemption** to undo). It keeps the task's whole tree; only the task that holds the exemption offers to remove it, and a kept task is still deletable by hand.
_Avoid_: Freeze, protect, retention lock

### Branches

**Task branch**:
The one branch a task commits to: a branch created for the task, or an existing branch the task was started from. At most one open task holds a given branch.
_Avoid_: Work branch, feature branch

**Branch rewrite policy**:
A project's rule whether agents may rewrite already pushed history of their task branches: never, or only when nobody else pushed in the meantime.
_Avoid_: Force-push policy, rebase policy

**Base branch**:
The branch a project's task branches start from and its pull requests target, set per project. A task can target a different one, such as the base of its attached pull request. Repository configuration is read from the project's base branch.
_Avoid_: Default branch, main branch, target branch (and not to be confused with a base task)

**Revision**:
A point in a project's repository history to read files at: a branch, a tag or a commit. Reading at a branch or tag reads its current commit, and the answer names that commit.
_Avoid_: Ref, version, HEAD

**Attached pull request**:
An open pull request someone else created for an existing branch that a task was started from. The task works on it and is Done when it is merged, but never changes its title, description or draft state.
_Avoid_: Foreign PR, linked PR, adopted PR

### Chats

**Chat**:
A conversation of a human with one persona in one project. Its agent can create tasks and is then their parent task. A persona can have several chats in a project.
_Avoid_: Conversation, session, thread

**Topic**:
The title of a chat, set by its agent in the first run and renamable by a human.
_Avoid_: Chat title, subject

**Archived chat**:
A chat a human set aside: read-only and without runs until a human unarchives it. Its subtasks go on.
_Avoid_: Closed chat, completed chat

**Deleted chat**:
A chat that was deleted, from the archive modal or automatically after its retention period. Its transcript, messages and artifacts are no longer served; it keeps its topic, persona, key, runs and usage as a tombstone, and its page shows the deleted view without actions.
_Avoid_: Removed chat, erased chat

### Projects

**Protected path**:
A repository path whose content agents can read but may not change in what they push.
_Avoid_: Read-only path, locked path

**Project link**:
A board member's grant from one project to another project of the instance: agents of the first may read the other's repository, may delegate tasks to it, or both. A link is one-way and is never followed further to the projects the other project links to.
_Avoid_: Sub-project, project dependency, related project

**Hidden path**:
A repository path of a project whose content agents do not get in their workspace. Every hidden path is also a protected path. Its content can still reach the agent through the repository history.
_Avoid_: Protected path, secret path, excluded path, private file

**Project link**:
A board member's decision that one project may use another project of the same instance, with flags for what it may do. With "read", every run of the linking project gets a read-only clone of the linked project's repository. Links are not transitive.
_Avoid_: Repo link, sub-repo, dependency, related repository

**Linked project**:
The project a project link points to, seen from the linking project.
_Avoid_: Sub-project, child project

### Images

**Project image**:
The container image a project's sandboxes run: an image a human named, the result of the project's latest image build, or the default image.
_Avoid_: Custom image, sandbox image, base image

**Default image**:
The project image an operator sets for the whole instance, used by every project that names no image and doesn't build one.
_Avoid_: Fallback image, base image

**Harness image**:
The image that brings one harness's programs and everything they need to start, down to the C runtime, into a run's sandbox. It is mounted read-only next to the project image and takes no libraries or language runtime from it.
_Avoid_: Harness container, agent image

**Image build**:
Building a project image from the build context at the current commit of the project's base branch, on a human's request. While a project's latest image build that wasn't cancelled hasn't succeeded, its runs don't start; a cancelled build leaves the project image as it was.
_Avoid_: Image rebuild, Docker build

**Build context**:
The files under `.dark-factory/` in a project's repository that an image build uses, including its Containerfile.
_Avoid_: Docker context, Dockerfile directory

**Build retention**:
Deleting the log and the image of a replaced image build some time after it finished. A project's latest successful build, its latest finished build and every image a run still uses are kept; the build itself stays in the project's build list.
_Avoid_: Build cleanup, image pruning, garbage collection

**Push Secret**:
The push credential an operator gives an instance for its image builds, kept in the build namespace: the pusher of a build pod pushes built images with it, and build retention deletes replaced images with it. Only the pusher mounts it; the control plane reads it by name and never any other Secret there.
_Avoid_: Registry credential, push token, docker config Secret

**Sidecar**:
A service container an admin defines for a project, which runs next to the agent in every task run's sandbox and keeps no state from one run to the next, for example a browser or a database.
_Avoid_: Service container, helper container, side service

**Shared directory**:
The directory at `/var/factory/shared` that the agent and the sidecars which opt in can both read and write during a run.
_Avoid_: Shared volume, exchange directory

**Lifecycle hook**:
A shell command a board member sets for a project, which the runtime runs with the agent's rights at a fixed point of a run: `workspace-init` (once per workspace), `run-start` (before the agent starts) or `run-end` (after the agent stopped, before the work is saved).
_Avoid_: Setup script, init script, workspace hook

**Commit hook**:
A shell command a board member sets for a project, which runs when the agent makes a Git commit (`pre-commit`, `prepare-commit-msg` or `commit-msg`) and can refuse the commit. It gives the agent feedback; CI and push checks enforce.
_Avoid_: Git hook (names the hooks Git itself finds in a repository), pre-commit hook (one type only)

**File entry**:
A repository file or directory that a sidecar mounts read-only, read from the project's base branch when a run starts.
_Avoid_: Config file mount

### Runs

**Run**:
One sandbox session in which an agent works on a task, from start until it finishes, is stopped or runs out of budget. A task can have many runs.
_Avoid_: Session, execution

**Starting**:
A task or chat whose run has not begun its first turn: its sandbox is being created, its runtime connects, or its workspace is prepared. People see it in place of the status running; it is not a status of its own.
_Avoid_: Restarting (it is starting again), pending, provisioning

**Infrastructure failure**:
The end of a run for a reason outside the agent's work: its sandbox could not be created, did not connect or was lost. The task starts again by itself a limited number of times. A run that found no capacity is not one; it is tried again without a limit.
_Avoid_: Crash, sandbox error

**Session snapshot**:
The harness session of a task with a read-only workspace (a chat, a read-only subtask), stored when a run ends and restored into the next run's home, so the conversation continues across runs. It is deleted with the task.
_Avoid_: Session cache, session backup

**Turn**:
One exchange within a run: the agent receives one or more messages as a single input and works until it waits for the next input.
_Avoid_: Round, step, prompt

**Message**:
Input for a task's agent, written by a human or a system principal. Messages waiting for the same turn reach the agent together.
_Avoid_: Prompt, comment, chat message

**Job**:
A long command an agent starts in its run's sandbox that keeps running after the agent's turn ends. The agent gets a message when it ends; it ends with its run at the latest.
_Avoid_: Background task, background process (a minion job and a forge's CI job are other things)

**Interrupt**:
Ending the current turn early on a human's request. The run stays alive and the next message continues it.
_Avoid_: Stop, cancel, abort

**Session mode**:
How a harness lets the agent work in a session, for example `plan` (propose, do not edit) or `build`. It is an instruction to the agent, not a guarantee: a plan-mode run can still change files.
_Avoid_: Agent mode, permission mode

**Session option**:
A setting a harness reports for one run's session, such as its reasoning effort or its session mode, with the values it allows. A run starts with its persona's values, replaced by those a board member chose for the task; a board member can change one during a run, between turns. What each value means is the harness's.
_Avoid_: Config option, setting, parameter

**Stop**:
Ending a run early on a human's request. The agent's work so far is kept and the task waits for the next message.
_Avoid_: Cancel, interrupt, kill

**Cancel**:
Ending a task for good, on a human's request, by the agent of its parent task if it is a subtask, or because a task above it was cancelled or became Done while this one was unfinished or its pull request was closed without a merge: its run stops and undelivered messages are discarded.
_Avoid_: Stop, abort, delete

### Messages

**Composer**:
The box in which a board member writes to an agent: a message on a task or chat, the first message of a new chat, or the description of a new task. On the page of a task or chat it is called the message box.
_Avoid_: Prompt box, message editor

### Transcript

**Transcript**:
The ordered history of one task across all its runs.
_Avoid_: Log, session, chat history

**Transcript item**:
One entry of a transcript as people read it: a user message, an agent message, a thought, a tool call with its result, a plan, a notice, the start or end of a turn, or a forge or factory activity. An item that stopped before it was finished, because its turn or run ended early, is marked interrupted.
_Avoid_: Message (that is input for the agent), row, chunk

**Transcript event**:
One piece of a transcript as the agent runtime sends it, for example one chunk of agent text or one update of a tool call. The control plane builds transcript items from them and does not keep them.
_Avoid_: Transcript item, message, row

**Continuation summary**:
A text built from a task's transcript that starts a new agent session when the earlier one cannot be continued. It is background for the agent, never a request. A project chooses how it is written: mechanically from the transcript (the default) or by the factory minion.
_Avoid_: Compaction, context, handover, recap

**Notice**:
A transcript item that reports something that is not model output: the agent runtime reports, for example, a diverged task branch, and the control plane writes one when a run ends with items unfinished or by an infrastructure failure (`run.ended`, "Sandbox lost: ...").
_Avoid_: System event, warning

**Forge activity**:
A transcript item in which the control plane records that the task's work reached the forge: a task-branch push (accepted, rejected, or failed at the forge), a pull request opened, or a pull request marked ready for review. It is shown to humans only, never to the agent.
_Avoid_: System event, Git event, notice

### Results

**Artifact**:
A named file that belongs to one task (chats included), written by its agent for humans or for related tasks. It is either text, such as a Markdown document, or an image, such as a screenshot of the running app.
_Avoid_: Attachment, document, upload

### Pull request feedback

**PR comment**:
A top-level comment in the conversation of a pull request, not anchored to any line of the change.
_Avoid_: Issue comment, conversation comment

**Review**:
One submitted batch of feedback on a pull request with a verdict (approve, request changes, or comment) and an optional body.
_Avoid_: Approval, code review

**Review comment**:
A comment anchored to a file and line of a pull request's change, belonging to a review.
_Avoid_: Inline comment, line comment

**Review thread**:
A review comment together with its replies; it can be resolved.
_Avoid_: Conversation, discussion

### Personas

**Persona**:
A role an agent takes on in every project: its instructions, harness, model, default session options (reasoning effort, session mode) and persona identity. Every task, chat and routine has exactly one.
_Avoid_: Agent profile, bot, role

**Reasoning effort**:
How hard a model thinks before it answers, for the models that support it. For a run it is a session option: the persona's value as default, which a board member can change for a task, and the harness offers the values. For the factory minion it is an optional value of the minion setting that the gateway sends unchanged to the model. Empty means the harness or model decides.
_Avoid_: Thinking budget, thinking level, effort level, thinking effort

**Persona identity**:
Who a persona appears as: its handle, display name, commit email and avatar. Every commit an agent makes carries its persona's identity, and no two personas share a commit email.
_Avoid_: Commit identity, bot identity, Git user

**Handle**:
The short, unique name that identifies a persona to humans and agents, for example when delegating.
_Avoid_: Persona name, username, slug

**Signing key**:
The key Dark Factory signs a persona's commits with. Each persona has its own, and it never enters a sandbox.
_Avoid_: GPG key, commit key, bot key

### Skills

**Skill**:
Markdown instructions with a name and a description that an agent loads when it needs them, plus optional supporting text files. A board member creates and edits instance skills, every save makes a new version, and a persona or a project gets them by assignment. Skills in the repository are not skills of Dark Factory.
_Avoid_: Prompt, playbook entry, plugin

**Built-in skill**:
A skill that ships with Dark Factory, versioned with the release and read-only. `dark-factory-basics` and `dark-factory-memory` are built-in skills and reach every run.
_Avoid_: Default skill, system skill

**Memory**:
A short text (summary and plain-text content) that agents or board members store for a project, in the project scope or in the scope of one persona. Every run of the scope gets the memories at its start as a hint, not an instruction. A memory records who wrote it and keeps its history.
_Avoid_: Note, fact, learning, knowledge

**Pinned memory**:
A memory a board member marked as reviewed. Every run of its scope reads it in full at its start.
_Avoid_: Starred memory, approved memory

**Protected memory**:
A memory that is pinned or that a human created or last changed. Agents cannot replace or delete it.
_Avoid_: Locked memory, read-only memory

**Skill snapshot**:
The skills a run got, stored when its first `Assign` is built and repeated on every reconnect, so editing or deleting a skill changes nothing for a run that has started. It is deleted when the run ends.
_Avoid_: Skill cache, skill copy

**Skill directory**:
The directory below the harness's `HOME` that the runtime owns and rewrites at the start of every run with the skills of the run. Each harness reads skills from its own directory.
_Avoid_: Skill folder, skills path

### Authors

**System principal**:
Dark Factory itself as the author of a prompt sent to the agent, such as the task assignment or a routed webhook.
_Avoid_: System event

### Integrations

**Lifecycle event**:
A notification that something happened to a task's sandbox or volume, such as a sandbox being provisioned or destroyed, sent by Dark Factory to external systems after the fact. It never influences the run.
_Avoid_: Webhook, hook, outgoing webhook

**Event subscription**:
A receiver URL registered for lifecycle events, either for the whole instance or for one project.
_Avoid_: Webhook, hook, endpoint

**Webhook**:
An HTTP request a forge sends to Dark Factory. Notifications Dark Factory sends are lifecycle events, never webhooks.
_Avoid_: Incoming webhook, forge event

**Webhook secret**:
The shared secret Dark Factory checks webhooks against: the key a forge signs them with (HMAC), or, for a forge that signs nothing, the static credential it sends (a token or Basic auth). There is one per forge plugin, shared by every repository that plugin serves.
_Avoid_: HMAC key, webhook token, signing key (that names the key the control plane signs the webhook receiver's tokens with, `webhookReceiver.signingKey`)

**Webhook receiver**:
An optional, separately deployed component that is the only public endpoint for webhooks, so the control plane needs no inbound internet exposure. It checks each webhook's signature, keeps the event in its spool and streams it to the control plane once the control plane connects. Only forge plugins that opt in are routed through it.
_Avoid_: Webhook proxy, webhook gateway, "the edge" as a noun ("edge" as an adjective, as in ADR-0074's title, is fine)

**Spool**:
The receiver's on-disk queue of webhooks that the control plane has not yet confirmed. An event leaves the spool when the control plane confirms it or when a retention limit drops it.
_Avoid_: Buffer, inbox, webhook queue

### Network

**Egress rule**:
A board member's decision about which external hosts sandboxes may reach. It is either an allow rule or a deny rule.
_Avoid_: Allowlist entry, firewall rule

**Allow rule**:
An egress rule that lets the runs within its scope (instance, project or task) connect to a host.
_Avoid_: Allowlist entry, grant, whitelist

**Deny rule**:
An instance-wide egress rule naming a host that will never be allowed, so no network access request is raised for it. An allow rule still lets a connection through.
_Avoid_: Silencer, blocklist, blacklist, mute

### Models

**Model provider**:
An upstream model service together with the one credential Dark Factory uses for it. Two accounts at the same service are two model providers. A persona uses exactly one.
_Avoid_: Connection, provider account, LLM backend

**Provider kind**:
The dialect a model provider speaks next to its wire API: `generic` (the plain wire format, the default) or `mistral` (Mistral's own chat dialect). The harness configuration follows it, and a provider of kind `mistral` offers only OpenAI Chat Completions.
_Avoid_: Provider type, provider mode, provider flavor

**Factory minion**:
The control plane's own optional model call: no tools, one text answer, off until a board member selects one model of a model provider. It writes task titles, persona descriptions, skill descriptions and, where a project chooses it, continuation summaries. Its calls go through the gateway and count as usage.
_Avoid_: Assistant, helper agent, summarizer

**Minion job**:
One kind of work the factory minion does (`task-title`, `persona-description`, `skill-description`, `continuation-summary`), with a fixed prompt, input cap and output rule. The usage records name the job.
_Avoid_: Minion task, minion request

### Secrets

**Secret store**:
Where Dark Factory keeps secret values that an operator provides or that Dark Factory generates once, such as forge tokens, webhook secrets and signing keys. An instance uses the built-in Kubernetes secret store and any number of secret store plugins at the same time; a secret reference's scheme says which one holds the value.
_Avoid_: Vault, keystore, secret backend

**Default secret store**:
The one secret store of an instance that holds the secrets Dark Factory generates without an operator-given secret reference, such as persona signing keys. Without other configuration it is the Kubernetes secret store.
_Avoid_: Primary secret store, generated store

**Secret store plugin**:
A secret store delivered as a plugin, which can be maintained outside Dark Factory, that keeps the values in an external system such as OpenBao or Azure Key Vault. It holds its own login to that system and is trusted with every secret stored through it.
_Avoid_: Secret backend plugin, vault plugin

**Secret reference**:
The name of one secret value in a secret store. It says which secret store holds the value and where in that store, and never holds the value itself.
_Avoid_: Secret key ref, secret name and key, secret path

**Credential reference**:
A named credential that board members manage, so that projects, model providers and MCP servers can use it by its name. Its credential kind says what it holds; it never holds a secret value itself.
_Avoid_: Credential, secret, credential ref

**Credential kind**:
What a credential reference stands for, and so how it yields the token Dark Factory acts with: a fixed token, a GitHub App whose tokens are minted, or an OAuth client with its grant. Each user of credentials accepts only some kinds; model providers accept fixed tokens only, MCP servers fixed tokens and OAuth clients issued for that server.
_Avoid_: Auth mode, auth scheme (that is how the token is written into a request), credential type, auth method

**Forge credential**:
The credential reference a project acts on its forge with, both for forge calls and for Git. The forge sees every action as the account behind it, the bot.
_Avoid_: Forge token, PAT, bot token

**Fixed token**:
A token kept in a secret store and used as it is until someone replaces it, such as a personal access token.
_Avoid_: Static token, PAT (a fixed token need not be one)

**Minted token**:
A short-lived token Dark Factory obtains on demand from the forge with a GitHub App's private key. It is kept only in memory and obtained again before its renewal margin is reached.
_Avoid_: Installation token (GitHub's name for it), temporary token, session token

**Renewal margin**:
How long a token must still be valid when Dark Factory hands it out: 10 minutes, or half the token's lifetime if that is shorter. A token with less time left is replaced first.
_Avoid_: Refresh skew, grace period

**OAuth client**:
The registration Dark Factory uses at one OAuth server, owned by one credential reference of kind `oauth`: the OAuth server it belongs to, client ID, how it gets tokens (a person signs in, or client credentials without a person), scopes, optional resource and, for a confidential client, its client secret, which an operator provides or Dark Factory gets when it registers the client. A credential reference without one is not connected.
_Avoid_: OAuth app (the forge's name for it), OAuth config

**OAuth grant**:
The access token, and the refresh token if there is one, that Dark Factory got for one OAuth client and one subject, through a person signing in or through client credentials. Dark Factory renews it itself. If it is lost, a person connects again or, for client credentials, saves the credential again.
_Avoid_: OAuth token, OAuth credential, session

**Connect**:
What a board member does to give a credential reference of kind `oauth` its OAuth grant by signing in: authorize Dark Factory at the OAuth server, logged in as the account Dark Factory shall act as. Client credentials need no connect. A credential reference that lost its grant without a person asking for it needs authorization until someone connects it again or disconnects it.
_Avoid_: Link, log in, install

**Board alert**:
A message shown to every board member on every page while something of the instance needs a person, such as a credential reference that needs authorization. It disappears when the cause is gone, not when someone dismisses it.
_Avoid_: Notice (that is a transcript item), notification, banner, warning

**Data key**:
A key Dark Factory generates to protect the OAuth grants and registered client secrets it keeps. Each data key has a key ID; losing it loses what it protects.
_Avoid_: Master key, encryption secret, DEK

### Tools

**MCP server**:
A third-party server of tools that an admin registers for the instance, together with the one credential reference Dark Factory uses for it: a token credential reference it may share with other servers, or an MCP server OAuth credential reference it owns. Agents use its tools only in projects that enable it.
_Avoid_: MCP integration, tool server, upstream (alone)

**MCP server OAuth credential reference**:
A credential reference of kind `oauth` that one MCP server owns: it is created, changed and deleted with that server, and its OAuth client was issued for the server's address, so the server acts with its one OAuth grant. It is either connected by a person signing in or uses client credentials.
_Avoid_: MCP OAuth credential, MCP token, OAuth MCP server
