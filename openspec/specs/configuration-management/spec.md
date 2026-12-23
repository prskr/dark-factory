# configuration-management Specification

## Purpose
Lets board members configure what agents work on and as whom: projects, personas and references to credentials stored as Kubernetes Secrets. The database is authoritative (ADR-0020).

## Requirements

### Requirement: Projects
Board members SHALL list, create and edit projects with name, key, repository URL (HTTPS), optional issue tracker URL, project image source (see "Project image source"), optional adapter command, base branch, forge credential reference and the branch settings (see "Project branch settings"). The key SHALL be set at creation and be immutable; the edit form SHALL show it read-only. An adapter command replaces the instance's harness image and adapter for the project's runs.

#### Scenario: Create a project
- **WHEN** a board member submits name "Dark Factory", key `DF`, repo `https://git.example.org/peter/dark-factory.git`, image, base `main` and a forge credential
- **THEN** the project is stored and appears in the project list

#### Scenario: Non-HTTPS repository
- **WHEN** the repository URL uses `ssh://` or `http://`
- **THEN** the form shows a validation error and nothing is stored

#### Scenario: Key in the edit form
- **WHEN** a board member opens the edit form of project `DF`, with or without tasks
- **THEN** the key is shown read-only

#### Scenario: Changing the key of a used project
- **WHEN** a board member edits the key of a project that has tasks
- **THEN** the change is rejected with a validation error

#### Scenario: Changing the key of an unused project
- **WHEN** an edit request for project `DF`, which has no tasks, carries a different key
- **THEN** the change is rejected with a validation error and nothing is stored

#### Scenario: Project image with its own adapter
- **WHEN** a board member sets the adapter command `/usr/local/bin/my-acp-adapter` on project `DF`
- **THEN** it is stored and the form shows it on the next edit

#### Scenario: Adapter command left empty
- **WHEN** a board member saves a project with an empty adapter command
- **THEN** the project uses the instance's harness image and adapter

### Requirement: Project branch settings
Board members SHALL set a project's branch rewrite policy (`never` or `with-lease`, default `with-lease`) and agent branch globs (default `renovate/**` and `dependabot/**`, see `task-branches`) when creating or editing the project.

#### Scenario: Default rewrite policy
- **WHEN** a board member creates a project without changing the branch rewrite policy
- **THEN** the project's policy is `with-lease`

#### Scenario: Rewrite policy changed
- **WHEN** a board member sets the branch rewrite policy of `DF` to `never`
- **THEN** it is stored, audited with before and after values, and applies from the next run of each task

#### Scenario: Default agent branches
- **WHEN** a board member creates a project without changing the agent branches
- **THEN** the project's agent branch globs are `renovate/**` and `dependabot/**`

#### Scenario: Invalid agent branch glob
- **WHEN** a board member saves the agent branches with the line `renovate/[`
- **THEN** the form shows a validation error naming the line and nothing is stored

#### Scenario: Agent branches changed
- **WHEN** a board member adds `agent/**` to the agent branches of `DF`
- **THEN** it is stored and audited with before and after values

### Requirement: Adapter command quoting
The adapter command field of a project SHALL use shell-style quoting: arguments are separated by whitespace, single or double quotes keep whitespace inside an argument, and the stored command SHALL be shown quoted so that saving it again stores the same arguments. An unclosed quote SHALL be a validation error.

#### Scenario: Argument with a space
- **WHEN** a board member sets the adapter command `/opt/adapter '--config=/workspace/my config.json'` on project `DF` and later saves the settings page without changing it
- **THEN** the command is stored both times as the two arguments `/opt/adapter` and `--config=/workspace/my config.json`

#### Scenario: Unclosed quote
- **WHEN** a board member saves the adapter command `/opt/adapter "--config=a b`
- **THEN** the form shows a validation error at Adapter command and nothing is stored

### Requirement: Personas
Board members SHALL list, create and edit personas with a persona identity (handle, display name, commit email; see `persona-identity`), system prompt, harness (`claude-code`, `opencode` or `mistral-vibe`), a required model provider and a required model of that provider, both compatible with the harness. A persona SHALL NOT have an adapter command. The form SHALL show a live preview of the generated avatar.

#### Scenario: Create a persona
- **WHEN** a board member creates persona `linus` with display name "Linus", email `linus@example.org`, a system prompt, model provider "Claude subscription" and model `claude-sonnet-5-5`
- **THEN** the persona is stored and can be selected when creating a task

#### Scenario: Create an OpenCode persona
- **WHEN** a board member creates persona `ada` with display name "Ada", email `ada@example.org`, harness `opencode`, model provider "Go" and model `glm-5.3`
- **THEN** the persona is stored and its runs start OpenCode

#### Scenario: Create a Mistral Vibe persona
- **WHEN** a board member creates persona `grace` with display name "Grace", email `grace@example.org`, harness `mistral-vibe`, model provider "Mistral" and model `mistral-large-4`
- **THEN** the persona is stored, its runs start Vibe, and the persona list shows its harness as "Mistral Vibe"

#### Scenario: Model is required
- **WHEN** a board member saves a persona without a model
- **THEN** the form rejects it

#### Scenario: Model select follows the provider
- **WHEN** a board member selects model provider "Go" in the persona form
- **THEN** the model select lists only Go's models whose wire API the persona's harness can use

#### Scenario: No adapter command on the form
- **WHEN** a board member opens the persona form
- **THEN** it has no adapter command field

#### Scenario: Avatar preview
- **WHEN** a board member types display name "Code Reviewer" in the persona form
- **THEN** the avatar preview shows "CR" without a page reload

#### Scenario: Identity fields on the form
- **WHEN** a board member opens the persona form
- **THEN** it shows the avatar preview, the fields "Display name", "Handle" (prefixed with `@`) and "Commit email", and below the email the hint "Author and committer of this persona's commits. Edits apply to runs started after saving."

#### Scenario: Duplicate email on the form
- **WHEN** a board member saves a persona with an email that persona `linus` already uses
- **THEN** the email field shows "Already used by @linus."

#### Scenario: Existing persona after the upgrade
- **WHEN** persona "Linus" referenced harness credential `claude` before the upgrade
- **THEN** after migrating it references a model provider with scheme `claude-subscription`, Anthropic Messages at `https://api.anthropic.com` and credential reference `claude`

#### Scenario: Persona model becomes a provider model
- **WHEN** persona "Linus" with model `claude-sonnet-5-5` and model provider "Claude subscription" is migrated
- **THEN** "Claude subscription" has model `claude-sonnet-5-5` on Anthropic Messages without limits and "Linus" references it

#### Scenario: Persona without a model blocks the migration
- **WHEN** a persona has no model when the migration runs
- **THEN** the migration fails and names the persona

### Requirement: Credential references never hold values
Board members SHALL create and edit credential references consisting of a name and a secret reference. The field "Secret reference" SHALL take the scheme, fixed when only `k8s` is served and chosen from the served schemes otherwise, and the rest. The form SHALL reject a reference that breaks the grammar or fails its store's static check, showing the reason at the field. The UI SHALL never accept or display secret values, and the database SHALL never store the value a secret reference points to.

#### Scenario: Create a reference
- **WHEN** a board member creates reference "claude-subscription" and enters `claude/token` in the field "Secret reference" after its fixed prefix `k8s://`
- **THEN** only the name and `k8s://claude/token` are stored

#### Scenario: No value field
- **WHEN** the credential form is rendered
- **THEN** it contains no input for a secret value, and the field "Secret reference" shows the hint "Secret name and key in the instance namespace, for example claude/token."

#### Scenario: Invalid secret reference
- **WHEN** a board member saves a credential reference with `claude/../token` after the prefix `k8s://`
- **THEN** the form shows `Path segment 2 must not be "." or "..".` at the secret reference field, keeps the entered text in the field, and nothing is stored

#### Scenario: Edit shows the path
- **WHEN** a board member edits a credential reference stored as `k8s://claude/token`
- **THEN** the dialog "Edit credential reference" shows the prefix `k8s://` and `claude/token` in the input of the field "Secret reference", and its submit button reads "Save"

#### Scenario: Reference in the list
- **WHEN** a board member opens the credentials list
- **THEN** the subtitle reads "References to secrets in a secret store, and OAuth connections with encrypted tokens." and each row shows the reference's name with its kind as a chip next to it ("Token") and, below them, its secret reference in monospace (`k8s://claude/token`)

#### Scenario: Kubernetes rule
- **WHEN** a board member saves `Claude/token` or `a/b/c` with the scheme `k8s://`
- **THEN** the form shows the Kubernetes store's reason at the field, keeps the entered text, and nothing is stored

