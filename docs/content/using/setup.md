---
title: Credentials, projects and personas
linkTitle: Projects and personas
weight: 1
---

Everything below is configured in the web UI by a board member and stored in the database. Every
create and edit is audited with the old and new values.

## Credential references

Dark Factory never stores secret values. A **credential reference** is a name and a **secret
reference** that says where a secret store holds the value; the control plane reads the value when
it uses it. The built-in secret store is Kubernetes: its references are `k8s://<secret>/<key>`, the
key `<key>` of the Secret `<secret>` in the instance namespace.

1. Create the Secret, for example
   `kubectl -n dark-factory create secret generic claude-token --from-file=token=<file>`.
2. **Settings → Credentials → New credential reference**: a name and the secret reference. Enter
   the rest after the scheme, for example `claude-token/token`. The scheme is the fixed segment
   `k8s://` while only the Kubernetes store is served. When the instance also has
   [secret store plugins](../operations/secret-stores.md), a select named "Scheme" offers every served
   scheme (for example `k8s://` and `bao://`); new references start with the scheme of the default
   secret store.

A secret reference is `<scheme>://<path>[#<field>]`. The scheme is 1 to 32 characters of lower case
letters, digits and `-`, starting with a letter. The path is one or more segments separated by `/`,
each of letters, digits, `-`, `.` and `_` (not `.` and not `..`); the optional field after `#` uses
the same characters; the whole reference has at most 1024 bytes. The form joins the scheme and what
you enter, checks this grammar and then asks the secret store of the scheme to check the reference
without contacting its backend; it names the rule at the field and stores nothing when a check
fails. The Kubernetes store takes exactly two segments, `k8s://<secret>/<key>`, with a lower case
Secret name, so `a/b/c` or an upper case Secret name is refused when saving. A plugin store checks
only the scheme when saving; its own path rules apply when the reference is used and fail with an
error that names the reference. When you edit a reference whose scheme no store serves any more (its
plugin was removed), the input is empty and a note names the stored reference; enter a new one.

The list shows each reference as a row with its name, its kind as a chip and, below it, the secret
reference (`k8s://claude-token/token`). Click the row to edit the reference in a dialog. The row of a
Forgejo OAuth application links to its own page instead.

A reference has a **kind**, chosen in the field "Kind":

| Kind | The secret reference names | Accepted by |
| --- | --- | --- |
| Token (default) | the token | forge credential of a project, model providers, MCP servers with "Token" |
| GitHub App | the App's private key (label "Private key"); the form adds "App ID", "Installation ID" and "API URL" | forge credential of a project only |
| Forgejo OAuth application | the optional client secret (label "Client secret (optional)"); the form adds "Forgejo" and "Client ID" | forge credential of a project on its own Forgejo only |

The form has no kind "MCP server OAuth": that reference is created by an MCP server with
**Authentication → OAuth** and belongs to it.

A **Forgejo OAuth application** is offered when the Forgejo plugin has a route with a host. Its
credential holds an [OAuth grant](../operations/oauth-grants.md), not a token: a board member connects
it on its page ("Connect"). Its row has the chip "OAuth" and, below the name, the host of its
Forgejo and its state (`git.example.org · Connected as df-bot`, "Not connected" or a chip
"Authorization needed"). Click the row to open its page. The kind of such a reference cannot change.
Setup and use: [Connect Forgejo with an OAuth
application](../integrations/forges/forgejo-oauth.md).