#### Scenario: Scheme choice with a plugin store
- **WHEN** a plugin serves `bao`, no `generatedPrefix` is set, and a board member opens the form for a new reference
- **THEN** the field offers `k8s://` and `bao://` in a select named "Scheme" before the input, with `k8s://` preselected and the hint "k8s: Secret name and key in the instance namespace, for example claude/token. Other schemes: as the secret store plugin describes it.", and choosing `bao://` and entering `secret/forge/github#token` stores `bao://secret/forge/github#token`

#### Scenario: Default store preselected
- **WHEN** `generatedPrefix` is `bao://secret/dark-factory` and a board member opens the form for a new reference
- **THEN** `bao://` is preselected

#### Scenario: Edit keeps the stored scheme
- **WHEN** a plugin serves `bao` and a board member edits a reference stored as `bao://secret/forge#token`
- **THEN** the field shows `bao://` chosen and `secret/forge#token` in its input

#### Scenario: Stored reference of a removed store
- **WHEN** no store serves `azkv` and a board member edits a reference stored as `azkv://vault/a`
- **THEN** the input is empty, the default scheme is shown, and the note "`azkv://vault/a` is not served by any secret store of this instance. Enter a new reference." stands between the input and the hint, both with the fixed `k8s://` prefix and with a scheme choice

#### Scenario: Forged scheme
- **WHEN** a form submission carries the scheme `azkv`, which no store serves, or the rest `k8s://claude/token`
- **THEN** the form shows an error at the secret reference field and nothing is stored

### Requirement: Configuration changes are audited
Every create or edit of a project, persona or credential reference SHALL write an audit entry with the before/after values (secret values never exist to include).

#### Scenario: Persona edited
- **WHEN** a board member changes a persona's system prompt
- **THEN** an audit entry `persona.update` with the old and new prompt exists

### Requirement: Project overview with task counts
The project list SHALL show per project its key, name, forge, repository, base branch and the number of its tasks per status group: Queued (queued), Running (running, rate limited), Waiting (waiting, limit reached) and Done (completed, failed). Each non-zero count SHALL link to the task list filtered by that project and exactly the statuses the count includes. Counts of 0 follow "Zero task counts".

#### Scenario: Counts of a project
- **WHEN** project `DF` has one queued, two running, one rate-limited, one limit-reached and three failed tasks
- **THEN** its row shows Queued 1, Running 3, Waiting 1 and Done 3

#### Scenario: Count as link
- **WHEN** a board member follows the Waiting count of `DF`
- **THEN** the task list opens with `project=DF` and `status=waiting`

#### Scenario: Running count as link
- **WHEN** a board member follows the Running count of `DF`
- **THEN** the task list opens with `project=DF` and `status=running` and lists only running and rate-limited tasks of `DF`

### Requirement: Zero task counts
In the project list, from 768 px, a count of 0 SHALL show no number and no link, and SHALL be announced to screen readers as zero tasks of that status; below 768 px it SHALL be shown muted.

#### Scenario: Zero count on a desktop
- **WHEN** project `WEB` has no running task and the project list is open at 1440 px width
- **THEN** the Running cell of `WEB` shows no number and holds no link, and a screen reader announces "Running: 0 tasks of WEB"

#### Scenario: Zero count on a phone
- **WHEN** project `WEB` has no running task and the project list is open at 390 px width
- **THEN** the card of `WEB` shows "0 running" muted

### Requirement: Two-line settings list rows
From 768 px, the lists of projects, model providers and credential references SHALL show each entry as a row of two lines: the name on the first, the details in smaller muted text on the second. Values on the right side of a row SHALL be centered across both lines. The header SHALL show one label for the name column plus the labels of the right-side columns. The lists SHALL fit 1350 px browser width without scrolling sideways.

#### Scenario: Project row
- **WHEN** a board member opens `/projects` at 1440 px width and project `DF` has repository `https://git.example.org/peter/dark-factory.git` and base branch `main`
- **THEN** the row of `DF` shows the key `DF` in a column to the left of both lines, the name on the first line, the forge icon, the repository as host and path (`git.example.org/peter/dark-factory`, without the `https://` or `http://` scheme and the `.git` suffix), a branch icon and `main` on the second line, and the four counts on the right

#### Scenario: Model provider row
- **WHEN** a board member opens `/model-providers` at 1440 px width and provider "OpenAI" uses the wire APIs OpenAI Chat Completions and OpenAI Responses, the scheme Authorization: Bearer and credential reference `openai`
- **THEN** the row shows "OpenAI" on the first line, "OpenAI Chat Completions, OpenAI Responses · Authorization: Bearer · openai (openai/api-key)" on the second line, and "Used by" and the delete button on the right

#### Scenario: Credential reference row
- **WHEN** a board member opens `/credentials` at 1440 px width and credential reference `anthropic-api` names Secret `factory-anthropic` and key `api-key`
- **THEN** the row shows `anthropic-api` on the first line and `factory-anthropic / api-key` on the second line

#### Scenario: Headers
- **WHEN** a board member opens `/projects`, `/model-providers` and `/credentials` at 1440 px width
- **THEN** the headers read "Project" with Queued, Running, Waiting and Done; "Name" with Used by; and "Name"

#### Scenario: Ultra-wide working width
- **WHEN** a board member opens `/projects` at 1350 px width with four projects
- **THEN** every row, including its right-most count, is visible without scrolling the table or the page sideways

#### Scenario: Long repository URL
- **WHEN** a project's repository URL is longer than the space left of the counts at 1350 px width
- **THEN** the URL is cut off with an ellipsis and the counts of that row stay visible without scrolling sideways

### Requirement: Settings list row opens the entry
In the two-line lists, the whole row SHALL open the entry, the same way its name does: a project's settings page, a model provider's settings page, or the edit modal of a credential reference. These lists SHALL have no separate edit button. Count links and the delete button SHALL keep their own action, and a click on them SHALL NOT open the entry. The delete button SHALL be labeled with the entry's name.

#### Scenario: Click into a project row
- **WHEN** a board member at 1440 px width clicks the repository URL in the row of project `DF`
- **THEN** `/projects/DF` opens

#### Scenario: Click into a credential reference row
- **WHEN** a board member at 1440 px width clicks the row of credential reference `anthropic-api` outside its name
- **THEN** the edit modal of `anthropic-api` opens over the list

#### Scenario: Count link inside a row
- **WHEN** a board member clicks the Running count of `DF` in the project list
- **THEN** the task list opens with `project=DF` and `status=running`, not the settings page

#### Scenario: Delete inside a row
- **WHEN** a board member clicks the delete button in the row of model provider "OpenAI"
- **THEN** the confirmation "Delete model provider OpenAI?" appears and the provider's settings page does not open

#### Scenario: One link per row for assistive technology
- **WHEN** a screen reader lists the links of the row of project `DF`
- **THEN** it lists one link named after the project, plus the count links, and no edit button

#### Scenario: Labeled delete
- **WHEN** a screen reader reaches the delete button of model provider "OpenAI"
- **THEN** it announces "Delete model provider OpenAI"

### Requirement: Settings list row states
A two-line list row SHALL show a shaded background and an underlined name while the pointer is over it. While the row's entry link has keyboard focus, the row SHALL show a focus ring around itself. Focus on a count link or the delete button SHALL show that control's own focus ring, not the row's. Every chip inside the row SHALL stay visible against the shaded background.

#### Scenario: Hover
- **WHEN** the pointer rests on the row of project `DF`
- **THEN** the row is shaded, the name "Dark Factory" is underlined and the key chip `DF` stays distinguishable from the row

#### Scenario: Keyboard focus on the entry
- **WHEN** a board member moves focus with the Tab key onto the name link of project `HELM`
- **THEN** the row of `HELM` shows a focus ring around the whole row

#### Scenario: Keyboard focus on delete
- **WHEN** focus moves on to the delete button of a model provider row
- **THEN** the delete button shows its focus ring and the row shows none

### Requirement: Forge of a project
The UI SHALL show for each project the forge integration that serves it, by icon and name, and a generic Git icon when none serves it. The serving integration SHALL be the loaded plugin that the routing table assigns to the host of the project's repository URL (`forge-routing`), and only for projects with a forge credential.

#### Scenario: Project served by the forgejo integration
- **WHEN** the routing table sends `git.example.org` to `forgejo` and project `DF` on `https://git.example.org/peter/dark-factory.git` has a forge credential
- **THEN** the row of `DF` shows the Forgejo icon with the name "Forgejo"

#### Scenario: Two forges side by side
- **WHEN** `github` claims `github.com`, `forgejo` is the default plugin, and projects `DF` on `https://git.example.org/peter/dark-factory.git` and `WEB` on `https://github.com/acme/web.git` both have forge credentials
- **THEN** the row of `DF` shows the Forgejo icon and the row of `WEB` shows the GitHub icon

#### Scenario: Project without forge credential
- **WHEN** the routing table sends the host of project `WEB` to `forgejo` and `WEB` has no forge credential
- **THEN** the row of `WEB` shows the generic Git icon

#### Scenario: No forge integration
- **WHEN** no loaded plugin serves the host of a project's repository URL
- **THEN** the project shows the generic Git icon

### Requirement: Forge feedback in the project form
While a board member types the repository URL or the issue tracker URL in the project form, the form SHALL show which forge integration the URL maps to through the routing table, by icon and a one-line hint, and a generic icon with a hint that PR and issue features are unavailable when it maps to none. When the plugin claiming the host did not load, the hint SHALL name that plugin.

#### Scenario: Typing a repository URL
- **WHEN** a board member enters `https://git.example.com/factory/dark-factory.git` on an instance whose default plugin is `forgejo`
- **THEN** the field shows the Forgejo icon and the hint names the forgejo integration

#### Scenario: Repository on a claimed host
- **WHEN** a board member enters `https://github.com/acme/web.git` and `github` claims `github.com`
- **THEN** the field shows the GitHub icon and the hint names the github integration

#### Scenario: Claiming plugin not loaded
- **WHEN** a board member enters `https://github.com/acme/web.git`, and `github` claims `github.com` but failed to load
- **THEN** the field shows the generic Git icon and the hint names `github` as not loaded

#### Scenario: Not an HTTPS repository
- **WHEN** the URL is not a valid HTTPS repository URL
- **THEN** the field shows the generic Git icon and the hint says no forge integration applies

### Requirement: Persona cards
The persona list SHALL be ordered by handle and show each persona as a card with its avatar, display name, `@handle`, commit email, harness and model, and the start of its system prompt. A persona without description and without system prompt SHALL show "No system prompt yet" in place of the start of the system prompt. The card's display name and edit action SHALL link to the persona's settings page.

#### Scenario: Persona card
- **WHEN** persona `linus` with display name "Linus", email `linus@example.org`, harness `claude-code` and model `opus` exists
- **THEN** its card shows the avatar "L", "Linus", "@linus", `linus@example.org`, "Claude Code · opus" and the first lines of its prompt

#### Scenario: Persona without a prompt
- **WHEN** persona `ada` has neither a description nor a system prompt
- **THEN** its card shows "No system prompt yet"

### Requirement: Configuration forms as modals
Creating a project, a model provider or a persona, and creating and editing a credential reference or a routine, SHALL happen in a modal over its list (a full-height sheet below 768 px). A validation error SHALL keep the modal open with the entered values and the error at the field. Saving SHALL close the modal; a saved credential reference or routine SHALL update the list without a page load, and a new project, model provider or persona SHALL open its settings page.

#### Scenario: Validation error in the modal
- **WHEN** a credential reference is submitted without a key
- **THEN** the modal stays open with "Key is required." at the Key field and the other values kept

#### Scenario: Saved project
- **WHEN** a board member creates project `WEB` in the "New project" modal
- **THEN** the modal closes and the settings page of `WEB` opens

#### Scenario: Saved model provider
- **WHEN** a board member creates provider "Anthropic work" in the "New model provider" modal
- **THEN** the modal closes and the settings page of "Anthropic work" opens

#### Scenario: Invalid routine schedule
- **WHEN** a routine is submitted with schedule `every night`
- **THEN** the modal stays open with "Not a cron expression. Use five fields: minute, hour, day of month, month, day of week." at the Schedule field and the other values kept

### Requirement: Empty configuration lists
When there are no projects, personas or credential references, the corresponding list SHALL explain in one sentence what the item is for and offer its create action. The empty project list SHALL also point to credential references for private repositories.

#### Scenario: No projects yet
- **WHEN** the project list is opened on a new instance
- **THEN** it shows "No projects yet", an explanation, a New project button and a link to credential references

### Requirement: Configuration pages on phones
Project, persona, credential and routine pages SHALL be reachable on any screen. Below 768 px, the navigation SHALL include Projects and Routines but not Personas or Credentials.

#### Scenario: Phone navigation
- **WHEN** the UI is opened at 390 px width
- **THEN** the navigation shows Tasks, Routines and Projects but not Personas or Credentials

#### Scenario: Routines on a phone
- **WHEN** `/routines` is opened at 390 px width
- **THEN** the routine list is shown without horizontal page scrolling

### Requirement: Form tabs on phones
Below 768 px the tab row of a configuration form or the project settings page SHALL scroll horizontally when its tabs do not fit, without scrolling the page, and SHALL keep the open tab fully visible when the form opens or a tab is chosen.

#### Scenario: Four tabs at 390 px
- **WHEN** an admin opens the settings page of project `DF` at 390 px width and chooses "Integrations", the last of its tabs
- **THEN** the tab row scrolls so that "Integrations" is fully visible, and the page has no horizontal scrollbar

### Requirement: Settings area
From 768 px, the pages of projects, personas, credential references, model providers and egress rules SHALL show a settings sidebar between the rail and the page, titled "Settings", with one entry per section (icon and label: Projects, Personas, Credentials, Model providers, Egress rules, in this order). The open section SHALL be marked with a bar and `aria-current`. The rail's Settings link SHALL open the projects page.

#### Scenario: Sidebar on the personas page
- **WHEN** a board member opens `/personas` at 1440 px width
- **THEN** the settings sidebar lists Projects, Personas, Credentials, Model providers and Egress rules with Personas marked as current

#### Scenario: Sidebar on the projects page
- **WHEN** a board member opens `/projects` at 1440 px width
- **THEN** the settings sidebar is shown with Projects marked as current, next to the project table

#### Scenario: Switch section
- **WHEN** a board member chooses Egress rules in the settings sidebar
- **THEN** `/egress/allowlist` opens with the sidebar and Egress rules marked as current

#### Scenario: Settings link
- **WHEN** a board member activates Settings in the rail
- **THEN** `/projects` opens

#### Scenario: No sidebar on phones
- **WHEN** `/personas` or `/projects` is opened at 390 px width
- **THEN** no settings sidebar is shown and the page has no horizontal scrollbar

### Requirement: Webhook wake policy of a project
The project form SHALL offer the setting "Wake tasks on reviews and mentions" with `none`, `members` and `anyone`, defaulting to `members` for new and existing projects. Changes SHALL be audited like other project changes.

#### Scenario: Existing project after the migration
- **WHEN** project `DF` existed before this change
- **THEN** its setting is `members`

#### Scenario: Open project to outside reviews
- **WHEN** a board member sets the setting of `DF` to `anyone`
- **THEN** it is stored, audited and shown on the next edit

### Requirement: Persona description
A persona SHALL have an optional plain-text description of its role and strengths, at most 500 characters, edited in the persona form and empty by default. The persona card SHALL show the description when it is set, in place of the start of the system prompt. Agents read it through `list_personas`.

#### Scenario: Description on the card
- **WHEN** a board member saves persona "Reviewer" with description "Reviews Rust PRs for correctness and tests"
- **THEN** the card of "Reviewer" shows that description instead of the start of its system prompt

#### Scenario: No description
- **WHEN** persona "Linus" has no description
- **THEN** its card shows the start of its system prompt as before

#### Scenario: Too long
- **WHEN** a description of 501 characters is saved
- **THEN** the form shows a validation error and the persona is unchanged

### Requirement: Project settings page
Each project SHALL have a settings page at `/projects/{key}` (settings area from 768 px, full page below) with a back link to the project list, name, key, forge icon and the tabs General, Security, Egress (see `egress-allowlist`) and, for `admin`, Integrations, as on the approved PenPot board. General and Security share one "Save project" button; the Egress tab SHALL NOT show it. The project list's name and edit action SHALL link to the page; an unknown key SHALL answer `404`.

#### Scenario: Open a project from the list
- **WHEN** a board member at 1440 px width chooses the edit action of project `DF` on `/projects`
- **THEN** `/projects/DF` opens as a page with the settings sidebar marking Projects, the header "Dark Factory" with key `DF`, and the General tab open

#### Scenario: Unknown project
- **WHEN** `/projects/NOPE` is opened
- **THEN** the response is `404`

#### Scenario: Page on a phone
- **WHEN** a board member opens `/projects/DF` at 390 px width
- **THEN** the page shows the back link, the header and the tabs without a settings sidebar and without horizontal page scrolling

#### Scenario: Egress tab without save button
- **WHEN** a board member opens the Egress tab of `DF`
- **THEN** the project's egress rules are shown and no "Save project" button

### Requirement: Project settings tab in the URL
The open tab of the project settings page SHALL be part of the URL as `tab=security`, `tab=egress`, `tab=sidecars` or `tab=integrations`, and left out for General. Opening such a URL SHALL show that tab, choosing a tab SHALL update the URL without a page load, and an unknown or non-permitted value SHALL show General.