An **MCP server OAuth** reference is created with its MCP server, which owns it:
[Servers with OAuth](mcp-servers.md#servers-with-oauth). Its row shows the server's URL and its
state, and its page "Owned by MCP server `<name>`" with the buttons **Edit MCP server** and **Delete
MCP server** (admins). It is changed and deleted only with its server. The pickers of model
providers and MCP servers offer only tokens. A reference cannot change its kind while one of them
uses it.

### Delete a credential reference

Every row of the credentials list ends with a trash button ("Delete credential reference
`<name>`"); it asks for confirmation. A reference that a project (forge credential), a model
provider or an MCP server uses is not deleted: an alert above the list names them. A reference
that an MCP server owns is refused with "Delete the MCP server instead". Deleting an OAuth
reference also deletes its OAuth client and grant (Dark Factory does not revoke the token at the
authorization server). The Secret in the secret store stays. Every deletion is audited as
`credential_ref.delete`.

The row of a GitHub App also shows its IDs (`k8s://gh-app/private-key · App 12345 / 678`). How to set up a GitHub App:
[Connect GitHub with a GitHub App](../integrations/forges/github-app.md).

Two kinds of credentials are referenced:

| Credential | Used by | Reaches the sandbox |
| --- | --- | --- |
| Forge credential (a token of a bot account) | the forge plugins (API) and the Git proxy | never |
| Model credential (for example a Claude subscription token or an API key), referenced by a [model provider](model-providers.md) | the gateway's inference endpoint | never; the harness gets a placeholder |

## Projects

Projects are a section of the settings area: on a desktop open **Settings** in the navigation rail
(it opens **Projects**), on a phone use **Projects** in the bottom bar. The project list shows the
number of queued, running, waiting and done tasks per project. Each project is a row of two lines:
the name, and below it the repository (host and path, without the `https://` or `http://` scheme and
the `.git` suffix) with its forge icon and the base branch. On a desktop the whole row opens the
project's settings page; a count that is not zero links to the task list of that status, and an
empty count is left blank. On a phone the project is a card with an edit icon.

**New project** opens a form; **Create project** stores the project and opens its settings page. A
project is edited on its **settings page** at `/projects/<key>` (its row in the list on a desktop, its
edit icon on a phone). The page has a back link to the list, the project's key, name and forge icon, tabs and one
**Save project** button. After a save the page stays open and says **Project saved**. The open tab
is part of the URL (`?tab=security`, `?tab=egress`, `?tab=sidecars`, `?tab=integrations`), so a tab can be linked. After a save with an error the tab with the first error opens and the URL follows it.

The **General** tab and the new-project form group the fields:

| Group | Field | Meaning |
| --- | --- | --- |
| Project | Key | The task key prefix (`DF` → tasks `DF-1`, `DF-2`, …): 2–10 capital letters or digits, starting with a letter. Typed when the project is created, read-only afterwards. |
| | Name | Display name. |
| Repository | Repository URL | HTTPS clone URL. Its host selects the forge plugin; the hint below the field names it. |
| | Base branch | Where task branches start and pull requests point to. |
| | Forge credential | The credential reference for the forge. |
| | Issue tracker URL | Optional. |
| Sandbox | Project image | Where the image the agent works in comes from: **Image** (a reference you type), **Build from repository** or **Instance default**. See [Project image](#project-image). The image needs `git` and a shell; the runtime and the harness are mounted into it. |
| | Adapter command | Optional. Replaces the instance's harness image for this project (a harness installed in the sandbox image). Arguments use shell-style quoting: `/opt/adapter '--config=/workspace/my config.json'` is two arguments, the second with a space. Nothing is expanded (`$HOME` stays literal). A word that starts with `#` must be quoted (`'#fff'`), otherwise it starts a comment and the rest of the field is dropped. A literal backslash is written `\\`. An unclosed quote is refused. The field shows the stored arguments quoted the same way. |
| Forge events | Wake tasks on reviews and mentions | Whose PR reviews and `@mentions` of the bot account wake a task when [forge webhooks](../integrations/forges/webhooks.md) are set up: *Nobody*, *Members with write access* (default) or *Anyone*. Merged or closed pull requests and failed checks apply regardless. |
| Agent runs | Continuation summary | How the summary for a new run is built when the run cannot resume the agent's session ([Continuation across runs](../architecture/agent-runs.md#continuation-across-runs)): *Mechanical (default)*, built from the transcript without a model call, or *Minion*, for which the [factory minion](factory-minion.md#continuation-summaries) updates a stored summary in the background after each run and `Assign` sends it together with the last turns in mechanical form. *Minion* sends the transcript (your messages, the agent's messages, tool inputs and outputs) to the provider of the minion model and costs tokens per run end. Without a [factory minion model](factory-minion.md) the option *Minion* is disabled; a project that already stores it keeps it and shows the notice **Minion off**. Until a minion model is set, every project uses the mechanical summary. A new run never waits for the model: until the first summary is stored it gets the mechanical one. The value is audited with the before and after value (`continuation_summary`). |
| Task retention | Delete closed tasks after | When closed tasks and archived chats of the project are deleted automatically: *Instance default* (the instance period `taskRetention.deleteAfterDays`, off unless an operator sets it), *Own period* (a number of days) or *Never*. Only a user with the role `admin` changes it; other board members see the current period read-only. Saving a shorter period asks for confirmation first and names how many tasks become due and when; a shorter period never deletes earlier than 7 days after saving. Below the select, **Due in the next 7 days** lists the trees due soon with their due dates and a **Keep** button that exempts a tree from automatic deletion (every board member). See [Delete a task](tasks.md#delete-a-task) and [the operator page](../operations/task-retention.md). |

The **Security** tab has two groups (the second also holds the subtask merge setting). **Save project** saves General and Security together.

| Group | Field | Meaning |
| --- | --- | --- |
| Push checks | Protected paths, secret scan, blob size, linear history | What the [Git proxy](../security/git-proxy.md#push-checks) checks for this project: each check in mode *approval* or *reject*, and whether merge commits are allowed. |
| | Hidden paths | Files that are left out of the agent's workspace and never pushable ([Hide files from agents](hidden-paths.md)). |
| Branches | Branch rewrites | Whether agents may rebase their task branch: *With lease (default)* or *Never*. A change applies from the next run of each task and is audited with the before and after value. See [Rebase with lease](existing-branches.md#rebase-with-lease). |
| | Subtask merges | Who merges the pull requests of a task's subtasks into the task's branch: *Human (default)*, or *Parent agent*, which lets the agent of the parent task merge them with `merge_subtask_pr` ([Build a feature in iterations](build-a-feature.md)). Merges into the default branch always stay with humans. Changes apply to the next call and are audited with the before and after value (`subtask_merge`). |
| | Agent branches | One glob per line (`*` stops at `/`, `**` crosses it). The existing branches an agent may start tasks on with `create_task`. Default `renovate/**` and `dependabot/**` for new projects and the migrated ones; an empty field means agents cannot use existing branches. Board members can pick any branch in the composer. The globs are checked when the task is created, so a change does not affect existing tasks. An invalid line is refused with its line number. Changes are audited. See [Agent branches](existing-branches.md#agent-branches). |

The **Egress** tab lists the project's [egress rules](network-access.md#rules-of-one-project) (its own
rules and those of its tasks), with **New egress rule**, **Add cluster service**, edit and delete, and
below them the read-only instance rules under **Also applies (instance)**. It saves with its own
dialogs, so **Save project** is not shown on it. Rules of the same host in several projects get the
hint **Also allowed for project …** with **Make global**.

The **Skills** tab (`?tab=skills`, the last one) lists every [skill](skills.md) as a checkbox with its
description. Every run of a task in the project gets the checked skills, whatever its persona;
built-in skills reach every run and are not listed. **Save project** stores the checked skills.

Users with the role `admin` also see the tab **Sidecars**, after **Egress**: the containers that run
next to the agent in every task run's pod ([Sidecar services](sidecars.md#define-sidecars)). Each
change saves on its own, so **Save project** is not shown on it.

Users with the role `admin` also see the tab **Integrations**, with two groups:

- **Lifecycle events**: the instance public key and the project's
  [lifecycle event subscriptions](../integrations/lifecycle-events.md#subscriptions). Subscriptions
  save on their own; **Save project** does not apply to them.
- **Incoming webhook**: the URL the forge sends events to (`<publicUrl>/webhooks/<plugin>`, the
  path only when the instance has no [`publicUrl`](../authentication/_index.md)) and the webhook
  secret, to [register the webhook](../integrations/forges/webhooks.md#register-the-webhook-in-forgejo).
  The secret is shared by every project the forge plugin serves. It is shown masked; **Show secret**
  fetches it (each read is audited) and **Copy secret** copies it without showing it. The copy
  buttons work over HTTPS or on a loopback host only; elsewhere the group says so and **Show secret**
  still works. When no webhook applies, the group says why: no forge credential or no integration
  serves the project, the integration did not load, it does not support webhooks, or no webhook
  secret is configured.

### Project image

A project runs its tasks in one of three images. **Project image** in the group **Sandbox** offers:

| Choice | Image |
| --- | --- |
| **Image** | The reference you type, for example `ghcr.io/example/sandbox:1`. It is required for this choice ("Enter an image reference."). |
| **Build from repository** | An image built from `.dark-factory/Containerfile` at the base branch. Offered only while the instance has [image builds](../operations/image-builds.md) turned on; otherwise the form says which keys of the instance configuration are missing. |
| **Instance default** | The `sandbox.defaultImage` of the instance. Offered only while one is configured; its description shows the reference. |

A project that existed before this choice keeps its image as **Image**. A project that uses a choice
the instance no longer offers (the operator removed `sandbox.defaultImage`, or turned image builds
off) keeps it selected, described as not configured, and its settings page shows the notice **No
project image**. Its tasks stay queued until a board member picks another choice and saves; the control
plane logs one warning at startup that names such projects.

**Builds.** While **Build from repository** is chosen, **Sandbox** shows **Builds** below the
choices: the project's builds, newest first, each with its state (queued, preparing, running,
succeeded, failed, cancelled), who started it and when, and a link to its build page. Saving the
project with this choice starts build 1; **Build image** starts another one (also when nothing
changed). A new build cancels the project's queued or running build, **Cancel build** cancels one,
and switching the project to another choice cancels the running build and keeps the history.

A build page (`/projects/<key>/builds/<n>`) shows the log of the builder and the pusher, and in
**Details** the state, the commit and branch it read, the context hash, the image and its digest;
**Cancel** there cancels a queued or running build. On a wide screen the details are a column on
the right that stays in view while you scroll the log. While the build runs the log grows live and
**Follow** keeps the page at its end; scroll up to read and it turns off, scroll back down and it
turns on again. **Wrap lines** wraps long lines instead of scrolling them sideways. Each stored
line has a number, and lines that start a Containerfile instruction (`FROM`, `RUN`, `COPY`, …) are
bold. The log keeps the last 10 MiB of output and says how
much earlier output was dropped. A failed build says why at the top, for example
`.dark-factory/Containerfile is missing at commit 9e3d1aa.` Once
[build retention](../operations/image-builds.md#retention) deleted the log, the log section reads
`Log deleted on <time>.` instead, without **Wrap lines**; the Image row in **Details** keeps the
image name and shows `Deleted on <time>` below it, or `Not deleted: <error>` when the registry
refused the delete.

**Runs wait for the build.** The tasks of a project that builds its image start once the latest
build that was not cancelled has succeeded. While the latest build is queued, preparing, running or
failed, or does not exist, the task details say "Waits for a successful image build of DF. Build #2
failed." and link to the build. A run uses the image of the build **by digest** and keeps it for its
whole life.

**The build context.** Put a `.dark-factory/Containerfile` into the repository, with everything it
copies next to it under `.dark-factory/`:

```dockerfile
FROM docker.io/library/debian:12
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates
COPY --chmod=0755 setup.sh /usr/local/bin/setup.sh
```

- The context is the directory `.dark-factory/` at the current commit of the base branch, at most
  200 entries and 900 KiB, without symlinks or submodules.
- The forge reads carry no file modes: every file arrives as `0644`. Set modes with `COPY --chmod`.
- The image is tagged `<registry prefix>/<project key in lower case>:<context hash>-<build number>`;
  the hash is computed from the paths and Git blob IDs of the files, so an unchanged context gives
  the same hash.
- The build starts only when a board member asks for it: nothing builds on a push.

**Agents and the Containerfile.** `.dark-factory/**` is a [protected path](../security/git-proxy.md#push-checks)
of every project (the first of the default protected globs, with the project's protected path mode,
*approval* by default). An agent that prepares or updates `.dark-factory/Containerfile` pushes it; the
push is rejected with an exception request, a board member approves it and reviews the pull
request, and after the merge starts a build. A project on mode *reject* keeps rejecting such
pushes, and a project can remove the glob on the **Security** tab.

## Personas

A **persona** is an agent with a role. **Settings → Personas → New persona**:

| Field | Meaning |
| --- | --- |
| Display name | 1 to 100 characters without line breaks, `<` or `>`. Shown on the persona card, in the task list, in the task details and as the author of the agent's messages in the transcript, for example "Linus". Two personas may share a display name. |
| Handle | The unique short name of the persona: lowercase letters, digits and hyphens, at most 39 characters, starting with a letter or digit. Shown as `@linus`. Agents address the persona by it (`create_task`, [delegation](delegation.md)). |
| Commit email | The author and committer email of the persona's commits: one address (`linus@example.org`), at most 254 characters, stored in lower case. Unique across personas. See [Give a persona its identity](#give-a-persona-its-identity). |
| Description | Optional, at most 500 characters: the role and strengths of the persona. The persona card shows it, and agents read it through `list_personas` when they choose whom to [delegate](delegation.md) to. |
| Harness | The coding agent that runs in the sandbox: `claude-code` (shown as "Claude Code"), `opencode` (shown as "OpenCode", [guide](opencode.md)) or `mistral-vibe` (shown as "Mistral Vibe", [guide](mistral-vibe.md)). The select shows the product names; the stored value is the harness id. |
| Model provider | The [model provider](model-providers.md) the harness talks to. Only providers that offer a wire API of the harness are listed. |
| Model | Required. One of the models of the provider whose wire API the harness can use. |

The modal groups its fields under the headings **Identity** (avatar, display name, handle,
description), **Agent** (harness, model provider, model) and **Commits** (commit email; the
signing key comes with the first save, see [Sign a persona's commits](#sign-a-personas-commits)).
**Create persona** opens the page of the new persona on its **System prompt** tab, where you write
the prompt next. A persona is valid without a system prompt: its runs then start with the defaults
of the harness, and its card says "No system prompt yet" while it has neither a description nor a
prompt.

Changing the harness or the model provider updates the other selects. A persona has no adapter
command; a project can set one ([Projects](#projects)).

### Edit a persona

Choose a persona's name or edit action on **Personas** to open its **settings page**
(`/personas/<id>`). It has four tabs and one **Save persona** button for all of them; saving keeps
the open tab and says "Persona saved". The open tab is part of the URL (`?tab=system-prompt`,
`?tab=commits`, `?tab=skills`), so a link opens it. If a field is rejected, the page shows the tab of the first
error with all your input kept, including the system prompt.

| Tab | Holds |
| --- | --- |
| General | The groups **Identity** and **Agent** of the table above. |
| System prompt | The role and the working rules of this agent, as Markdown. See [Write the system prompt](#write-the-system-prompt). |
| Commits | The commit email and the signing key (see [Sign a persona's commits](#sign-a-personas-commits)). |
| Skills | The [skills](skills.md) every run of the persona gets, as checkboxes. `dark-factory-basics` and `dark-factory-memory` are checked and disabled: every run gets them. |

The **Description** box of the **General** tab has a button **Generate description from the system
prompt** (a wand, lower right corner) that writes a description from the prompt in the form into the
box; it is stored when you save. While the [factory minion](factory-minion.md) is on, it also fills
descriptions that are still empty. Both are described there.

Every task is assigned to one persona; the persona's harness, model and prompt apply to all runs of
the task. A run of a persona without a system prompt starts with the defaults of the harness: the
instructions file holds only the sandbox section, or is not written when there is none.

### Write the system prompt

The **System prompt** tab is a Markdown field. A switch above it chooses the view:

| View | Shows |
| --- | --- |
| Editor | The text field at the full width of the page. |
| Split | The text field on the left and the rendered preview on the right, each half of the width. From 1280 px width only; the tab opens on it. |
| Preview | The rendered preview at the full width. |

Below 1280 px the switch offers **Editor** and **Preview**, and the tab opens on **Editor**. The
view is not remembered: the tab opens on its default view after a reload. The text field uses a
monospace font, grows with its text up to 70 % of the window height and scrolls beyond that; its
text is 16 px below 1024 px and on touch-only devices, so the browser does not zoom in.

The preview comes from the control plane and is rendered like all Markdown in the UI: HTML in the
text is shown as text, links get `rel="noopener noreferrer nofollow"`, fenced code is highlighted
by its language with the configured code theme, and a `mermaid` fence is drawn as a diagram in its
sandbox. A single line break is a soft break. An empty text shows "Nothing to preview".

- **Split** follows the text: the preview is requested 500 ms after the last change. A diagram that
  did not change stays drawn while you edit the text around it. When the request fails, the last
  preview stays with the note "Preview not up to date" and the next change tries again.
- **Preview** requests the rendering when you open it and the text changed since the last one. When
  it fails, it says "Preview not available" with a **Retry** button.
- A text over 256 KiB is not rendered: the preview says "Text too long for a preview (max 256
  KiB)"; saving still works.
- When your session has ended, the preview says so ("Preview not available: your session has ended.
  Copy your text, then reload."); the page stays where it is and the text stays in the field.

Without the field's script (it failed to load) the System prompt is a plain labelled text field.
The text is saved exactly as typed.

**Highlighting while you type.** From 768 px width the text field is an editor that highlights
Markdown (headings, emphasis, links, list and quote markers, inline code) and fenced code in Rust,
TypeScript and JavaScript, JSON, YAML, TOML, shell, Python, SQL, Markdown and diff. A fence in
another language stays plain. The colors come from the UI tokens and, for headings and for the
code inside fences (keywords and tags, types and namespaces, numbers and constants, functions,
properties and attributes, strings, comments), from the configured code theme (`web.codeTheme`;
a heading takes the color of a function name there, its `#` stays a faint marker), and follow the
light or dark color scheme of the browser without a reload.

- **Tab and Escape.** Tab and Shift+Tab move the focus to the next or previous control and never
  insert a tab character; the hint below the editor says so ("Tab moves to the next field. Indent
  with Ctrl+] and Ctrl+[.", with `Cmd` on macOS). Indent a line with `Ctrl+]` and `Ctrl+[`. Escape
  is left alone, so a dialog around the field closes as usual.
- **Screen readers.** The editor is named by the field's label and described by its hint and error.
  If it does not suit you, turn the switch **Highlighting** at the right end of the view switch off:
  the field is the plain text field again, in this browser, also after a reload.
- **Where it is off.** A phone (below 768 px) always has the plain text field, without the switch,
  and does not load the editor. A tablet from 768 px gets the editor with or without a keyboard.
  The text is 16 px below 1024 px and on devices with only a touch screen, so the browser does not
  zoom in.
- **Build without the editor.** The editor is a separate script that the control plane serves when
  it was built with it. Without it, or when it fails to load, the field is the plain text field with
  its preview and no switch; everything else works.

The modal and the **General** tab show a preview of the persona's **avatar** left of the display name and the handle: the
initials of the display name (up to two words) on one of eight colors. The color comes from the
persona's id, so it stays the same when you rename the persona; a persona that is not saved yet has a
neutral preview. Avatars are generated by the control plane: there is no upload and no request to
another host. The cards on **Personas** are ordered by handle and show avatar, display name,
`@handle`, commit email, harness and model.

### Give a persona its identity

Every commit an agent makes carries the identity of the persona that runs it: the display name as
author and committer name, the commit email as author and committer email. That holds for the
commits of the harness and for the WIP snapshots of the runtime, and the
[Git proxy](../security/git-proxy.md) rejects a push with any other author (`df:identity`). Forge
actions of the factory (pushes, pull requests, comments) still use the project's forge credential.

1. Open **Settings → Personas** and open the persona's page, **Commits** tab.
2. Set **Commit email** to an address that suits your forge, for example `linus@example.org`.
   A persona that was created by an upgrade has `<handle>@dark-factory.localhost`
   ([upgrade notes](../operations/upgrades.md#persona-identity)); change it if the commits should
   map to a real address.
3. Save. Another persona that already uses the handle or the email is named at the field
   ("Already used by @linus.") and nothing is saved.

An edit applies to runs started after you saved it. An active run keeps the identity it started with
(its commits would otherwise be rejected by the Git proxy), so the next run of the same task commits
with the new one. The transcript shows the current display name and handle of the persona, also for
old messages; commits in Git history keep the identity they were made with.

### Sign a persona's commits

Every persona has its own Ed25519 signing key, which Dark Factory creates when you save the persona
(or before its first run, for a persona created earlier). The agent's commits are signed with it at
commit time, and the [Git proxy](../security/git-proxy.md) rejects a task-branch commit without a
valid signature (`df:signature`). There is nothing to configure and no way for an agent to switch
signing off. The group **Commits** on the **Commits** tab of the persona's page shows the public key and its fingerprint
with copy buttons, and **Rotate key** replaces the key after a confirmation. To have the forge show
the commits as verified, register the key and the commit email on the bot account:
[Verify persona commits on the forge](verify-persona-commits.md).