#### Scenario: Link to a tab
- **WHEN** an admin opens `/projects/DF?tab=integrations`
- **THEN** the page opens with the Integrations tab open

#### Scenario: Link to the Egress tab
- **WHEN** a board member opens `/projects/DF?tab=egress`
- **THEN** the page opens with the Egress tab open

#### Scenario: Tab not permitted
- **WHEN** a user with only `board-member` opens `/projects/DF?tab=integrations`
- **THEN** the page opens with the General tab open and shows no Integrations tab

#### Scenario: Security tab content
- **WHEN** a board member opens the Security tab of `DF`
- **THEN** it shows the push checks and the hidden paths of `DF`

#### Scenario: Choosing a tab updates the URL
- **WHEN** a board member on `/projects/DF` chooses Security
- **THEN** the URL becomes `/projects/DF?tab=security` without a page load

#### Scenario: Link to the Sidecars tab
- **WHEN** an admin opens `/projects/DF?tab=sidecars`
- **THEN** the page opens with the Sidecars tab open

#### Scenario: Old tab value
- **WHEN** a board member opens `/projects/DF?tab=push-checks`
- **THEN** the page opens with the General tab open

### Requirement: Saving the project settings page
Saving SHALL keep the project settings page open with the stored values and confirm the save visibly and to screen readers. A validation error SHALL keep the entered values and open the tab with the first error, and the URL SHALL name that tab.

#### Scenario: Save stays on the page
- **WHEN** a board member changes the base branch of `DF` and saves
- **THEN** the page stays open with the new value, and a "Project saved" status is shown and announced

#### Scenario: Validation error on another tab
- **WHEN** a board member on `/projects/DF?tab=security` saves `DF` with an `ssh://` repository URL entered on General
- **THEN** the page shows the General tab with the error at Repository URL, all entered values kept, and the URL becomes `/projects/DF`

### Requirement: Grouped project form
The General tab of the project settings page and the new-project form SHALL show their fields in the groups "Project", "Repository", "Sandbox" and "Forge events", in this order, as on the approved PenPot boards ("Projects · settings page, general", "Projects · new project"). Each group SHALL have a heading and SHALL be a region named by it, with a horizontal separator between consecutive groups. Grouping SHALL NOT change field names, validation or what saving stores.

#### Scenario: Groups on the settings page
- **WHEN** a board member opens the settings page of project `DF` on the General tab
- **THEN** "Project" holds Key and Name, "Repository" holds Repository URL, Base branch, Forge credential and Issue tracker URL (in this order), "Sandbox" holds Sandbox image and Adapter command, and "Forge events" holds Wake tasks on reviews and mentions, with a separator between consecutive groups and none above the first

#### Scenario: Groups in the new-project form
- **WHEN** a board member opens "New project"
- **THEN** the form shows the same groups, and Key is editable

#### Scenario: Validation error inside a group
- **WHEN** a project is submitted with an `ssh://` repository URL
- **THEN** the error is shown at Repository URL inside the "Repository" group and the other values are kept

#### Scenario: Groups are labelled regions
- **WHEN** the General tab is rendered
- **THEN** each group is a region whose accessible name is its heading

### Requirement: Subtask merge policy of a project
A project SHALL have the setting `subtask_merge` with the values `human` (default) and `parent-agent`, editable by board members in the project form with a one-line explanation of each value and audited like other project edits. `parent-agent` SHALL let agents merge their subtasks' PRs into their own task branch; merges into the default branch stay with humans.

#### Scenario: New project
- **WHEN** a board member creates a project without touching the setting
- **THEN** the project has `subtask_merge: human`

#### Scenario: Opting in
- **WHEN** a board member sets `subtask_merge` to `parent-agent`
- **THEN** the setting is stored and an audit entry records the old and new value

### Requirement: Grouped persona form
The persona's fields SHALL be shown in the groups "Identity", "Agent" and "Commits". The "New persona" modal (and phone sheet) SHALL show all three in this order; on the persona settings page the General tab SHALL show "Identity" and "Agent" and the Commits tab "Commits". Each group SHALL have a heading and SHALL be a region named by it, with a separator between consecutive groups. Grouping SHALL NOT change field names, validation or what saving stores.

#### Scenario: Groups of the New persona modal
- **WHEN** a board member opens "New persona"
- **THEN** "Identity" holds the avatar preview, Display name, Handle and Description, "Agent" holds Harness, Model provider and Model, and "Commits" holds Commit email and "No signing key yet. Save the persona to create it.", with a separator between consecutive groups and none above the first

#### Scenario: Groups of the persona form
- **WHEN** a board member opens the settings page of persona `linus`
- **THEN** General holds "Identity" (avatar preview, Display name, Handle, Description) and "Agent" (Harness, Model provider, Model) with a separator between them, and the Commits tab holds the group "Commits" (requirement "Public key on the persona page" of `commit-signing`)

#### Scenario: Groups are labelled regions
- **WHEN** the persona form is rendered
- **THEN** each group is a region whose accessible name is its heading

### Requirement: Persona created
The "New persona" modal SHALL hold the groups of "Grouped persona form" and no system prompt. Saving it SHALL open the new persona's settings page on the System prompt tab.

#### Scenario: Saved persona
- **WHEN** a board member fills the "New persona" modal for persona `linus` and chooses "Create persona"
- **THEN** the modal closes and the settings page of "Linus" opens on the System prompt tab

### Requirement: Optional system prompt
A persona's system prompt SHALL be optional: saving a persona with an empty system prompt SHALL succeed, on create and on the settings page. A run of such a persona SHALL start without a system prompt file of the persona, so its harness runs with its defaults (the Skills section and the sandbox section of the instructions file still apply where there is one).

#### Scenario: Create without a prompt
- **WHEN** a board member creates persona `linus` in the "New persona" modal with display name, handle, commit email, harness, model provider and model only
- **THEN** the persona is stored with an empty system prompt and no validation error is shown

#### Scenario: Prompt cleared
- **WHEN** a board member clears the system prompt of `linus` on the settings page and saves
- **THEN** the persona is saved with an empty system prompt

### Requirement: Persona settings page
Each persona SHALL have a settings page at `/personas/{id}`, inside the settings area. It SHALL show a back link to the persona list, a header with the persona's avatar, display name, harness and model, the tabs General, System prompt and Commits, and one "Save persona" button. The persona card's display name and edit action SHALL link to it. An unknown id and `/personas/{id}/edit` SHALL answer `404`. The layout follows the approved PenPot boards.

#### Scenario: Open a persona from the list
- **WHEN** a board member at 1440 px width chooses the edit action of persona `linus` on `/personas`
- **THEN** `/personas/<id>` opens as a page with the settings sidebar marking Personas, the header "Linus" and the General tab open

#### Scenario: Unknown persona and old route
- **WHEN** `/personas/<unknown id>` or `/personas/<id>/edit` is opened
- **THEN** the response is `404`

#### Scenario: Persona page on a phone
- **WHEN** a board member opens `/personas/<id>` at 390 px width
- **THEN** the page fills the screen, the tab row shows General, System prompt and Commits, and the page has no horizontal scrollbar

### Requirement: Persona settings tab in the URL
The open tab of the persona settings page SHALL be part of the URL as `tab=system-prompt` or `tab=commits`, and left out for General. Opening such a URL SHALL show that tab, choosing a tab SHALL update the URL without a page load, and an unknown value SHALL show General.

#### Scenario: Link to the System prompt tab
- **WHEN** a board member opens `/personas/<id>?tab=system-prompt`
- **THEN** the page opens with the System prompt tab open

#### Scenario: Link to the Commits tab
- **WHEN** a board member opens `/personas/<id>?tab=commits`
- **THEN** the page opens with the Commits tab open

#### Scenario: Unknown tab
- **WHEN** a board member opens `/personas/<id>?tab=nope`
- **THEN** the page opens with the General tab open

#### Scenario: Choosing a tab updates the URL
- **WHEN** a board member on `/personas/<id>` chooses System prompt
- **THEN** the URL becomes `/personas/<id>?tab=system-prompt` without a page load

### Requirement: Saving the persona settings page
Saving SHALL keep the persona settings page open on the same tab with the stored values and confirm "Persona saved" visibly and to screen readers. A validation error SHALL keep all entered values, including the system prompt, and open the tab with the first error, and the URL SHALL name that tab. "Rotate key" and "Verify key on Forgejo" on the Commits tab SHALL NOT save the form.

#### Scenario: Save stays on the tab
- **WHEN** a board member changes the system prompt on the System prompt tab and saves
- **THEN** the page stays on the System prompt tab with the new text, and a "Persona saved" status is shown and announced

#### Scenario: Validation error on another tab
- **WHEN** a board member on `/personas/<id>?tab=system-prompt` saves after clearing the model on General
- **THEN** the page shows the General tab with "Model is required." at Model, the edited system prompt is kept, and the URL becomes `/personas/<id>`

#### Scenario: Commit email taken
- **WHEN** a board member enters the commit email of persona `ada` on the Commits tab of `linus`, switches to General and saves
- **THEN** the page shows the Commits tab with the error at Commit email naming `ada`, the other values are kept, and the URL becomes `/personas/<id>?tab=commits`

### Requirement: Persona system prompt in the Markdown editor
The System prompt tab SHALL hold only the system prompt, edited in a Markdown field with the split layout ("Split layout" in `markdown-editor`), whose label is for screen readers only. The stored system prompt SHALL be the text exactly as typed.

#### Scenario: Preview a system prompt
- **WHEN** a board member at 1440 px writes a system prompt with a heading and a list on the System prompt tab
- **THEN** the preview next to it ("Split") shows the heading and the list rendered, and saving stores the Markdown source unchanged

### Requirement: Credential kind in the credential form
The credential form SHALL offer the kinds "Token" (the default) and "GitHub App". For "GitHub App" it SHALL require an App ID and an installation ID, each a positive integer, and an API URL chosen from the API URLs of the configured forge routes served by the GitHub plugin, and SHALL label the secret reference "Private key".

#### Scenario: Kind field of a new reference
- **WHEN** a board member opens the form for a new credential reference
- **THEN** a select "Kind" stands between "Name" and "Secret reference" with "Token" preselected, and no GitHub App field is shown

#### Scenario: GitHub App fields
- **WHEN** a board member chooses "GitHub App" in the field "Kind"
- **THEN** the form shows, in this order: "Name", "Kind", "App ID" and "Installation ID" side by side, "API URL" as a select with the hint "The API URLs of this instance's GitHub forges.", and the secret reference field labelled "Private key" with the hint "Secret reference to the App's private key (PEM)."

#### Scenario: Create a GitHub App reference
- **WHEN** a board member saves `gh-app` with "GitHub App", App ID `12345`, installation ID `678`, API URL `https://api.github.com` and `k8s://gh-app/private-key`
- **THEN** the reference is stored with these values, and the list row of `gh-app` shows the chip "GitHub App" after the name and `k8s://gh-app/private-key · App 12345 / 678` on its second line

#### Scenario: Missing installation ID
- **WHEN** a board member saves a reference with "GitHub App" and an empty installation ID
- **THEN** the form shows "Enter a whole number above 0." at the installation ID field with the field's error border, and nothing is stored

#### Scenario: API URL of no configured route
- **WHEN** a GitHub App reference is submitted with API URL `https://evil.example.com`, which no configured forge route has
- **THEN** the form shows "Choose one of the offered API URLs." at the API URL field and nothing is stored

#### Scenario: API URL of a Forgejo route
- **WHEN** a GitHub App reference is submitted with API URL `https://codeberg.org`, the API URL of a route served by the Forgejo plugin
- **THEN** the select did not offer it, the form shows "Choose one of the offered API URLs." at the API URL field and nothing is stored

#### Scenario: GitHub App fields ignored for a token
- **WHEN** a board member saves a reference with "Token"
- **THEN** no App ID, installation ID or API URL is stored

### Requirement: Credential kind in the credentials list
Each row of the credentials list SHALL show the reference's kind as a neutral chip after its name ("Token" or "GitHub App") and, on its second line, the secret reference in monospace; a GitHub App row SHALL add its App ID and installation ID there. Rows SHALL stay ordered by name.

#### Scenario: Token row
- **WHEN** a board member opens the credentials list and `claude` is a token reference to `k8s://claude/token`
- **THEN** its row shows the chip "Token" after `claude` and `k8s://claude/token` on its second line

#### Scenario: GitHub App row
- **WHEN** the list holds `gh-app` with App ID `12345`, installation ID `678` and `k8s://gh-app/private-key`
- **THEN** its second line reads `k8s://gh-app/private-key · App 12345 / 678`

### Requirement: Credential kind changes are audited
Creating or changing a credential reference SHALL be audited with its kind and, for "GitHub App", the App ID, the installation ID and the API URL, never with a secret value.

#### Scenario: Audit of a GitHub App reference
- **WHEN** a board member creates `gh-app` as a GitHub App reference
- **THEN** the audit entry holds kind `github-app`, `12345`, `678`, `https://api.github.com` and the secret reference, and no value

### Requirement: Credential kinds per consumer
A forge credential SHALL accept `token`, `github-app` and a Forgejo OAuth application on its route; model providers only `token`; MCP servers `token` and the MCP server OAuth credential reference they own. Each picker SHALL offer only what its consumer accepts, saving another SHALL fail at the field, and a reference SHALL NOT change to a kind a current consumer does not accept, also when both saves happen at once.

#### Scenario: Picker of a model provider
- **WHEN** a board member opens the model provider form and `gh-app` has kind `github-app`
- **THEN** the credential picker does not offer `gh-app`

#### Scenario: Forged form submission
- **WHEN** a model provider form is submitted with the id of `gh-app`
- **THEN** the form shows "This credential reference is not a token." at the credential field and nothing is stored

#### Scenario: Forge credential picker
- **WHEN** a board member opens the project form
- **THEN** the forge credential picker offers the `token` references and `gh-app`

#### Scenario: Kind change of a used reference
- **WHEN** `claude-key` is the credential of model provider `anthropic` and a board member changes it to "GitHub App" in the dialog "Edit credential reference"
- **THEN** the form shows "Model provider anthropic uses this reference and accepts only tokens." at the field "Kind" with the field's error border, and nothing is stored

#### Scenario: Kind change and assignment at once
- **WHEN** one save assigns `claude-key` to a model provider while another save changes `claude-key` to "GitHub App"
- **THEN** exactly one of the two saves succeeds, and `claude-key` is never a `github-app` reference used by a model provider

#### Scenario: Picker of an MCP server
- **WHEN** an admin opens server `linear` with "Token"
- **THEN** the credential picker offers the `token` references, and not `linear-oauth`, `forgejo-app` or `notion-oauth`

#### Scenario: Forged MCP server submission
- **WHEN** the MCP server form of `linear` is submitted with "Token" and the id of `notion-oauth`
- **THEN** the form shows "This credential reference is not a token." at the credential field and nothing is stored

### Requirement: OAuth credential references in the list
The credentials list SHALL show a credential reference of kind `oauth` with its name and the kind "OAuth" as a chip next to the name, and below them its OAuth client's full resource URL, or the host of its token endpoint when the client has no resource, both in monospace, or "not connected" in italic when it has no OAuth client.

#### Scenario: Connected OAuth credential
- **WHEN** a board member opens the credentials list and `docs-mcp` is an `oauth` reference whose client has resource `https://mcp.example.com/mcp`
- **THEN** its row shows `docs-mcp` with the chip "OAuth" next to it and, below them, `https://mcp.example.com/mcp` in monospace, and no token

#### Scenario: Connected without resource
- **WHEN** `forgejo-app` is an `oauth` reference whose client has no resource and token endpoint `https://git.example.com/login/oauth/access_token`
- **THEN** its row shows `forgejo-app` with the chip "OAuth" and, below them, `git.example.com` in monospace

#### Scenario: Not connected
- **WHEN** a board member opens the credentials list and `forgejo-app` is an `oauth` reference without OAuth client
- **THEN** its row shows `forgejo-app` with the chip "OAuth" and, below them, "not connected" in italic, not in monospace

#### Scenario: No OAuth kind in the form
- **WHEN** the credential form is rendered
- **THEN** it offers no kind named "OAuth" or "MCP server OAuth"; `oauth` references are created only as "Forgejo OAuth application" in this form or by an MCP server with "OAuth"

#### Scenario: Not offered in pickers
- **WHEN** a board member opens the project form and `docs-mcp` is an MCP server OAuth credential reference
- **THEN** the forge credential picker does not offer `docs-mcp`

### Requirement: Forgejo OAuth application in the credential form
When a route is served by the Forgejo plugin, the credential form SHALL offer the kind "Forgejo OAuth application" with the fields "Forgejo" (a select of the API URLs of those routes), "Client ID", an optional "Client secret" secret reference, and the read-only redirect URI `<publicUrl>/oauth/callback/<credential-id>` to register in Forgejo, shown before the first save. Saving SHALL store the reference without a grant.

#### Scenario: Fields
- **WHEN** a board member chooses "Forgejo OAuth application" in the field "Kind"
- **THEN** the form shows, in this order: "Name", "Kind", "Forgejo" with the hint "Board members' browsers must reach this Forgejo URL.", "Client ID", "Client secret (optional)" with the hint "Leave empty for a public client; PKCE protects it.", the read-only "Redirect URI" `https://df.example.org/oauth/callback/<credential-id>` in full (wrapping inside the field, not cut off) with a copy button and the hint "Register this URI in the Forgejo application.", and "Scopes" `read:user write:repository write:issue` as text with the hint "Forgejo limits the token to these scopes."

#### Scenario: Create
- **WHEN** a board member saves `forgejo-app` with Forgejo `https://git.example.org`, client ID `abc` and client secret `k8s://forgejo-oauth/secret`
- **THEN** the reference is stored with kind `oauth` and the credential ID of the redirect URI the form showed, its page shows "Not connected", the button "Connect" and that redirect URI, and the audit entry holds the client ID and the secret reference but no value

#### Scenario: No Forgejo route
- **WHEN** no route is served by the Forgejo plugin
- **THEN** the field "Kind" does not offer "Forgejo OAuth application"

#### Scenario: Forgejo URL of no route
- **WHEN** a Forgejo OAuth application is submitted with Forgejo `https://evil.example.com`, which no Forgejo route has
- **THEN** the form shows "Choose one of the offered Forgejo instances." at the field and nothing is stored

#### Scenario: Missing client ID
- **WHEN** a Forgejo OAuth application is submitted with an empty client ID
- **THEN** the form shows "Enter the client ID of the Forgejo application." at the field and nothing is stored

### Requirement: OAuth kind is fixed
The kind of a credential reference SHALL NOT change to or from `oauth`, and an `oauth` reference SHALL NOT change between "Forgejo OAuth application" and "MCP server OAuth". Changing the Forgejo instance or the client ID of an `oauth` reference SHALL delete its grant; changing only its client secret reference SHALL keep the grant. A Forgejo instance change SHALL be refused while a project that uses the reference is not on a route with the new instance.

#### Scenario: Token to OAuth
- **WHEN** a board member submits the edit of token reference `forgejo-bot` with kind "Forgejo OAuth application"
- **THEN** the form shows "Create a new credential reference for another kind." at the field "Kind" and nothing is stored

#### Scenario: New client ID
- **WHEN** a board member changes the client ID of the connected `forgejo-app` and saves
- **THEN** its grant is deleted and its page shows "Not connected" without a board alert

#### Scenario: Forgejo instance change while a project uses it
- **WHEN** project `web` on `git.example.org` uses `forgejo-app`, and a board member changes its Forgejo to `https://codeberg.org`
- **THEN** the form shows "Project `web` is on another forge." at the field "Forgejo" and nothing is stored

#### Scenario: New client secret reference
- **WHEN** a board member changes only the client secret reference of the connected `forgejo-app`
- **THEN** it stays connected with the same account

#### Scenario: OAuth to token
- **WHEN** a board member submits the edit of `forgejo-app` with kind "Token"
- **THEN** the form shows "Create a new credential reference for another kind." at the field "Kind" and nothing is stored

#### Scenario: Forgejo OAuth to MCP server OAuth
- **WHEN** a forged edit of `forgejo-app` is submitted with the kind value of "MCP server OAuth"
- **THEN** the form shows "Create a new credential reference for another kind." at the field "Kind" and nothing is stored

### Requirement: Connection state of OAuth credentials
The credentials list and the credential's page SHALL show the connection state of an `oauth` reference: "Not connected", "Connected as `<account>`" (for an MCP server OAuth credential reference, which has no account: "Connected") with the access token's expiry on the page, or "Authorization needed" with its reason and time, in the failed tone.

#### Scenario: Connected row
- **WHEN** `forgejo-app` on `https://git.example.org` is connected as `df-bot`
- **THEN** its list row shows the chip "OAuth" after the name and `git.example.org · Connected as df-bot` on its second line

#### Scenario: Authorization needed row
- **WHEN** `forgejo-app` needs authorization since 3 December, 09:12, because the refresh token was rejected
- **THEN** its list row shows `git.example.org ·` and a chip "Authorization needed" in the failed tone on its second line, and its page shows "Authorization needed since 3 Dec, 09:12: the refresh token was rejected." in the failed tone, the primary button "Connect again" and the button "Disconnect"

#### Scenario: Not connected row
- **WHEN** `forgejo-new` on `https://git.example.org` has no grant and no mark
- **THEN** its list row shows `git.example.org · Not connected` on its second line, and its page shows "Not connected" and the primary button "Connect"

#### Scenario: Connected page
- **WHEN** `forgejo-app` is connected as `df-bot` and its access token expires on 8 December at 14:32
- **THEN** its page shows the name with the chip "OAuth", "Forgejo OAuth application", the button "Edit", a "Connection" section with "Connected as `df-bot`" and "· token valid until 8 Dec, 14:32" and the buttons "Connect again" and "Disconnect", and a "Settings" section with Forgejo, Client ID, Client secret, Redirect URI (with a copy button) and Scopes

#### Scenario: Connected MCP credential
- **WHEN** `linear-oauth`, owned by server `linear`, is connected and its access token expires on 8 December at 14:32
- **THEN** its list row shows `https://mcp.linear.app/mcp · Connected` (the URL in monospace), and its page shows the subtitle "MCP server OAuth", "Owned by MCP server `linear`", the buttons "Edit MCP server" and "Delete MCP server" (for an admin), "Connected · token valid until 8 Dec, 14:32" with the buttons "Connect again" and "Disconnect", and a "Settings" section with the rows "MCP server URL", "Private network" ("On" or "Off", the server's switch), "Authorization server", "Client" ("Registered automatically", "Registered client" or "Client credentials (no sign-in)"), "Client ID", "Client secret" (the secret reference with the client authentication, "stored encrypted" for a secret from registration, or "none (public client)"), "Redirect URI" (`https://df.example.org/oauth/callback/<id of linear-oauth>` on one line with a copy button; not for client credentials) and "Scopes"

#### Scenario: Client credentials page
- **WHEN** `agw-oauth` uses client credentials and is connected
- **THEN** its page shows "Connected · token valid until" with the expiry, the client choice "Client credentials", and the button "Edit MCP server" and no "Connect again" or "Disconnect"

### Requirement: Forgejo OAuth credential as a project's forge credential
The project's forge credential picker SHALL offer an `oauth` reference only when its OAuth client has no resource and its issuer is the API URL of the Forgejo route that serves the project's repository; the save handler SHALL check the same.

#### Scenario: Picker on the matching forge
- **WHEN** a project's repository is on `git.example.org`, served by the Forgejo route with API URL `https://git.example.org`
- **THEN** the forge credential picker offers `forgejo-app`, whose issuer is `https://git.example.org`

#### Scenario: Forged submission for another forge
- **WHEN** a project on `codeberg.org` is submitted with the id of `forgejo-app`
- **THEN** the form shows "This credential belongs to another forge." at the field and nothing is stored

#### Scenario: Not for model providers
- **WHEN** a board member opens the model provider form
- **THEN** its credential picker does not offer `forgejo-app`

#### Scenario: MCP credential as forge credential
- **WHEN** a project on `git.example.org` is submitted with the id of `forgejo-mcp-oauth`, an MCP server OAuth credential reference whose authorization server is `https://git.example.org`
- **THEN** the form shows "This credential belongs to another forge." at the field and nothing is stored

### Requirement: Deleting a credential reference
Each row of the credentials list SHALL end with a trash icon button labeled "Delete credential reference `<name>`" that asks "Delete credential reference `<name>`?" before it deletes. A reference that a project, model provider or MCP server uses SHALL NOT be deleted; the list SHALL name them in an alert between the page header and the table. Deleting an `oauth` reference SHALL delete its OAuth client and grant. Every deletion SHALL be audited as `credential_ref.delete`.

#### Scenario: Delete an unused reference
- **WHEN** a board member deletes `old-key`, which nothing uses, and confirms
- **THEN** the row is gone, the audit entry `credential_ref.delete` names the board member and `old-key`, and the Secret in the secret store is untouched

#### Scenario: Delete a used reference
- **WHEN** a board member deletes `forge-bot`, the forge credential of project `DF` and the credential of model provider `anthropic`
- **THEN** nothing is deleted and the list shows the alert "Credential reference forge-bot is used by project DF and model provider anthropic."

#### Scenario: Delete a connected OAuth reference
- **WHEN** a board member deletes `forgejo-old`, an unused Forgejo OAuth application that is connected, and confirms
- **THEN** the reference, its OAuth client and its grant are gone, and no request reaches Forgejo

#### Scenario: Delete button in the row
- **WHEN** a board member clicks the delete button in the row of `old-key`
- **THEN** the confirmation "Delete credential reference old-key?" appears and the edit modal of `old-key` does not open

### Requirement: Credential reference owned by an MCP server
A credential reference that an MCP server owns SHALL be changed and deleted only with that server. Its page SHALL show "Owned by MCP server `<name>`" below the subtitle and its connection, and no "Edit". Deleting it from the credentials list SHALL be refused.

#### Scenario: Page of an owned reference
- **WHEN** an admin opens `linear-oauth`, owned by server `linear`
- **THEN** the page shows "Owned by MCP server `linear`" with `linear` linking to the form of `linear`, the buttons "Edit MCP server" and "Delete MCP server", and no "Edit"

### Requirement: Server actions on an owned credential's page
For an admin, the server name on the page of an owned credential reference SHALL link to the server's form, and the header SHALL show the buttons "Edit MCP server" (pencil icon) and "Delete MCP server" (trash icon, danger style). A board member without `admin` SHALL see the server name as text and neither button.

#### Scenario: Page of an owned reference for a board member
- **WHEN** a board member without the `admin` role opens `linear-oauth`
- **THEN** the page shows "Owned by MCP server `linear`" without a link, and neither "Edit MCP server" nor "Delete MCP server"

#### Scenario: Delete the MCP server from its credential
- **WHEN** an admin activates "Delete MCP server" on the page of `linear-oauth` and confirms "Delete MCP server linear? Its credential reference linear-oauth is deleted with it."
- **THEN** server `linear` and `linear-oauth` are deleted as by the delete on the MCP servers page, and the browser goes to the credentials list; when a project enables `linear`, the deletion is refused with the same alert as on the MCP servers page

#### Scenario: Delete an owned reference
- **WHEN** a board member deletes `linear-oauth` in the credentials list
- **THEN** nothing is deleted and the list shows the alert "Credential reference linear-oauth belongs to MCP server linear. Delete the MCP server instead."

#### Scenario: Edit of an owned reference
- **WHEN** the edit form of `linear-oauth` is requested or submitted directly
- **THEN** the answer refuses it with "Change this credential reference in the form of MCP server linear." and nothing is stored

#### Scenario: Unowned MCP server OAuth reference
- **WHEN** a board member opens `notion-oauth`, an MCP server OAuth credential reference that no server owns
- **THEN** the page shows "Not owned by an MCP server; delete it, or create the MCP server with OAuth." below the subtitle, no header button, its connection state in the "Connection" section ("Not connected" when it has no grant) without "Connect", "Connect again" or "Disconnect", no "Private network" row in "Settings", and the list offers its delete button

### Requirement: Generate a persona description
The description box of a persona form that also holds the system prompt SHALL have a button in its lower right corner, labeled "Generate description from the system prompt" (wand icon), that runs a `persona-description` minion call with the system prompt currently in the form, saved or not. The answer SHALL replace the text in the description box without saving the persona.

#### Scenario: Description after a prompt change
- **WHEN** the minion is on and a board member changes the system prompt of "Linus" and presses the button
- **THEN** the description box shows a description of the changed prompt, and the stored persona is unchanged until the board member saves

#### Scenario: Discard the suggestion
- **WHEN** a board member presses the button and then closes the form without saving
- **THEN** the stored description of the persona is unchanged

### Requirement: Generate button states
While its call runs, the generate button SHALL show progress and be disabled, and the description box SHALL be read-only. A failed call SHALL show "The factory minion could not write a description. Try again." under the description box and keep the box unchanged. The button SHALL be disabled with an explanation as its tooltip while the minion is off or the system prompt is empty.

#### Scenario: Call fails
- **WHEN** the minion's provider is down and a board member presses the button
- **THEN** the error text is shown under the description box and the box keeps its text

#### Scenario: Minion off
- **WHEN** the minion is off and a board member opens the persona form
- **THEN** the button is disabled and its tooltip is "The factory minion is off. Turn it on in Settings → Model providers."

#### Scenario: Empty system prompt in the form
- **WHEN** the minion is on and the system prompt in the form is empty
- **THEN** the button is disabled and its tooltip is "Write a system prompt first: the description is made from it."

### Requirement: Fill empty persona descriptions
When the minion is on, saving a persona with an empty description and a non-empty system prompt, and turning the minion on (once per such persona), SHALL enqueue a `persona-description` minion job. The job SHALL read the system prompt when it runs and SHALL store the result only if, at the time of the write, the description is still empty and the system prompt is still the one it read.

#### Scenario: Persona without a description
- **WHEN** the minion is on and a board member saves persona "Linus" with a system prompt and no description
- **THEN** after the job ran, "Linus" has a generated description and `list_personas` returns it

#### Scenario: Description written while the job waits
- **WHEN** a board member saves a description for "Linus" before its `persona-description` job ran
- **THEN** the description stays the board member's

#### Scenario: Prompt changed while the job runs
- **WHEN** the description job of "Linus" read the system prompt, and a board member changes the prompt before the job writes
- **THEN** the job's result is dropped, and the job enqueued by the prompt change writes the description of the new prompt

#### Scenario: Minion turned on
- **WHEN** a board member turns the minion on while personas "Linus" (no description) and "Reviewer" (with description) exist
- **THEN** a job is enqueued for "Linus" only

#### Scenario: Persona saved while the minion is turned on
- **WHEN** one board member saves persona "Ada" with a system prompt and no description while another one turns the minion on, and both transactions overlap
- **THEN** after both have committed, at least one `persona-description` job for "Ada" exists

#### Scenario: Empty system prompt
- **WHEN** the minion is on and a board member saves persona "Ada" with an empty system prompt and no description
- **THEN** no job is enqueued

### Requirement: Factory minion setting
Board members SHALL turn the factory minion on by selecting one model of a configured model provider, or off, in a "Factory minion" section of the model providers list page. The setting SHALL be instance-wide and off by default. Changes SHALL be audited as `minion.update` and SHALL reach every control plane replica and the gateway snapshot without a restart.

#### Scenario: Turn the minion on
- **WHEN** a board member selects "Anthropic work · claude-haiku-5-5" in the Factory minion section and saves
- **THEN** the setting is stored, an audit entry `minion.update` exists, the section shows "Factory minion saved", the "Used by" column of "Anthropic work" ends with "Factory minion", and the next task created without a title gets a `task-title` job

#### Scenario: Turn the minion off
- **WHEN** a board member selects "Off" and saves
- **THEN** no further minion job is enqueued and the next snapshot has no minion route

### Requirement: Factory minion section
The Factory minion section SHALL be a panel below the providers table with the title "Factory minion", an explanation, a select "Model" ("Off" plus every model as "Provider · model") and a "Save" button. After a save it SHALL show "Factory minion saved" next to the button. While the minion is on, the "Used by" column of the providers list SHALL name "Factory minion" for the provider of its model, after the personas.

#### Scenario: Section with the minion off
- **WHEN** a board member opens `/model-providers` while the minion is off
- **THEN** the panel "Factory minion" shows "Writes task titles and fills empty persona descriptions with one short model call. Calls go through the gateway and count as usage. A small, fast model is enough.", the select "Model" set to "Off", no "Reasoning effort" field, and a "Save" button

### Requirement: Minion reasoning effort
The Factory minion section SHALL have an optional "Reasoning effort" text field, shown only while a model is selected, with the hint that the accepted values depend on the model. Its suggestions SHALL follow the selected model's wire API: `low`, `medium`, `high`, `xhigh`, `max` for Anthropic Messages; `none`, `minimal`, `low`, `medium`, `high` for the OpenAI APIs. A value SHALL be a lowercase word of at most 32 characters (`a-z`, digits, `-`, `_`). Changes SHALL be audited with the setting.

#### Scenario: Effort for an OpenAI model
- **WHEN** a board member selects "OpenAI · gpt-6-luna" and enters `minimal`
- **THEN** the setting is stored with reasoning effort `minimal`

#### Scenario: Invalid value
- **WHEN** a board member enters `very low`
- **THEN** the form rejects it with "Reasoning effort: use one lowercase word (a–z, 0–9, - or _) of at most 32 characters." and the setting is unchanged

#### Scenario: Effort for a Claude model
- **WHEN** a board member selects "Anthropic work · claude-haiku-5-5"
- **THEN** the "Reasoning effort" field appears with the hint "Reasoning effort is optional. Accepted values depend on the model.", it suggests `low`, `medium`, `high`, `xhigh` and `max`, and saving `low` stores the setting with reasoning effort `low`

### Requirement: Persona skills
The persona page SHALL have a "Skills" tab (`?tab=skills`, after "Commits") listing every instance skill as a checkbox and every built-in skill that applies to every run as checked and disabled with the hint "every run". "Save persona" SHALL store the checked instance skills as the persona's skills.

#### Scenario: Assign a skill to a persona
- **WHEN** a board member checks `release-notes` in the "Skills" tab of persona `linus` and saves
- **THEN** `linus` has skill `release-notes` and the next run of `linus` gets it

#### Scenario: Basics cannot be removed
- **WHEN** a board member opens the "Skills" tab of a persona
- **THEN** the tab says "Every run of this persona gets the checked skills, together with the skills of the task's project.", and `dark-factory-basics` is shown checked with the hint "every run" and cannot be unchecked

### Requirement: Project skills
The project settings page SHALL have a "Skills" tab (`?tab=skills`, after "MCP servers") listing every instance skill as a checkbox with its description, below the text "Every run of a task in this project gets the checked skills, whatever its persona. Built-in skills reach every run." Saving the page SHALL store the checked skills as the project's skills.

#### Scenario: Assign a skill to a project
- **WHEN** a board member checks `deploy-checks` in the "Skills" tab of project `DF` and saves
- **THEN** every following run of a `DF` task, whatever its persona, gets `deploy-checks`

### Requirement: Project image source
The project form SHALL offer the project image as one choice, "Project image" in the group "Sandbox": "Image" with a required image reference, "Build from repository" (only while image builds are enabled, see `image-builds`), or "Instance default" (only while a default image is configured), and keep showing a choice the project still uses. Projects that existed before this setting SHALL keep their image as "Image".

#### Scenario: Choices shown
- **WHEN** image builds are enabled, `sandbox.defaultImage` is `ghcr.io/example/base:1` and a board member opens the form of a project on "Image"
- **THEN** "Project image" shows the radio rows "Image" ("A ready-made image reference.") with the reference field below it, "Build from repository" ("Built from .dark-factory/Containerfile on the base branch.") and "Instance default" ("ghcr.io/example/base:1"), in this order

#### Scenario: New project on the default image
- **WHEN** a default image is configured and a board member creates a project with "Instance default"
- **THEN** the project is stored without an image reference

#### Scenario: Image choice without reference
- **WHEN** a board member saves "Image" with an empty reference
- **THEN** the form shows the error "Enter an image reference." under the reference field and nothing is stored

#### Scenario: No default configured
- **WHEN** no default image is configured
- **THEN** the form doesn't offer "Instance default"

### Requirement: Leaving the build source
Switching a project away from "Build from repository" SHALL cancel the project's running build and keep its build history.

#### Scenario: Switch to an image during a build
- **WHEN** build 4 of `DF` is running and a board member saves `DF` with "Image"
- **THEN** build 4 is `cancelled` and the build pages of builds 1 to 4 stay reachable

### Requirement: Default image
The control plane SHALL read the optional instance setting `sandbox.defaultImage`. Projects with the image source "Instance default" SHALL run it.

#### Scenario: Default image used
- **WHEN** `sandbox.defaultImage` is `ghcr.io/example/base:1` and project `DF` uses "Instance default"
- **THEN** runs of `DF` use `ghcr.io/example/base:1`

### Requirement: Project without usable image source
A project SHALL count as misconfigured when it uses "Instance default" and no default image is configured, or "Build from repository" and image builds are not enabled. At startup the control plane SHALL log one warning listing these projects; it SHALL still start. The project's settings page SHALL show the notice "No project image" naming the missing setting, and the chosen image source SHALL stay selected, described as not configured.

#### Scenario: Default image removed
- **WHEN** the operator removes `sandbox.defaultImage` while project `DF` uses "Instance default" and the control plane restarts
- **THEN** the startup log warns naming `DF`, and the settings page of `DF` shows the notice "No project image" with "DF uses the instance default image, but the instance configuration sets no sandbox.defaultImage. Its tasks stay queued. Choose another image source and save.", and "Instance default" stays selected, described as "Not configured: the instance sets no sandbox.defaultImage."

### Requirement: Continuation summary strategy of a project
A project SHALL have the setting `continuation_summary` with the values `mechanical` (default) and `minion`, editable by board members in the project form with a one-line explanation of each value and audited like other project edits. When the instance has no factory minion model, the form SHALL offer `minion` only to a project that already stores it, and SHALL then show that the mechanical summary is used until a minion model is set.

#### Scenario: New project
- **WHEN** a board member creates a project without touching the setting
- **THEN** the project has `continuation_summary: mechanical`
- **AND** the select "Continuation summary" showed "Mechanical (default)"

#### Scenario: Opting in
- **WHEN** a minion model is set and a board member sets `continuation_summary` to `minion`
- **THEN** the setting is stored and an audit entry records the old and new value

#### Scenario: Minion not configured
- **WHEN** a board member opens the form of a project with `continuation_summary: mechanical` and no minion model is set
- **THEN** the option "Minion — needs a factory minion model" is disabled
- **AND** the hint ends with "Minion needs a factory minion model under Model providers."

#### Scenario: Minion off
- **WHEN** a board member opens the form of a project with `continuation_summary: minion` and no minion model is set
- **THEN** the option "Minion" stays enabled and selected
- **AND** the form shows below the hint a warning notice with the title "Minion off" and the text "The mechanical summary is used until a factory minion model is set under Model providers."
- **AND** saving the form without changing the select keeps `continuation_summary: minion`

#### Scenario: Minion on
- **WHEN** a board member opens the form of a project and a minion model is set
- **THEN** both options are enabled and the form shows no "Minion off" notice

### Requirement: Continuation summary field in the project form
The project form SHALL show the setting as the select "Continuation summary" in a group "Agent runs", the last group of the General tab (after "Forge events"), with the options "Mechanical (default)" and "Minion" and the hint "Used when a new run cannot resume the agent's session. Mechanical: built from the transcript, no model call. Minion: the factory minion rewrites it after each run and receives the transcript."

#### Scenario: Field on the settings page
- **WHEN** a board member opens the General tab of a project's settings page
- **THEN** the last group is "Agent runs" with the select "Continuation summary", its two options and the hint

#### Scenario: Field in the new-project form
- **WHEN** a board member opens "New project"
- **THEN** the form shows the group "Agent runs" with "Mechanical (default)" selected

### Requirement: Sidecars tab
For `admin`, the project settings page SHALL have a Sidecars tab after Egress, without the "Save project" button; other users SHALL NOT see it. It SHALL list the project's sidecars in their order with name, image, ports, an "MCP" badge for MCP sidecars and their effective requests and limits (defaults included), and the sums of their CPU and memory requests and limits. Without sidecars it SHALL show an empty state "No sidecars yet" with an "Add sidecar" action.

#### Scenario: Two sidecars
- **WHEN** an admin opens the Sidecars tab of `DF`, which has sidecars `playwright` (requests `500m`/`1Gi`, limits `2`/`2Gi`) and `postgres` (no resources; chart defaults requests `100m`/`128Mi`, limits `1`/`1Gi`)
- **THEN** both are listed with image and ports, `playwright` has the "MCP" badge, `postgres` shows its values with "instance defaults", the totals read "Total for 2 sidecars", "Requests 600m CPU · 1152Mi" and "Limits 3 CPU · 3Gi", and there is no "Save project" button

#### Scenario: Empty state
- **WHEN** an admin opens the Sidecars tab of a project without sidecars
- **THEN** an empty state "No sidecars yet" explains sidecars and offers "Add sidecar"

#### Scenario: Board member without admin
- **WHEN** a user with only `board-member` opens `/projects/DF?tab=sidecars`
- **THEN** the page opens with the General tab open and shows no Sidecars tab

### Requirement: Sidecar page and list actions
For `admin`, "Add sidecar" SHALL open the sidecar page `/projects/<key>/sidecars/new`, and "Edit" or a sidecar's name SHALL open `/projects/<key>/sidecars/<name>`; the page SHALL have a "Sidecars" back link to the tab. Each add, edit, reorder ("Move up", "Move down") or delete ("Delete", confirmed) SHALL save on its own. Other users SHALL get `403` on these pages.

#### Scenario: Edit from the list
- **WHEN** an admin chooses "Edit" on `playwright` in the Sidecars tab of `DF`
- **THEN** `/projects/DF/sidecars/playwright` opens with the stored values and a "Sidecars" back link

#### Scenario: Sidecar page without admin
- **WHEN** a user with only `board-member` opens `/projects/DF/sidecars/new`
- **THEN** the request is refused with `403`

#### Scenario: Reorder
- **WHEN** an admin chooses "Move up" on `postgres`, listed after `playwright`
- **THEN** the order is stored and later runs start `postgres` first

#### Scenario: Delete a sidecar
- **WHEN** an admin chooses "Delete" on `playwright` and confirms "Delete sidecar playwright?"
- **THEN** `playwright` is removed from the list and task runs created afterwards start without it
