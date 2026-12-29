# Design workflow: PenPot and Playwright

Draft. PenPot is the master of the UI design. Agents compare the running web UI with the design through the PenPot MCP and the Playwright MCP, instead of a person comparing screens by hand.

## Setup

| Part | What it is | Notes |
|---|---|---|
| PenPot | Self-hosted, file "App Design" | Needs the PenPot tab open in a browser with the MCP plugin connected for the whole session. |
| PenPot MCP | `penpot` in the user scope | The URL carries a personal user token, so the server is not in `.mcp.json`. Add it with `claude mcp add --scope user --transport http penpot <URL with token>`. |
| Playwright MCP | `playwright-container` in `.mcp.json` (container from `compose.yml`) or `playwright` (local, pinned) | Real Chromium with viewport control (`browser_resize`). The container pins browser, libraries and MCP in one image. |
| App | `just serve-local` | `http://127.0.0.1:8080`, login `admin@example.com` / `password`, scripted traffic with `--demo-flows` ([development.md](development.md), section 6). |

### Check the setup

Run these before the first comparison of a session:

1. `/mcp` lists `penpot` and one of `playwright` (local) or `playwright-container` as connected. A server missing here is not configured in any scope.
2. PenPot: open any file of the team in the browser, open the MCP plugin and connect it. Then run `penpot.currentFile.name` through `execute_code`; if it isn't `App Design`, open that file with `await penpotMgmt.openFile(<id>)` (the id from `(await penpotMgmt.listProjects())` → `project.listFiles()`). `penpot.currentFile.name` must then return `App Design` and `penpotUtils.getPages()` must list the pages of [The design file](#the-design-file). "Plugin tab appears to be suspended" means the tab is in the background: focus it and run `/mcp`.
3. Playwright: `browser_resize` to 1440 x 1000, open `http://127.0.0.1:8080/` and check with `browser_evaluate` that `innerWidth` is 1440. An error about a missing browser means step 2 or 3 of the Fedora setup below is open.
4. App: `curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8080/` returns `303` while `just serve-local` runs.

### Playwright in a container

`compose.yml` has a `playwright` service (`mcr.microsoft.com/playwright/mcp`, tag = pinned `@playwright/mcp` version). It is behind the `design` profile, so `just db` does not start it.

```bash
podman compose --profile design up -d playwright
```

- The MCP listens on `http://localhost:8931/mcp`. It only accepts the host name `localhost`; `127.0.0.1` answers `403`.
- Host networking: the browser reaches the web UI and Dex on `127.0.0.1`, which the OIDC login and the cookie without `Secure` need.
- Files the browser writes (screenshots, console logs) land inside the container. Screenshots are also returned inline.
- Change the image tag and the `@playwright/mcp@<version>` pin of the local entry together.
- Sandboxes usually have no container socket and an agent must not start a daemon. There the browser has to come from the sandbox image or a sidecar of the same pod.

### Playwright on Fedora (local install)

1. Install the browser libraries (the Playwright check prints Debian package names):

   ```bash
   sudo dnf install libX11-xcb libXrandr libXcomposite libXcursor libXdamage libXi libXext \
       libXfixes libXrender gtk3 pango atk cairo cairo-gobject gdk-pixbuf2 alsa-lib dbus-libs
   ```

2. The MCP server defaults to the Google Chrome channel. Pass `--browser chromium` in the `args` of `.mcp.json`.
3. The MCP expects a specific Chromium revision, which can differ from the one of a plain `npx playwright install`. `npx @playwright/mcp@0.0.83 install-browser chrome-for-testing` downloads the matching one.
4. Reconnect with `/mcp` after every change of the MCP configuration.

## The design file

One page per section; PenPot only draws the open page, so a page of about 1,000 shapes stays fast.

| Page | Content |
|---|---|
| Components | Variant sets `Status badge`, `Rail`, `Bottom bar`, `Create button` (phone floating create action), `Button`, `Task row`, `Icon button` (properties Icon, Size, State; every icon-only control on the boards is an instance), `Settings nav` (property Active; the settings sidebar on every settings board is an instance), `Tab` (Style Underline, Side, Boxed × State Active, Inactive, Focus; layer `count` hidden where a tab has none: details tabs, settings page tabs, modal side tabs, the create-issue Preview/Markdown tabs), `Artifact type badge` (text MD, PNG, TXT, …) |
| Components - Requests | Variant sets `Request card` (Kind Question, Approval, Push check exception, Create issue × State × Size Desktop, Phone), `Question option` (Control, State), `Answered option` (Mark), `Field tabs` (Active) |
| Chat | Chat conversation, subtasks tab with compaction notice; phone chat list, chat, details sheet (overview, subtasks) |
| Chat - New chat | New chat dialog and persona picker (partial boards: dialog only), new chat started; phone |
| Chat - Artifacts | Artifacts tab, scrolled, markdown split with sidebars collapsed; phone artifacts sheet and artifact page |
| Chat - Archive | Archived chats modal: list (full screen), transcript, artifacts, artifact opened (partial boards: modal only); phone |
| Tasks | Main task workspace, persona identity, profile menu (partial board: rail and menu) |
| Tasks - Transcript | Tool groups, tool details, user message with code, rate limited (partial boards: transcript, details) |
| Tasks - Diffs | Line diff of an opened edit tool call, diff block states (new file, same file twice, shortened, too large), phone with a long line (partial boards: transcript, blocks) |
| Tasks - Markdown | Markdown tables and inline code in agent and user bubbles, an artifact preview with a scrolling table; phone (partial boards: transcript, artifact view) |
| Tasks - Conversation flow | Approval pending, approved, denied (partial boards: transcript only); approval card states |
| Tasks - Questions | Question card per kind (single choice, multiple choice, text) and state: pending, Other open, field errors, answered (partial boards: cards only); phone |
| Tasks - Status | Stop and cancel (full screen); status `in_review`, reset workspace, reset while running (partial boards: details only); cancel and reset confirmations (dialog only); rename task (transcript only) |
| Tasks - Queue | Queued messages: many, editing one; phone |
| Tasks - Composer | The shared composer: message box, new chat, new task and the persona list (partial boards: box or dialog only); phone |
| Tasks - Details Overview | Details overview: awaiting dependencies (full screen); description collapsed and expanded, attached PR, dependencies collapsed, overview with base task, overview of a read-only subtask (partial boards: details only) |
| Tasks - Details Sidebar | Details runs: details collapsed (full screen); many runs, run usage, runs collapsed (partial boards: details only) |
| Tasks - Phone | Phone task list, sort, tasks of one project, new task, details sheet, profile menu (main component `Profile menu`) |
| Tasks - Phone, run control | Phone transcript, tool groups, stop from composer, stop and cancel; rate limited, reset workspace (partial boards: details sheet only); confirmations (dialog only) |
| Tasks - Memory | Memory part of a run card and its phone sheet, stored memory block (modal only), memory-loaded indicator (transcript only) |
| Tasks - Retention | Delete confirmation and its states (exporting, export failed), export warning (dialog only); task menu with Export, Reset workspace and Delete, Delete disabled with tooltip (header and menu only); deletion date with Keep, kept (details only); "deleted" marker on links and Memory of a deleted run (details only); deleted task page with the Deleted filter (full screen); phone delete confirmation and deleted task page |
| Chat - Retention | Archived chats modal with the chat menu (Unarchive, Export, Delete) and the Archived/Deleted toggle (full screen); deleted chats list with the deleted chat page (full screen); delete confirmation (dialog only); chat header with the Export menu (header and menu only) |
| Config - Project retention | Task retention group of the project settings General tab: admin with period and tasks due in 7 days, board member read-only, save confirmation (dialog only); phone (partial boards: main column only) |
| Tasks - Context usage | Context bar of a run card: running and ended run, colour thresholds (bars only), phone details sheet (partial boards: Runs section only) |
| Tasks - Sidecars | Sidecars section of the details Overview (details only), logs gone (section only), sidecar log modal (modal only) |
| Tasks - Artifacts | Artifacts of a task: details tab with cards, task list collapsed (full screen); split view Preview, Source, image (partial boards: transcript and collapsed details); bookmarkable artifact page; phone details sheet (sheet only) and artifact page |
| Tasks - Subtasks | Task tree: Subtasks tab with progress and per-subtask chips, done/total chip on task rows |
| Tasks - Filter and new task | New task (full screen); project filter, sort tooltip and menu (partial boards: task list and menu); new task options and branch held (dialog only) |
| Tasks - Toasts and focus | Error toast (full screen); toast tones (toasts only); task head focused after selection (head only); phone error toast; phone board alert |
| Request Inbox | Request inbox, deny always, create-issue request states; phone |
| Config - Projects | Projects: two-line list rows, project settings general (full screen); saved, security (partial boards: main column only); new-project modal (modal only); phone |
| Config - Project integrations | Integrations tab (full screen) and its subscription states (partial boards: main column only) |
| Config - Project integrations off | Integrations tab without the feature, publicUrl, webhook support or forge integration, with unrestricted URLs (partial boards: main column only); phone |
| Config - Project egress | Egress tab (full screen) and its states (partial boards: main column only); phone |
| Config - Project sidecars | Sidecars tab (full screen), empty (main column only), delete confirmation (dialog only); sidecar page with the Playwright example (full screen) and with field errors (main column only); phone |
| Config - Project image | General tab with image source and build list (full screen); image source states (Sandbox group only); no project image notice (header, notice and Sandbox group); phone |
| Config - Image build page | Build page running with live log, details column, Wrap lines and Follow switches (full screen); failed and succeeded with dropped log (main and details columns); task waiting for an image build (details only); phone |
| Config - Personas | Personas: cards (full screen), identity (main column only), edit modal and its states (modal only); phone edit sheet |
| Config - Personas Signing | Grouped persona edit modal with the Commits group (modal only); Commits group states (group only); rotate key confirmations (dialog only); "Verify key on Forgejo" dialog and its states (dialog only); phone edit sheet |
| Config - Persona page | Persona settings page: general, with a model error, commits (main column only); system prompt in the split, preview and editor views and the Markdown field states (partial boards); new persona modal (modal only); phone |
| Config - Skills | Skills: list (full screen), empty list (main column only), new-skill modal with an error (modal only), delete confirmation (dialog only); phone skill page |
| Config - Skill page | Skill page: general (full screen); built-in, content, files with a path error and a Markdown file, versions (main column only); Skills tab of the persona page and of the project settings page (main column only) |
| Config - Credentials | Credentials: list rows with kinds and OAuth rows (full screen); new with invalid secret reference, new with scheme choice, edit of a removed store, new GitHub App, edit with GitHub App errors, new Forgejo OAuth application, edit with Forgejo OAuth errors, disconnect confirmation (dialog only); OAuth credential page connected (full screen), not connected and authorization needed with the board alert, list with OAuth states (main column only); error page (not found), OAuth callback error |
| Config - MCP OAuth | MCP servers with OAuth: new server modal per client choice with errors, edit with the connection state (modal only); owned credential page connected (full screen), client credentials authorization needed, unowned reference, list rows with the board alert, delete refused (main column only) |
| Config - Model providers | Model providers: two-line list rows (full screen); new provider modal per credential scheme (modal only); provider settings page general, models, model errors (main column only) |
| Config - Model provider kind | Provider kind: new provider modal with the Mistral preset (modal only); kind Mistral with another wire API (form column only); provider settings page general of a Mistral provider (main column only) |
| Config - Factory minion | Factory minion panel on the model providers list: off (full screen), on with reasoning effort suggestions (main column only), invalid effort (panel only); phone panel |
| Config - MCP Servers | MCP servers: two-line list rows (full screen); new server modal per credential scheme with errors, edit (modal only); project tab MCP servers (full screen), none registered (panel only); phone project tab and form sheet; OAuth connection states (main column only) |
| Config - Continuation summary | Project settings general with the group "Agent runs" (full screen); minion off notice, minion not configured with the disabled option (partial boards: group only) |
| Config - Project memory | Memory tab of the project settings page (full screen); empty, memory off, filter open (main column only); edit and new memory modals (modal only); delete confirmation (dialog only); phone |
| Config - Project memory undo | Memory tab filtered by a run (main column only); undo confirmation (dialog only); undo result with skipped memories (main column only) |
| Config - Routines | Routines: list (full screen); new routine with next-firing preview, edit with an invalid schedule (modal only); delete confirmation (dialog only); task details created by a routine and by a deleted routine (partial boards: details Properties only); phone list and form sheet |
| Empty states | One board per empty state |
| Network | Egress rules: table with task entries (full screen); deny rule listed, search (partial boards: main column only); new and edit modals (modal only) |
| Network - Graph | Traffic view: live traffic (full screen); node hover (graph panel and popover); allow modals (modal only); deny always (events panel only) |
| Network - Table | Traffic view events table: scrolled (events panel only); narrow table with the row menu, allowed and blocked row (events panel and menu) |
| Rejected | Boards that are not built and not planned |

Colours are tokens in the sets `light` and `dark` (theme `Mode`). Light boards bound to tokens preview in dark by switching the theme; there are no separate dark boards. Tokens are not shared with other files, so the components and tokens stay in this one file.

Every element with a component on "Components" or "Components - Requests" is an instance on the boards, also inside a detached copy; a new element that repeats across boards gets a component there first. Detach only the part whose structure differs (for example a card body in a state no variant shows) and keep its buttons, tabs and badges as instances.

## Comparing a view

```mermaid
flowchart TD
    A[Pick a view from the mapping] --> B[PenPot: board CSS, HTML and PNG]
    A --> C[Playwright: resize, open the route in the required state]
    C --> D[Screenshot and computed styles of the page]
    B --> E[Match elements by text and role]
    D --> E
    E --> F[Defect list without the known deviations]
    F --> G{Defects in scope?}
    G -- yes --> H[Fix the web UI, repeat from C]
    G -- no --> I[Done]
    F -. design is wrong .-> J[Update the design in PenPot]
```

- `penpot.generateStyle` and `penpot.generateMarkup` return flex layout, paddings, gaps, sizes and hex colours of a board. `export_shape` returns a PNG.
- Compare by token name first: a CSS token has the name of its PenPot token (`color.status.running.bg` is `status-running-bg`, so `bg-status-running-bg`; `color.border` is `border`, so `border-border`), then by value. `docs/design-system.md`, "PenPot mapping", lists every pair and the tokens that exist on one side only.
- A pixel diff of the two screenshots only finds places to look. The defect list comes from the structured comparison.
- The design is the master. If the app is right on purpose, change the design in PenPot and do not file a defect.

## Known issues

PenPot issues (tab freezes, page budget, storage resets, token bindings, child order, text centring) and how to work around them: skill `penpot`, "API gotchas".

| Issue | Effect | Handling |
|---|---|---|
| `@playwright/mcp@latest` depends on an alpha Playwright and wants its own Chromium revision | Browser start fails with a missing revision | Pin the version, or use the container. |
| Obscura: fixed 1280 px viewport, no web fonts, no event stream, no graph lines | Comparisons were wrong | Replaced by Playwright. |

## Known deviations

The implementation deviates from the design on purpose; the OpenSpec changes record why. An agent does not report these as defects.

- Elements of the "Rejected" page are not built (request URL, query parameters, headers, response details; "Last matched" and "Matched N requests").
- The traffic page filters by persona and task, not by sandbox, and labels sandboxes with task key and run number.
- "Network · allow a blocked host" is superseded by "Network · allow from a row, with scope" (`iter2-egress-approvals`): the destination is read-only, the dialog has a scope, and only `not-allowlisted` rows (not IP literals) offer "Allow".
- The row action "+ Allow" is a text button like "Details" and "Rule", not the board's outlined button.
- The popover of a blocked graph node opens below the node inside the graph panel; the board places it to the right, outside the panel.
- The "Allow egress" dialog uses the shared form modal width (576 px) like the allowlist forms; the board is 480 px wide.
- After *Create rule* the traffic page shows the "Rule created" toast only; rows keep their verdict (no "Rule added" state): a row is an event that already happened.
- Approval cards show the summary line and the scope picker only for a registered approval type. `serve` registers none yet, so approvals render with the reason, the comment field and the buttons only.
- Tool rows show title, kind and status. The values on the right of the board's tool rows (duration "0.1s", `+1 −1` of an edit, "2 failed · 18s") are not built; the transcript carries no timings or diff statistics per tool call.
- The key panel of the "Lifecycle events" group uses the white panel surface with a border; the boards fill it grey. The primary button of the subscription editor is the accent button of the form footer; the boards draw it dark.
- After a rejected subscription (422) submitted with Enter, the focused URL input keeps its previous value, not the submitted one. This is the htmx morph behavior of every form of the dialog (the project form behaves the same); the submit button keeps the value.
- The task counts of the project list stay underlined accent links in mono; the board "Settings · projects, two-line rows (1350)" draws them as plain numbers in status tones (`ui-settings-list-rows`).
- The "Context" panel in the Overview of the Chat boards (and its "Project context" link) is obsolete: `iter3-project-context` is rejected (#146), and planning knowledge comes from project skills (`iter4-skills`). Do not build it. Drop the panel from the Chat boards (at least "Chat · conversation" and "Phone · chat details") the next time they are changed.
- To be filled in during the first comparisons: segmented control style, "Rows" selector, panel titles, subtitle and button icons on the traffic page.

## Mapping views to boards

One row per view. The agent reads it to know the PenPot page and board, the route, the data it needs and the viewport.

The boards of a change in progress are listed in its `openspec/changes/<name>/design-boards.md` (written by `/prepare-change`, same columns). `/complete-change` moves those rows here.

The rows with the route `/personas/<id>/edit` are the boards of the persona edit modal, which the persona settings page ("Config - Persona page") replaced: the route answers 404 now, and the Commits group boards of "Config - Personas Signing" show what the Commits tab holds.

| Board (page / name) | Route | Data | Viewport |
|---|---|---|---|
| Network - Graph / Network · live traffic (interactive) | `/egress/log` | `--demo-flows` | 1440 |
| Network - Table / Network · scrolled | `/egress/log` | `--demo-flows`. Partial board: events panel only | 1440 |
| Network - Table / Network · narrow table, actions menu | `/egress/log` | `--demo-flows`; menu of an allowed row open. Partial board: events panel (narrow, 520 px) and menu | 1280 |
| Network - Graph / Network · allow from a row, with scope | `/egress/log` | `--demo-flows`; a `not-allowlisted` event of a run, "Allow" clicked. Partial board: modal only | 1440 |
| Network - Table / Network · narrow table, blocked row menu | `/egress/log` | `--demo-flows`; menu of a `not-allowlisted` row open. Partial board: events panel (narrow, 520 px) and menu | 1280 |
| Network - Graph / Network · allow from a graph node (hover) | `/egress/log` | `--demo-flows`; pointer on a blocked node. Partial board: graph panel and popover | 1440 |
| Network - Graph / Network · allow from a graph node, across tasks | `/egress/log` | `--demo-flows`; blocked node with denied edges from two tasks of one project, "Allow" clicked. Partial board: modal only | 1440 |
| Network / Egress rules · table with task entries | `/egress/allowlist` | manual seed (not built): instance, project and task `http-host` entries | 1440 |
| Network / Egress rules · deny rule listed | `/egress/allowlist` | manual seed (not built): `http-host` entries and deny rule `*.datadoghq.com`. Partial board: main column only | 1440 |
| Network / Egress rules · new rule, allow | `/egress/allowlist` | "New egress rule" clicked. Partial board: modal only | 1440 |
| Network / Egress rules · new rule, deny | `/egress/allowlist` | "New egress rule" clicked, Deny selected. Partial board: modal only | 1440 |
| Network / Egress rules · search and pages | `/egress/allowlist?page=2` | manual seed (not built): 33 rules, the last of them deny rule `*.datadoghq.com`. Partial board: main column only | 1440 |
| Network / Egress rules · search results | `/egress/allowlist?q=github` | as Egress rules · search and pages. Partial board: main column only | 1440 |
| Network / Egress rules · edit rule | `/egress/allowlist` | as Egress rules · table with task entries; edit button of `registry.npmjs.org` (Project DF) clicked. Partial board: modal only | 1440 |
| Network / Egress rules · edit rule, task | `/egress/allowlist` | as above; edit button of task rule `pypi.org` (DF-7) clicked, "Applies to" opened. Partial board: modal and options only | 1440 |
| Network / Egress rules · edit deny rule | `/egress/allowlist` | deny rule `*.datadoghq.co`; its edit button clicked. Partial board: modal only | 1440 |
| Network / Egress rules · edit cluster service | `/egress/allowlist` | project cluster service `nativelink/scheduler` (port 8980) of `DF`; its edit button clicked. Partial board: modal only | 1440 |
| Network / Egress rules · edit rule, already exists | `/egress/allowlist` | instance rule `github.com:443` and project rule `github.com:443` of `DF`; the project rule edited to "Every project (instance)" and saved. Partial board: modal only | 1440 |
| Network - Graph / Network · deny rule and deny always | `/egress/log` | `--demo-flows` and deny rule `*.datadoghq.com`; a denied event of a matching host. Partial board: events panel only | 1440 |
| Tasks / Desktop · light | `/tasks/<id>` | fixture task DF-12 (not built) | 1440 |
| Tasks - Status / Desktop · in review | `/tasks/<id>` | manual seed (not built): task `in_review`, Status menu open. Partial board: details only | 1440 |
| Tasks - Details Sidebar / Desktop · runs collapsed | `/tasks/<id>` | manual seed (not built): task with runs. Partial board: details only | 1440 |
| Tasks - Details Overview / Desktop · awaiting dependencies | `/tasks/<id>` | manual seed (not built): task DF-23 `awaiting_dependencies` (persona Grace), created by the agent of DF-19 (persona CEO) with parent DF-19; dependencies DF-20 (`completion`, satisfied) and DF-22 (`done`, not satisfied); dependant DF-24 (`done`); no runs, no PR | 1440 |
| Tasks - Details Overview / Desktop · dependencies collapsed | `/tasks/<id>` | as Desktop · awaiting dependencies after DF-22 is done; DF-23 `running` with run #1. Partial board: details only | 1440 |
| Tasks - Details Overview / Desktop · overview, base task | `/tasks/<id>` | as Desktop · dependencies collapsed; DF-23 created with `base_task: DF-20`; no subtasks, no artifacts (no tabs). Partial board: details only | 1440 |
| Tasks - Diffs / Transcript · edit diff | `/tasks/<key>` | manual seed (not built): agent message, tool group with Read `src/cart/lines.ts` and Edited `src/cart/total.ts` opened; one diff, +3 −2, two hunks with a "⋯ 11 unchanged lines" gap. Partial board: transcript only | 1440 |
| Tasks - Diffs / Diff block · states | `/tasks/<key>` | manual seed (not built): four opened diff blocks: new file `docs/setup.md` (+3); two diffs of `src/money.rs` in one block (+2 −2, gap "⋯"); shortened `src/cart/cart.ts` (+1 −1, note); too large `src/generated/schema.ts`. Partial board: blocks only | 1440 |
| Tasks - Diffs / Diff block · highlighted | `/tasks/<key>` | manual seed (not built): new file `docs/setup.md` (+3: `## Install`, an empty line, a line with inline code); `src/lib.rs` (+3 −2: a changed line inside a `/* … */` comment, a `debug!` line with a string, `cents.round()` replaced by `(cents + 0.5).floor()`, changed words emphasised); default code theme `Dark Factory`. Partial board: blocks only | 1440 |
| Tasks - Diffs / Phone · diff, long line | `/tasks/<key>` | manual seed (not built): opened Edited `src/cart/total.ts` with an added line of over 100 characters | 390 |
| Tasks - Diffs / Transcript · interrupted and truncated | `/tasks/<key>` | manual seed (not built): run #1 with an agent message, a tool group with Read `src/cart/lines.ts` (completed) and Edited `src/cart/total.ts` (interrupted), interrupted by Peter Kurfer; run #2 with a message cut at the 1 MiB cap and a message interrupted while streaming, interrupted by Peter Kurfer; run #3 `sandbox_lost` with detail "pod df-run-3 was evicted (node shutdown)" while a message streams. Partial board: transcript only | 1440 |
| Tasks - Diffs / Phone · interrupted turn | `/tasks/<key>` | manual seed (not built): task DF-12 `running` (an interrupt changes no status); an agent message, then a thought interrupted while streaming, interrupted by Peter Kurfer | 390 |
| Tasks - Details Overview / Desktop · overview, read-only subtask | `/tasks/<id>` | as Desktop · overview, base task; DF-23 created with `base_task: DF-20` and `read_only: true` (empty branch), `running`. Partial board: details only | 1440 |
| Tasks - Subtasks / Desktop · subtasks tab | `/tasks/<id>` | task DF-12 `running` with direct subtasks DF-13 `completed`, DF-16 `in_review`, DF-17 `running` (two subtasks of its own, one `completed`), DF-18 `cancelled`; Subtasks tab open; DF-12 row chip 2/3 | 1440 |
| Tasks - Subtasks / Task list · tree, roots collapsed | `/tasks` | Active chip; top-level DF-15 `queued`, DF-14 `running` (1/4), DF-12 `running` (2/3, two tasks below need you), DF-11 `in_review` with PR (needs you), WEB-3 `queued`, DF-9 `rate_limited`, DF-8 `failed` (1/3, two below need you), DF-10 `completed` (2/3, one below needs you). Partial board: task list column only | 390 |
| Tasks - Subtasks / Task list · tree, one level open | `/tasks?open=DF-12` | as above; DF-12 open: DF-13 `completed`, DF-16 `in_review` with PR (needs you), DF-17 `running` (1/2, DF-22 needs you), DF-18 `cancelled`. Partial board: task list column only | 390 |
| Tasks - Subtasks / Task list · drilled into DF-17 | `/tasks?parent=DF-17` | as above; DF-17 with DF-21 `completed` and DF-22 `waiting`. Partial board: task list column only | 390 |
| Tasks - Subtasks / Desktop · mark done confirmation | `/tasks/<id>` | DF-30 `waiting`; DF-33 `running` without PR, PR of DF-34 closed without a merge, forge gives no answer for the PR of DF-35; "Mark done" pressed. Partial board: dialog only | 1440 |
| Tasks - Subtasks / Desktop · mark done confirmation, unknown only | `/tasks/<id>` | forge unreachable; only subtask DF-31 of DF-30 `in_review` with PR; "Mark done" pressed. Partial board: dialog only | 1440 |
| Tasks - Subtasks / Phone · mark done confirmation | `/tasks/<id>` | as Desktop · mark done confirmation. Partial board: dialog only | 390 |
| Tasks - Queue / Desktop · many queued messages | `/tasks/<id>` | manual seed (not built): 7 queued messages | 1440 |
| Tasks - Details Sidebar / Desktop · many runs | `/tasks/<id>` | manual seed (not built): task with 8 runs, description of 5 lines. Partial board: details only | 1440 |
| Tasks - Conversation flow / Desktop · conversation flow · approval pending | `/tasks/<key>` | task DF-12 with a pending registered network-access approval; scopes, optional comment, Approve and Deny. Partial board: transcript only | 1440 |
| Tasks - Conversation flow / Desktop · conversation flow · approval approved | `/tasks/<key>` | same approval granted for this task; outcome and decider, no decision form. Partial board: transcript only | 1440 |
| Tasks - Conversation flow / Desktop · conversation flow · approval denied | `/tasks/<key>` | same approval denied with a reason; outcome and decider, no decision form. Partial board: transcript only | 1440 |
| Tasks - Conversation flow / Preview only · conversation flow · approval states · light | `/tasks/<key>` | as the approval boards: `network-access` approval pending, approved, denied. Partial board: cards only | 1440 |
| Tasks - Questions / Question card · single choice | `/tasks/<key>`, `/requests` | demo seed: DF-7 with a blocking single-choice question (PostgreSQL 17 and 16 with descriptions, 18 beta, Other): pending (`Request card` instance), Other open and focused, error "Choose one option.", answered (`Request card` instance). Partial board: cards only | 1440 |
| Tasks - Questions / Question card · multiple choice | `/tasks/<key>`, `/requests` | demo seed: DF-9 with a blocking multiple-choice question, `min_selected` 1, `max_selected` 3: pending, error "Choose at most 3 options." with four checked, answered with `api` and "Other: also the CLI". Partial board: cards only | 1440 |
| Tasks - Questions / Question card · text | `/tasks/<key>`, `/requests` | demo seed: DF-7 with a blocking text question: Write tab with a Markdown draft, Preview tab, error "Write an answer.", answered. Partial board: cards only | 1440 |
| Tasks - Questions / Phone · question cards (390) | `/requests` | as the question boards: single choice pending, multiple choice pending, text pending, single choice answered; scrolled page | 390 |
| Request Inbox / Preview only · create-issue request states · light | `/chats/<key>`, `/requests` | manual seed (not built): chat DF-25-CHAT with `create-issue` requests (title, labels `bug`, `auth`, `ios`, Markdown body with a list, inline code and a link): pending with Preview (Markdown tab hovered), pending with Markdown selected and focused, pending with a long body (panel scrolls), approved (issue #57 created), denied with a note | 1440 |
| Request Inbox / Phone · create-issue request card (390) | `/requests` | as above; pending request with a long body | 390 |
| Tasks - Status / Desktop · stop and cancel | `/tasks/<id>` | manual seed (not built): task `running` with an active run, 2 queued messages, PR; Status menu open | 1440 |
| Tasks - Status / Desktop · cancel task confirmation | `/tasks/<id>` | as Desktop · stop and cancel; "Cancel task…" chosen. Partial board: dialog only | 1440 |
| Tasks - Status / Desktop · reset workspace | `/tasks/<id>` | manual seed (not built): task `waiting` with ended runs; Status menu open. Partial board: details only | 1440 |
| Tasks - Status / Desktop · reset workspace confirmation | `/tasks/<id>` | as Desktop · reset workspace; "Reset workspace…" chosen. Partial board: dialog only | 1440 |
| Tasks - Status / Desktop · reset workspace while running | `/tasks/<id>` | as Desktop · stop and cancel; Status menu open. Partial board: details only | 1440 |
| Tasks - Status / Desktop · rename task, generate title states | `/tasks/<id>` | as Desktop · rename task (DF-12, description set); rename open. States top to bottom: idle, running, minion off (tooltip), empty description (tooltip), call failed, phone 390. Partial board: header only | 1440, 390 |
| Tasks / Desktop · profile menu | `/tasks/<id>` | as Desktop · light; avatar on the rail clicked (component `Profile menu`, main in Tasks - Phone / Phone · profile menu; entries name and role, Docs, Log out, version). Partial board: rail and menu only | 1440 |
| Tasks - Phone / Phone · profile menu | `/tasks` | avatar clicked | 390 |
| Tasks - Transcript / Desktop · rate limited, resumes | `/tasks/<id>` | manual seed (not built): task `rate_limited` with resume time 04:30, resume count 2 of `runs.maxAutoResumes` 3, run #2 `rate_limited`. Partial board: transcript and details | 1440 |
| Request Inbox / Requests · inbox | `/requests` | manual seed (not built): pending `push-check-exception` request (DF-17, two findings), pending `network-access` approval, blocking single-choice question | 1440 |
| Request Inbox / Requests · deny always | `/requests` | manual seed (not built): pending `network-access` request of DF-7 for `http-intake.logs.us5.datadoghq.com:443` | 1440 |
| Tasks - Memory / Run details · memory section | `/tasks/<key>`, `/chats/<key>` | run that got 1 pinned and 2 indexed memories, created `m57` and deleted `m50`. Partial board: Runs section only | 1440 |
| Tasks - Memory / Run details · memory block | `/tasks/<key>`, `/chats/<key>` | as Run details · memory section (block of DF-31 run 2); "Show block" clicked. Partial board: modal only | 1440 |
| Tasks - Memory / Transcript · memory loaded | `/tasks/<key>` | run 2 with a memory-loaded event (1 pinned, 37 in index). Partial board: transcript only | 1440 |
| Tasks - Memory / Phone · details sheet, memory | `/tasks/<key>` | as Run details · memory section; details sheet open. Partial board: Runs section only | 390 |
| Tasks - Context usage / Run details · context bar | `/tasks/<key>`, `/chats/<key>` | run #8 `running`, 142000 of 200000 (71%); run #7 `completed`, 180000 of 200000 (90%); factory minion without bar. Partial board: Runs section only | 1440 |
| Tasks - Context usage / Run details · context bar colours | `/tasks/<key>` | four runs at 98k/200k (49%), 100k/200k (50%), 190k/200k (95%), 210k/200k (100%, window exceeded). Partial board: context block only | 1440 |
| Tasks - Context usage / Phone · details sheet, context bar | `/tasks/<key>` | as Tasks - Memory / Run details · memory section, run #8 at 142000 of 200000; details sheet open. Partial board: Runs section only | 390 |
| Tasks - Phone / Phone · task list | `/tasks` | fixture tasks (not built) | 390 |
| Tasks - Phone, run control / Phone · stop and cancel | `/tasks/<id>` | as Desktop · stop and cancel; details sheet and Status menu open | 390 |
| Tasks - Phone, run control / Phone · cancel task confirmation | `/tasks/<id>` | as Desktop · stop and cancel; "Cancel task…" chosen. Partial board: dialog only | 390 |
| Tasks - Phone, run control / Phone · reset workspace | `/tasks/<id>` | as Desktop · reset workspace; details sheet and Status menu open. Partial board: details sheet only | 390 |
| Tasks - Phone, run control / Phone · reset workspace confirmation | `/tasks/<id>` | as Desktop · reset workspace; "Reset workspace…" chosen. Partial board: dialog only | 390 |
| Tasks - Phone, run control / Phone · reset workspace while running | `/tasks/<id>` | as Desktop · stop and cancel; details sheet and Status menu open. Partial board: details sheet only | 390 |
| Tasks - Phone, run control / Phone · stop from composer | `/tasks/<id>` | task `running`, message box empty | 390 |
| Tasks - Phone, run control / Phone · rate limited, resumes | `/tasks/<id>` | as Desktop · rate limited, resumes; details sheet open. Partial board: details sheet only | 390 |
| Request Inbox / Phone · requests | `/requests` | as Requests · inbox | 390 |
| Request Inbox / Phone · requests, deny always | `/requests` | as Requests · deny always | 390 |
| Config - Projects / Settings · projects, two-line rows (1350) | `/projects` | `just serve-local` + `just seed-demo`; pointer on the first row | 1350 |
| Config - Projects / Projects · new project | `/projects` | as Settings · projects, two-line rows (1350); "New project" clicked. Partial board: modal only | 1440 |
| Config - Projects / Projects · settings page, general | `/projects/<key>` | `just serve-local`, login as `admin@example.com`; project `DF` with a forge credential; wake setting `members` (default) | 1440 |
| Config - Projects / Projects · settings page, saved | `/projects/<key>` | as above; "Save project" clicked without changes. Partial board: main column only | 1440 |
| Config - Projects / Projects · settings page, security | `/projects/<key>?tab=security` | as Projects · settings page, general; default policy; groups "Push checks" and "Branches" (branch rewrites `with-lease`, agent branches `renovate/**`, `dependabot/**`). Partial board: main column only | 1440 |
| Config - Projects / Projects · settings page, security, invalid glob | `/projects/<key>?tab=security` | as above; `deploy/[` added as fifth glob and saved. Partial board: main column only | 1440 |
| Config - Project image / Projects · settings page, image build | `/projects/<key>` | project `DF` with source "Build from repository"; builds #3 `running`, #2 `failed`, #1 `succeeded`, started by Jane Doe | 1440 |
| Config - Project image / Projects · image source states | `/projects/<key>` | Image with empty reference saved; Instance default (`sandbox.defaultImage` `ghcr.io/example/base:1`); `imageBuild.pushSecret` unset; "Build from repository" chosen before the first save. Partial board: Sandbox group only | 1440 |
| Config - Project image / Projects · settings page, no project image | `/projects/<key>` | `DF` on "Instance default", no `sandbox.defaultImage`. Partial board: header, notice and Sandbox group | 1440 |
| Config - Project image / Phone · project settings, image build | `/projects/<key>` | as Projects · settings page, image build; scrolled to Sandbox | 390 |
| Config - Image build page / Build page · running, live log | `/projects/<key>/builds/<n>` | build #3 of `DF` `running`, builder output with step lines and HTML in a line; Wrap lines off, Follow on | 1440 |
| Config - Image build page / Build page · failed, succeeded with dropped log | `/projects/<key>/builds/<n>` | build #2 `failed` before its pod (missing Containerfile at `9e3d1aa`); build #1 `succeeded` with digest, 15 MiB of output. Partial board: main and details columns | 1440 |
| Config - Image build page / Task details · waiting for image build | `/tasks/<key>` | task DF-23 `queued`, `DF` builds its image, latest build #2 `failed`. Partial board: details only | 1440 |
| Config - Image build page / Phone · build page | `/projects/<key>/builds/<n>` | as Build page · running, live log | 390 |
| Config - Project integrations / Projects · settings page, integrations | `/projects/<key>?tab=integrations` | `just serve-local`, login as `admin@example.com`; two subscriptions (all event types, last delivery `HTTP 204`; three event types, last delivery `HTTP 503`; needs receivers that answer so); `publicUrl` set, forgejo plugin with a webhook secret | 1440 |
| Config - Project integrations / Projects · settings page, integrations, secret revealed | `/projects/<key>?tab=integrations` | as above; "Show secret" clicked. Partial board: main column only | 1440 |
| Config - Project integrations / Projects · settings page, integrations, secret copied | `/projects/<key>?tab=integrations` | as above over HTTPS or a loopback host; "Copy secret" clicked (within 2 s). Partial board: main column only | 1440 |
| Config - Project integrations / Projects · settings page, integrations, copying needs HTTPS | `/projects/<key>?tab=integrations` | as above, opened over plain `http://` on a non-loopback host. Partial board: main column only | 1440 |
| Config - Project integrations off / Projects · settings page, integrations, no forge integration | `/projects/<key>?tab=integrations` | project whose repository host matches no forge integration, or without a forge credential. Partial board: main column only | 1440 |
| Config - Project integrations off / Projects · settings page, integrations, no webhook support | `/projects/<key>?tab=integrations` | serving plugin without a `webhooks` export (manual seed, not built). Partial board: main column only | 1440 |
| Config - Project integrations off / Projects · settings page, integrations, no publicUrl | `/projects/<key>?tab=integrations` | control plane without `publicUrl` (`serve --no-cluster` without auth). Partial board: main column only | 1440 |
| Config - Project integrations / Projects · settings page, integrations, new subscription | `/projects/<key>?tab=integrations` | as Projects · settings page, integrations with one subscription; "New subscription" clicked, URL and event types filled. Partial board: main column only | 1440 |
| Config - Project integrations / Projects · settings page, integrations, invalid URL | `/projects/<key>?tab=integrations` | as above; `https://10.0.4.12/hooks/df` submitted. Partial board: main column only | 1440 |
| Config - Project integrations / Projects · settings page, integrations, delete subscription | `/projects/<key>?tab=integrations` | as Projects · settings page, integrations; trash icon of the second subscription clicked. Partial board: main column only | 1440 |
| Config - Project integrations / Projects · settings page, integrations, empty | `/projects/<key>?tab=integrations` | as Projects · settings page, integrations without subscriptions. Partial board: main column only | 1440 |
| Config - Project integrations off / Projects · settings page, integrations, feature off | `/projects/<key>?tab=integrations` | control plane without `lifecycleEvents.signingKeyFile` (no key panel), with subscriptions | 1440 |
| Config - Project integrations off / Projects · settings page, integrations, unrestricted URLs | `/projects/<key>?tab=integrations` | control plane started with `--unrestricted-project-subscriptions` (`dev-tools` build). Partial board: main column only | 1440 |
| Config - Projects / Phone · project settings page, general | `/projects/<key>` | as Projects · settings page, general | 390 |
| Config - Project integrations off / Phone · project settings page, integrations | `/projects/<key>?tab=integrations` | as Projects · settings page, integrations | 390 |
| Config - Project egress / Projects · settings page, egress | `/projects/<key>?tab=egress` | manual seed (not built): `DF` rules `*.crates.io`, `registry.npmjs.org`, `github.com`, task rule `pypi.org` (DF-7); `OPS` rule `registry.npmjs.org`; instance rules `api.anthropic.com`, `github.com`, deny rule `*.datadoghq.com` | 1440 |
| Config - Project egress / Projects · settings page, egress, instance rules open | `/projects/<key>?tab=egress` | as above; "Also applies (instance)" expanded. Partial board: main column only | 1440 |
| Config - Project egress / Projects · settings page, egress, empty | `/projects/<key>?tab=egress` | project without own rules; instance rules as above. Partial board: main column only | 1440 |
| Config - Project egress / Projects · settings page, egress, make global | `/projects/<key>?tab=egress` | as Projects · settings page, egress; "Make global" of `registry.npmjs.org` clicked. Partial board: main column only | 1440 |
| Config - Project egress / Phone · project settings page, egress | `/projects/<key>?tab=egress` | as Projects · settings page, egress | 390 |
| Config - Project memory / Memory · tab | `/projects/<key>?tab=memory` | project `DF`, login as admin; memories `m55` (project, replaced by DF-40 run 1, created by DF-12-CHAT run 4), `m57` (persona `linus`, DF-31 run 2), `m42` (project, pinned, Peter Kurfer), `m53` (persona `woz`, edited by Peter Kurfer, created by DF-12-CHAT run 3) | 1440 |
| Config - Project memory / Memory · empty | `/projects/<key>?tab=memory` | project without memories. Partial board: main column only | 1440 |
| Config - Project memory / Memory · memory off | `/projects/<key>?tab=memory` | as Memory · tab; "Memory on" switched off. Partial board: main column only | 1440 |
| Config - Project memory / Memory · filter open | `/projects/<key>?tab=memory&scope=<persona id>&pinned=on` | as Memory · tab, plus `m57` pinned; "Filter" open with Scope `Linus` and "Pinned only" (2 active filters). Partial board: main column only | 1440 |
| Config - Project memory / Memory · edit | `/projects/<key>?tab=memory` | as Memory · tab; row `m55` clicked; editor bundle embedded. Partial board: modal only | 1440 |
| Config - Project memory / Memory · new, secret found | `/projects/<key>?tab=memory` | "New memory" clicked, summary "Deploy key for the staging cluster", content with an OpenSSH private key, "Create" clicked. Partial board: modal only | 1440 |
| Config - Project memory / Memory · delete confirmation | `/projects/<key>?tab=memory` | as Memory · edit; "Delete" clicked. Partial board: dialog only | 1440 |
| Config - Project memory / Phone · project settings page, memory | `/projects/<key>?tab=memory` | as Memory · tab | 390 |
| Config - Project memory undo / Memory · run filter | `/projects/<key>?tab=memory&run=<run id>` | run 1 of `DF-40` (persona `linus`) created `m60`, replaced `m55`, deleted `m50` (persona scope). Partial board: main column only | 1440 |
| Config - Project memory undo / Memory · undo confirmation | `/projects/<key>?tab=memory&run=<run id>` | as Memory · run filter; "Undo memory changes of this run" clicked. Partial board: dialog only | 1440 |
| Config - Project memory undo / Memory · undo result, skipped | `/projects/<key>?tab=memory&run=<run id>` | as Memory · run filter, plus run 1 of `DF-41` replaced `m55` later and the persona scope of `linus` filled to 200; undo confirmed. Partial board: main column only | 1440 |
| Config - Projects / Phone · projects | `/projects` | projects (not built) | 390 |
| Config - Project image / Projects · settings page, image build | `/projects/<key>` | project `DF` with source "Build from repository"; builds #3 `running`, #2 `failed`, #1 `succeeded` (not built) | 1440 |
| Config - Project image / Projects · image source states | `/projects/<key>` | Image with empty reference saved; Instance default; `imageBuild.pushSecret` unset; "Build from repository" chosen before the first save. Partial board: Sandbox group only | 1440 |
| Config - Project image / Projects · settings page, no project image | `/projects/<key>` | `DF` on "Instance default", no `sandbox.defaultImage`. Partial board: header, notice and Sandbox group | 1440 |
| Config - Project image / Phone · project settings, image build | `/projects/<key>` | as Projects · settings page, image build; scrolled to Sandbox | 390 |
| Config - Image build page / Build page · running, live log | `/projects/<key>/builds/<n>` | build #3 of `DF` `running` (not built) | 1440 |
| Config - Image build page / Build page · failed, succeeded with dropped log | `/projects/<key>/builds/<n>` | build #2 `failed` before its pod; build #1 `succeeded` with 15 MiB of output. Partial board: main and details columns | 1440 |
| Config - Image build page / Task details · waiting for image build | `/tasks/<key>` | task DF-23 `queued`, latest build #2 of `DF` `failed`. Partial board: details only | 1440 |
| Config - Image build page / Phone · build page | `/projects/<key>/builds/<n>` | as Build page · running, live log | 390 |
| Tasks - Filter and new task / Desktop · task list sort | `/tasks` | fixture tasks (not built); pointer on the sort button (tooltip). Partial board: task list and tooltip | 1440 |
| Tasks - Filter and new task / Desktop · task list sort open | `/tasks` | as above; sort button clicked. Partial board: task list and menu | 1440 |
| Tasks - Filter and new task / Desktop · new task, options open | `/tasks` | new-task action clicked, options menu open; issue 7 and existing branch `renovate/serde-1.x` entered (chips "Issue #7", "Branch renovate/serde-1.x"). Partial board: dialog and popover only | 1440 |
| Tasks - Filter and new task / Desktop · new task, branch held | `/tasks` | as above, submitted while DF-13 holds `renovate/serde-1.x`; error in the composer, values kept. Partial board: dialog only | 1440 |
| Tasks - Phone / Phone · task list sort | `/tasks` | fixture tasks (not built) | 390 |
| Tasks - Phone / Phone · task list sort open | `/tasks` | as above; sort button tapped | 390 |
| Config - Model providers / Model providers · two-line rows (1350) | `/model-providers` | `just serve-local` + `just seed-demo`; pointer on the first row | 1350 |
| Config - Credentials / Credentials · kinds, OAuth rows | `/credentials` | manual seed (not built): `token` references `anthropic-api` and `forgejo-bot`, `github-app` reference `gh-app` (`k8s://gh-app/private-key`), `oauth` references `docs-mcp` (resource `https://mcp.example.com/mcp`), `forgejo-app` (Forgejo OAuth application on `git.example.org`, connected as `df-bot`) and `linear-mcp` (no OAuth client); pointer on the first row | 1350 |
| Config - Credentials / Credentials · new, invalid secret reference | `/credentials/new` | "New credential reference" clicked, name `openai-team`, kind "Token", path `factory-openai/../api-key`, submitted. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · new, scheme choice | `/credentials/new` | plugin store serving `bao`, no `generatedPrefix`; "New credential reference" clicked, name `openai-team`; kind "Token" (default). Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · edit, removed store | `/credentials/<id>/edit` | plugin store serving `bao`; reference `claude-subscription` (kind "Token") stored as `azkv://vault/a`; its edit button clicked. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · new, GitHub App | `/credentials/new` | route `github.com` with `apiUrl: https://api.github.com` served by the GitHub plugin; "New credential reference" clicked, name `gh-app`, kind "GitHub App", App ID `12345`, installation ID `678`, private key `gh-app/private-key`. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · edit, GitHub App errors | `/credentials/<id>/edit` | token reference `claude-key` (`k8s://claude/token`) used by model provider `anthropic`; its edit button clicked, kind changed to "GitHub App", App ID `12345`, installation ID empty, submitted. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · new, Forgejo OAuth application | `/credentials/new` | route `git.example.org` served by the Forgejo plugin (API URL `https://git.example.org`), `publicUrl` `https://df.example.org`; "New credential reference" clicked, name `forgejo-app`, kind "Forgejo OAuth application", client ID `0b1c4f9e-7a2d-4c1e-9f3a-5d6e7b8c9a01`, client secret `k8s://forgejo-oauth/secret`; redirect URI with the credential ID chosen at render. Partial board: dialog only | 1440 |
| Config - Credentials / Credentials · edit, Forgejo OAuth errors | `/credentials/<id>/edit` | `forgejo-app` used by project `web` on `git.example.org`; Forgejo changed to `https://codeberg.org`, client ID emptied, saved; redirect URI with the credential ID. Partial board: dialog only | 1440 |
| Config - Credentials / Credential · OAuth, connected | `/credentials/<id>` | `forgejo-app` connected as `df-bot`, access token valid until 14:32; redirect URI with the credential ID | 1350 |
| Config - Credentials / Credential · OAuth, not connected | `/credentials/<id>` | `forgejo-app` just created. Partial board: main column only | 1350 |
| Config - Credentials / Credential · OAuth, authorization needed | `/credentials/<id>` | `forgejo-app` needs authorization since 3 Dec, 09:12 (refresh token rejected); board alert shown. Partial board: main column only | 1350 |
| Config - Credentials / Credential · disconnect confirmation | `/credentials/<id>` | "Disconnect" activated on the connected `forgejo-app`. Partial board: dialog only | 1350 |
| Config - Credentials / Credentials · OAuth states | `/credentials` | rows of "Credentials · kinds, OAuth rows" plus `forgejo-app` connected as `df-bot`, `forgejo-old` needs authorization, `forgejo-new` not connected; board alert for `forgejo-old`. Partial board: main column only | 1350 |
| Config - Credentials / OAuth · callback error | `/oauth/callback?code=x&state=forged` | a callback whose `state` the session did not start | 1440 |
| Config - MCP OAuth / MCP servers · new, OAuth | `/mcp-servers/new` | `publicUrl` `https://df.example.org`; name `linear`, URL `https://mcp.linear.app/mcp`, "OAuth", "Register Dark Factory automatically". Partial board: modal only | 1440 |
| Config - MCP OAuth / MCP servers · new, OAuth, registered client, error | `/mcp-servers/new` | as above; "Use a registered client", authorization server `https://auth.linear.app` without `code_challenge_methods_supported`, client ID `df-prod`, "Client secret (HTTP Basic)", secret `k8s://linear-oauth/client-secret`, saved. Partial board: modal only | 1440 |
| Config - MCP OAuth / MCP servers · new, OAuth, client credentials refused | `/mcp-servers/new` | name `agw`, URL `https://agw.example.com/mcp`, "OAuth", "Client credentials (no sign-in)", authorization server `https://idp.example.com/realms/df`, client ID `dark-factory`, HTTP Basic, secret `k8s://agw-oauth/secret`; token endpoint answers `invalid_client`. Partial board: modal only | 1440 |
| Config - MCP OAuth / MCP servers · edit, OAuth, connected | `/mcp-servers/<id>/edit` | `linear` with owned `linear-oauth` (registered automatically, connected). Partial board: modal only | 1440 |
| Config - MCP OAuth / Credential · MCP server OAuth, connected | `/credentials/<id>` | login as admin; `linear-oauth` owned by `linear`, registered automatically (public client), scopes `read write`, connected, access token valid until 14:32 | 1350 |
| Config - MCP OAuth / Credential · client credentials, authorization needed | `/credentials/<id>` | login as admin; `agw-oauth` owned by `agw` (client credentials, scopes `tools:call`) needs authorization since 4 Dec, 10:12 (`client-rejected`). Partial board: main column only | 1350 |
| Config - MCP OAuth / Credential · MCP server OAuth, unowned | `/credentials/<id>` | `notion-oauth`, MCP server OAuth reference no server owns (left over by the migration), no grant. Partial board: main column only | 1350 |
| Config - MCP OAuth / Credentials · MCP OAuth rows | `/credentials` | `anthropic-api` (token), `linear-oauth` connected, `forgejo-app` connected as `df-bot`, `agw-oauth` needs authorization (client credentials), `notion-oauth` not connected; board alert for `agw-oauth`. Partial board: main column only | 1350 |
| Config - MCP OAuth / Credentials · delete refused | `/credentials` | rows of "Credentials · MCP OAuth rows"; delete of `linear-oauth` confirmed. Partial board: main column only | 1350 |
| Config - MCP Servers / MCP servers · new, header scheme | `/mcp-servers/new` | "New MCP server" clicked, name `context7`, "Token" (default), credential `context7-key`, scheme "Header" `CONTEXT7_API_KEY`. Partial board: modal only | 1440 |
| Config - MCP Servers / MCP servers · list, OAuth states | `/mcp-servers` | manual seed (not built): servers `linear` (`linear-oauth`, authorization needed, refresh token rejected), `notion` (`notion-oauth`, connected), `sentry` (`sentry-oauth`, no grant), `agw-tools` with "Private network" (`agw-oauth`, client credentials, refused). Partial board: main column only | 1350 |
| Config - Model providers / Model providers · new, Claude subscription preset | `/model-providers/new` | "New model provider" clicked, preset Claude subscription chosen; header, value and extra headers disabled. Partial board: modal only | 1440 |
| Config - Model providers / Model providers · new, custom header | `/model-providers/new` | "New model provider" clicked, scheme Custom header, header `Authorization`, prefix `Token`, one extra header. Partial board: modal only | 1440 |
| Config - Model providers / Model providers · new, OpenCode Go preset | `/model-providers/new` | "New model provider" clicked, preset OpenCode Go chosen; tab General. Partial board: modal only | 1440 |
| Config - Model providers / Model providers · new, OpenCode Go preset, models | `/model-providers/new` | as above; tab Models with the seven preset models. Partial board: modal only | 1440 |
| Config - Model providers / Model providers · settings page, general | `/model-providers/<id>` | manual seed (not built): provider OpenCode Go (preset values, 15 models). Partial board: main column only | 1440 |
| Config - Model providers / Model providers · settings page, models, saved | `/model-providers/<id>?tab=models` | as above; saved unchanged. One line per model across the panel, the page scrolls. Partial board: main column only | 1440 |
| Config - Model providers / Model providers · settings page, model errors | `/model-providers/<id>?tab=models` | as above; OpenAI Responses unchecked, one model with one limit, a duplicate ID, `minimax-m3` (used by Ada) removed, saved. Partial board: main column only | 1440 |
| Config - Model provider kind / Model providers · new, Mistral preset | `/model-providers/new` | "New model provider" clicked, preset Mistral chosen (kind Mistral, OpenAI Chat Completions only, credential `mistral`); tab General. Partial board: modal only | 1440 |
| Config - Model provider kind / Model providers · new, Mistral kind with another API | `/model-providers/new` | as above; OpenAI Responses also checked, "Create model provider" clicked. Partial board: form column only | 1440 |
| Config - Model provider kind / Model providers · settings page, general, Mistral | `/model-providers/<id>` | manual seed (not built): provider Mistral (preset values, kind Mistral). Partial board: main column only | 1440 |
| Config - Factory minion / Model providers · factory minion, off | `/model-providers` | as Model providers · two-line rows (1350); minion off | 1350 |
| Config - Factory minion / Model providers · factory minion, on | `/model-providers` | as above; minion on with "Anthropic API · claude-haiku-5-5", reasoning effort `low` saved, effort field focused with its suggestions open. Partial board: main column only | 1350 |
| Config - Factory minion / Model providers · factory minion, invalid effort | `/model-providers` | as above; reasoning effort `very low` saved. Partial board: Factory minion panel only | 1350 |
| Config - Factory minion / Phone · model providers, factory minion | `/model-providers` | as Model providers · factory minion, on, suggestions closed, before saving. Partial board: Factory minion panel only | 390 |
| Tasks - Details Overview / Desktop · description collapsed | `/tasks/<id>` | as Desktop · many runs; Project and Persona values are links. Partial board: details only | 1440 |
| Tasks - Details Overview / Desktop · description expanded | `/tasks/<id>` | as above; Description opened (three-line clamp). Partial board: details only | 1440 |
| Tasks - Transcript / Desktop · user message with code | `/tasks/<id>` | manual seed (not built): first user message of DF-12 with three lines, a `rust` fence and inline code. Partial board: transcript only | 1440 |
| Config - Personas / Settings · personas | `/personas` | manual seed (not built): four personas with model providers; Linus, Grace and Ada with a description, Ken without | 1440 |
| Config - Personas / Personas · edit modal | `/personas/<id>/edit` | as Settings · personas; edit of Linus clicked. Partial board: modal only | 1440 |
| Config - Personas / Personas · edit modal, OpenCode, model select open | `/personas/<id>/edit` | persona Ada (with description) with harness `opencode` and provider OpenCode Go (preset models); model select open, opening upward. Partial board: modal and options only | 1440 |
| Config - Personas / Personas · edit modal, claude-code, models filtered | `/personas/<id>/edit` | as above with harness `claude-code`; the select lists only the Anthropic Messages models. Partial board: modal and options only | 1440 |
| Config - Personas / Phone · edit persona sheet | `/personas/<id>/edit` | as Personas · edit modal | 390 |
| Config - Personas / Settings · personas, identity | `/personas` | four personas `ada`, `grace`, `ken`, `linus` with emails `<handle>@example.org`; cards ordered by handle, avatar colour from the persona id (`color.avatar.1`–`8`). Partial board: main column only | 1440 |
| Config - Personas / Personas · edit modal, identity | `/personas/<id>/edit` | as Settings · personas, identity; edit of `linus`. Partial board: modal only | 1440 |
| Config - Personas / Personas · new persona, email taken | `/personas/new` | display name "Code Reviewer", handle `reviewer`, email `linus@example.org` saved; neutral avatar preview "CR". Partial board: modal only | 1440 |
| Config - Personas / Phone · edit persona sheet, identity | `/personas/<id>/edit` | as Personas · edit modal, identity | 390 |
| Config - Personas / Avatar · palette and sizes | none | reference: tokens `color.avatar.{1..8}.{bg,fg}` and neutral (`color.sunk`/`color.muted`); sizes 56 form, 48 phone form, 40 card, 32 transcript, 20 task row and details | none |
| Config - Personas Signing / Personas · edit modal, commits | `/personas/<id>/edit` | persona `linus` (`linus@example.org`) with a signing key, instance without the `forgejo` plugin (no "Verify key on Forgejo"). Partial board: modal only | 1440 |
| Config - Personas Signing / Personas · commits, no key yet | `/personas/<id>/edit` | persona without a key (or `/personas/new`). Partial board: group "Commits" only | 1440 |
| Config - Personas Signing / Personas · commits, key rotated | `/personas/<id>/edit` | as Personas · edit modal, commits, after "Rotate key" was confirmed. Partial board: group "Commits" only | 1440 |
| Config - Personas Signing / Personas · rotate key confirmation | `/personas/<id>/edit` | `linus` without active runs; "Rotate key" clicked. Partial board: dialog only | 1440 |
| Config - Personas Signing / Personas · rotate key confirmation, active runs | `/personas/<id>/edit` | `linus` with 2 active runs; "Rotate key" clicked. Partial board: dialog only | 1440 |
| Config - Personas Signing / Personas · rotate key failed | `/personas/<id>/edit` | Secret write fails on confirm. Partial board: dialog only | 1440 |
| Config - Personas Signing / Phone · edit persona sheet, commits | `/personas/<id>/edit` | as Personas · edit modal, commits; sheet scrolled to "Commits" | 390 |
| Config - Personas Signing / Personas · commits, Forgejo | `/personas/<id>/edit` | as Personas · edit modal, commits, on an instance with the `forgejo` plugin. Partial board: group "Commits" only | 1440 |
| Config - Personas Signing / Personas · verify key on Forgejo | `/personas/<id>/edit` | `linus`, "Verify key on Forgejo" clicked, token empty, "Forgejo domain" prefilled `forgejo.example.org`. Partial board: dialog only | 1440 |
| Config - Personas Signing / Personas · verify key on Forgejo, signed | `/personas/<id>/edit` | as above after "Sign token" with a valid token. Partial board: dialog only | 1440 |
| Config - Personas Signing / Personas · verify key on Forgejo, failed | `/personas/<id>/edit` | token over 256 characters submitted. Partial board: dialog only | 1440 |
| Config - Persona page / Persona page · general | `/personas/<id>` | persona `linus` ("Linus", `linus@example.org`, description set), harness `claude-code`, provider "Claude subscription", model `claude-sonnet-5-5` | 1440 |
| Config - Persona page / Persona page · general, model error | `/personas/<id>` | as Persona page · general; model cleared on General, "Save persona" clicked on System prompt. Partial board: main column only | 1440 |
| Config - Persona page / Persona page · commits | `/personas/<id>?tab=commits` | as Persona page · general, with a signing key, on an instance with the `forgejo` plugin. Partial board: main column only | 1440 |
| Config - Persona page / Personas · new persona | `/personas` | "New persona" clicked, fields filled. Partial board: modal only | 1440 |
| Config - Persona page / Phone · persona page, general | `/personas/<id>` | as Persona page · general | 390 |
| Config - Persona page / Persona page · generate description states | `/personas/<id>` | as Persona page · general. States top to bottom: idle, running, minion off (tooltip), empty system prompt (tooltip), call failed, phone 390. Partial board: description field only | 1440, 390 |
| Config - Personas / Personas · card, no system prompt yet | `/personas` | persona `ada` without description and system prompt. Partial board: one card only | 1440 |
| Config - Persona page / Persona page · system prompt | `/personas/<id>?tab=system-prompt` | as Persona page · general with a prompt holding a heading, a list (bold, inline code, link), a `rust` fence and a `mermaid` fence; editor bundle embedded; "Save persona" clicked | 1440 |
| Config - Persona page / Persona page · system prompt, preview | `/personas/<id>?tab=system-prompt` | as Persona page · system prompt; "Preview" chosen. Partial board: main column only | 1440 |
| Config - Persona page / Persona page · system prompt, 1024, editor | `/personas/<id>?tab=system-prompt` | as Persona page · system prompt; editor focused. Partial board: main column only | 1024 |
| Config - Persona page / Markdown field · preview states | `/personas/<id>?tab=system-prompt` | switch row with "Highlighting" off; preview with empty text, after a failed live request, after a failed request in "Preview", for a text over 256 KiB, after the session ended. Partial board: field parts only | 1440 |
| Config - Persona page / Phone · persona page, system prompt | `/personas/<id>?tab=system-prompt` | as Persona page · system prompt | 390 |
| Config - Skills / Skills · list (1350) | `/skills` | instance skills `deploy-checks`, `release-notes`; pointer on the first row | 1350 |
| Config - Skills / Skills · empty | `/skills` | no instance skill. Partial board: main column only | 1350 |
| Config - Skills / Skills · new skill, description required | `/skills` | "New skill" clicked, name `release-notes`, empty description, "Create" clicked. Partial board: modal only | 1440 |
| Config - Skill page / Skill page · general | `/skills/<name>` | `release-notes` at version 4 (saved by Peter Kurfer), body and 2 supporting files, 12.4 KiB | 1440 |
| Config - Skill page / Skill page · built-in | `/skills/dark-factory-basics` | Dark Factory 0.9.0. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · content | `/skills/<name>?tab=content` | as Skill page · general; editor bundle embedded. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · files, path error | `/skills/<name>?tab=files` | as Skill page · general; third file added with path `../x.sh`, executable, shell content, saved. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · files, markdown file | `/skills/<name>?tab=files` | as Skill page · general; `references/style.md` selected. Partial board: main column only | 1440 |
| Config - Skill page / Skill page · versions | `/skills/<name>?tab=versions` | as Skill page · general; versions 1–4 by Peter Kurfer and Ada Byron. Partial board: main column only | 1440 |
| Config - Skill page / Persona page · skills | `/personas/<id>?tab=skills` | persona `linus` with `release-notes`; instance skills `deploy-checks`, `release-notes`. Partial board: main column only | 1440 |
| Config - Skill page / Projects · settings page, skills | `/projects/<key>?tab=skills` | project `DF` with `release-notes`, login as admin. Partial board: main column only | 1440 |
| Config - Skills / Skill page · delete confirmation | `/skills/<name>` | `release-notes` used by persona `linus` and project `DF`; "Delete" clicked. Partial board: dialog only | 1440 |
| Config - Skills / Phone · skill page, general | `/skills/<name>` | as Skill page · general | 390 |
| Components / Rail · Active=Routines | `/routines` | any. Component only | 1440 |
| Components / Bottom bar · Active=Routines | `/routines` | any. Component only | 390 |
| Config - Routines / Routines · list | `/routines` | manual seed (not built): DF "Nightly deps" (CEO, `0 2 * * *` Europe/Berlin, last created DF-41), DF "Stale Renovate PRs" (CEO, `0 8 * * 1` UTC, last skipped, DF-37 open), WEB "Weekly report" (Grace, `30 17 * * 5` Europe/Berlin, disabled, last created WEB-12), WEB "Docs link check" (Grace, `0 6 1 * *` UTC, never fired) | 1440 |
| Config - Routines / Routines · new, next-firing preview | `/routines/new` | projects DF and WEB, persona CEO; schedule `0 2 * * *`, timezone `Europe/Berlin` entered. Partial board: modal only | 1440 |
| Config - Routines / Routines · edit, invalid schedule | `/routines/<id>/edit` | as Routines · list; "Nightly deps" saved with schedule `every night`. Partial board: modal only | 1440 |
| Config - Routines / Routines · delete confirmation | `/routines` | as Routines · list; Delete of "Nightly deps" clicked. Partial board: dialog only | 1440 |
| Config - Routines / Phone · routines list | `/routines` | as Routines · list | 390 |
| Config - Routines / Phone · new routine | `/routines/new` | as Routines · new, next-firing preview | 390 |
| Config - Routines / Desktop · created by a routine | `/tasks/<id>` | DF-41 (persona CEO) created by routine "Nightly deps", which exists. Partial board: details Properties only | 1440 |
| Config - Routines / Desktop · created by a deleted routine | `/tasks/<id>` | as above after "Nightly deps" was deleted. Partial board: details Properties only | 1440 |
| Config - Project sidecars / Projects · settings page, sidecars | `/projects/<key>?tab=sidecars` | login as admin; `DF` with sidecars `playwright` (image `mcr.microsoft.com/playwright/mcp@sha256:…`, port 8931, MCP endpoint 8931 `/mcp`, requests `500m`/`1Gi`, limits `2`/`2Gi`, shared directory) and `postgres` (image `postgres@sha256:…`, port 5432, no resources); chart defaults of `sandbox.sidecarDefaultResources` | 1440 |
| Config - Project sidecars / Projects · settings page, sidecars, empty | `/projects/<key>?tab=sidecars` | `DF` without sidecars, login as admin. Partial board: main column only | 1440 |
| Config - Project sidecars / Sidecars · delete confirmation | `/projects/<key>?tab=sidecars` | as Projects · settings page, sidecars; Delete of `playwright` clicked. Partial board: dialog only | 1440 |
| Config - Project sidecars / Phone · project settings page, sidecars | `/projects/<key>?tab=sidecars` | as Projects · settings page, sidecars | 390 |
| Config - Project sidecars / Sidecar page · new, Playwright | `/projects/<key>/sidecars/new` | login as admin; "Add sidecar" clicked, the Playwright example entered (args `--headless`, `--no-sandbox`, `--host 0.0.0.0`, `--port 8931`, `--output-dir /var/factory/shared`, `--proxy-server=$(HTTPS_PROXY)`; requests `500m`/`1Gi`, limits `2`/`2Gi`; MCP 8931 `/mcp`; shared directory on) | 1440 |
| Config - Project sidecars / Sidecar page · new, errors | `/projects/<key>/sidecars/new` | `DF` with sidecar `postgres` (port 5432) and hidden path `secrets/**`; new sidecar `agent`, image `postgres:17`, port 5432, env `HTTPS_PROXY`, memory request `4Gi` limit `2Gi`, start timeout 400, scratch path empty, scratch size limit `512Mi`, shared directory on, MCP port 9000, file entries `../secrets.env`, `dev/dex` at `/etc/dex`, `dev/dex.yaml` at `/etc/dex/config.yaml`, `dev/app.yaml` at `/var/factory/shared/a.yml`, `db/init` (executable), `secrets/seed.sql`; saved. Partial board: main column only | 1440 |
| Empty states / Empty · no routines | `/routines` | no routine | 1440 |
| Tasks / Desktop · persona identity | `/tasks/<id>` | as Desktop · light, personas with handles: rows show the persona avatar before the time, transcript author "Linus @linus", details Persona "Linus @linus" with avatar | 1440 |
| Tasks - Details Sidebar / Desktop · run usage, requests without usage | `/tasks/<id>` | manual seed (not built): run #8 with usage records and two records without usage. Partial board: details only | 1440 |
| Tasks - Details Sidebar / Desktop · factory minion usage | `/tasks/<id>` | as Desktop · run usage, requests without usage, plus one minion record of job `task-title`: `claude-haiku-5-5`, 300 input, 12 output tokens. Partial board: Runs section only | 1440 |
| Tasks - Details Overview / Desktop · attached PR | `/tasks/<key>` | manual seed (not built): task on existing branch `renovate/serde-1.x` with attached open PR #40; "attached" pill after the PR link, tooltip "Opened outside the factory; the factory comments but never changes it". Partial board: details only | 1440 |
| Tasks - Artifacts / Desktop · artifacts tab | `/tasks/<key>` | manual seed (not built): task DF-12 with artifacts `login-loop.png`, `findings.md`, `cookie-trace.log` and a `write_artifact` call in the transcript; tab Artifacts chosen. Without artifacts the details column has no tab bar (Tasks / Desktop · light) | 1440 |
| Tasks - Artifacts / Desktop · artifact split view | `/tasks/<key>` | as Desktop · artifacts tab; `findings.md` opened, details collapsed to the strip. Partial board: transcript and collapsed details | 1440 |
| Tasks - Artifacts / Desktop · task list collapsed, artifact open (1280) | `/tasks/<key>` | as Desktop · artifact split view; task list collapsed | 1280 |
| Tasks - Artifacts / Desktop · artifact split view, source | `/tasks/<key>` | as Desktop · artifact split view; Source chosen. Partial board: transcript and collapsed details | 1440 |
| Tasks - Artifacts / Desktop · artifact split view, image | `/tasks/<key>` | as Desktop · artifacts tab; `login-loop.png` opened. Partial board: transcript and collapsed details | 1440 |
| Tasks - Artifacts / Desktop · artifact page | `/tasks/<key>/artifacts/report.md` | as Desktop · artifacts tab plus `report.md` with `![…](login-loop.png)` | 1440 |
| Tasks - Artifacts / Phone · details sheet, artifacts tab | `/tasks/<key>` | as Desktop · artifacts tab; details sheet open. Partial board: details sheet only | 390 |
| Tasks - Artifacts / Phone · artifact page | `/tasks/<key>/artifacts/findings.md` | as Desktop · artifacts tab | 390 |
| Tasks - Markdown / Markdown · table · transcript | `/tasks/<key>` | manual seed (not built): a user message and an agent message, each with a 3-column table (Browser, Cookie, Result; a long sentence in Result, inline code in Cookie) and a paragraph with inline code. Partial board: transcript only | 1440 |
| Tasks - Markdown / Markdown · table · artifact preview | `/tasks/<key>` | manual seed (not built): `findings.md` opened in Preview with inline code in a paragraph and a 3-column table whose Source column holds a long URL (the table scrolls in its box). Partial board: artifact view only | 1440 |
| Tasks - Markdown / Phone · Markdown · table | `/tasks/<key>` | manual seed (not built): an agent message with a 2-column table (Browser, Result; a long sentence in Result) and inline code. Partial board: transcript only | 390 |
| Tasks - Markdown / Markdown · fences, Dark Factory | `/tasks/<key>` | manual seed (not built): a user message with a `toml` fence and a `lua` fence (plain), an agent message with a `rust` fence holding an attribute, a struct, a comment, a string and a number; default code theme `Dark Factory`. Partial board: transcript only | 1440 |
| Empty states / Empty · no tasks (phone) | `/tasks` | no active tasks | 390 |
| Empty states / Empty · no requests | `/requests` | no pending requests | 1440 |
| Chat / Chat · conversation | `/chats/<key>` | manual seed (not built): project DF with chats DF-12-CHAT (Linus, `running`, topic "Task dependencies plan", artifact `task-dependencies-plan.md`, 3 runs), Grace's "Helm chart for iteration 3" with a pending approval request (needs you, listed first), two idle chats of Ada and Linus; projects WEB, HELM (needs you), DOC without chats; 6 archived chats | 1440 |
| Chat / Chat · subtasks tab, compaction | `/chats/<key>` | as Chat · conversation; DF-12-CHAT created DF-20 (`running`) and DF-21 (`awaiting_dependencies`) via `create_task`, a `context_compacted` notice expanded; Subtasks tab open | 1440 |
| Chat / Phone · chats | `/chats?project=DF` | as Chat · conversation | 390 |
| Chat / Phone · chat | `/chats/<key>` | as Chat · conversation | 390 |
| Chat / Phone · chat details | `/chats/<key>` | as above; details sheet open, Overview | 390 |
| Chat / Phone · chat subtasks | `/chats/<key>` | as Chat · subtasks tab, compaction; details sheet, Subtasks | 390 |
| Chat - Artifacts / Chat · artifacts tab | `/chats/<key>` | as Chat · conversation; Artifacts tab open | 1440 |
| Chat - Artifacts / Chat · artifacts tab, scrolled | `/chats/<key>` | as above with seven artifacts, scrolled | 1440 |
| Chat - Artifacts / Chat · markdown split, sidebars collapsed | `/chats/<key>` | as Chat · conversation; `task-dependencies-plan.md` opened from the transcript, chat list collapsed to the persona strip, details collapsed | 1440 |
| Chat - Artifacts / Phone · chat artifacts | `/chats/<key>` | as Chat · subtasks tab, compaction; details sheet, Artifacts | 390 |
| Chat - Artifacts / Phone · artifact opened | `/chats/<key>` | as above; an artifact opened | 390 |
| Chat - New chat / Chat · new chat | `/chats?project=DF` | as Chat · conversation; "New chat" clicked, message written. Partial board: dialog only | 1440 |
| Chat - New chat / Chat · new chat, persona picker | `/chats?project=DF` | as above; persona picker open. Partial board: dialog and menu only | 1440 |
| Chat - New chat / Chat · new chat started | `/chats/<key>` | as above after sending to Grace: DF-25-CHAT `running`, topic not set yet | 1440 |
| Chat - New chat / Phone · new chat | `/chats?project=DF` | as Chat · new chat | 390 |
| Chat - New chat / Phone · new chat, persona picker | `/chats?project=DF` | as Chat · new chat, persona picker | 390 |
| Empty states / Empty · no chats | `/chats?project=DOC` | project DOC without chats | 1440 |
| Chat - Archive / Archive · list | `/chats?project=DF` | as Chat · conversation; "Archived chats" clicked | 1440 |
| Chat - Archive / Archive · chat selected, transcript | `/chats?project=DF` | as above; an archived chat selected, Transcript tab. Partial board: modal only | 1440 |
| Chat - Archive / Archive · chat selected, artifacts | `/chats?project=DF` | as above; Artifacts tab. Partial board: modal only | 1440 |
| Chat - Archive / Archive · artifact opened | `/chats?project=DF` | as above; an artifact opened. Partial board: modal only | 1440 |
| Chat - Archive / Phone · archived chats | `/chats?project=DF` | as Archive · list | 390 |
| Chat - Archive / Phone · archived chat | `/chats?project=DF` | as Archive · chat selected, transcript | 390 |
| Tasks - Transcript / Desktop · transcript, tool groups | `/tasks/<key>` | manual seed (not built): task DF-12 `running`; a thought before a streak of 12 tool calls (2 failed); an agent message; an open streak of Read, a thought, Edited and a running `cargo test`; a delivered review webhook (alice, changes requested, PR #41); a queued comment webhook. Group of the running streak opened | 1440 |
| Tasks - Transcript / Desktop · transcript, tool details | `/tasks/<key>` | as above after the turn ended: an open thought with a `rust` fence; an open streak of Read, Edited (diff opened) and a failed `cargo test` (input with `command`, `console` output, opened); delivered webhooks review, comment, CI failure `test`, PR closed without merge. Board shows the transcript column only | 1440 |
| Tasks - Phone, run control / Phone · transcript, tool groups | `/tasks/<key>` | as Tasks - Transcript / Desktop · transcript, tool groups | 390 |
| Tasks - Toasts and focus / Desktop · error toast | `/tasks/<id>` | as Tasks / Desktop · light; removing a queued message of DF-404 answers 404: toast "404 Not found", "The task does not exist."; queued stack unchanged | 1440 |
| Tasks - Toasts and focus / Toasts · tones | `/egress/log`, `/tasks/<id>` | success toast "Rule created" with "View rule"; error toast "404 Not found"; network toast "Could not reach the server" / "Check your connection and try again."; deny error toast "Rule not created" / "The host is not valid.". Partial board: toasts only | 1440 |
| Tasks - Toasts and focus / Desktop · head focused | `/tasks/<id>` | as Tasks / Desktop · light; DF-12 selected from the list with the keyboard, focus on the task head. Partial board: task head only | 1440 |
| Tasks - Toasts and focus / Phone · error toast | `/tasks` | as Tasks - Phone / Phone · task list; an action answered 404 | 390 |
| Tasks - Toasts and focus / Phone · board alert | `/tasks` | as Phone · error toast without the toast; three `oauth` credentials need authorization | 390 |
| Tasks - Retention / Desktop · delete confirmation | `/tasks/<key>` | manual seed (not built): completed `DF-19` with completed subtasks `DF-21`, `DF-22`; Delete clicked. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · delete confirmation, exporting | `/tasks/<key>` | as Desktop · delete confirmation; "Export first" clicked, archive not complete. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · delete confirmation, export failed | `/tasks/<key>` | as Desktop · delete confirmation; the export ended with an error. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · export warning | `/tasks/<key>` | manual seed (not built): `DF-19`, Export clicked. Partial board: dialog only | 1440 |
| Tasks - Retention / Desktop · task menu | `/tasks/<key>` | manual seed (not built): completed `DF-10`, task menu open. Partial board: header and menu | 1440 |
| Tasks - Retention / Desktop · task menu, delete disabled | `/tasks/<key>` | manual seed (not built): completed `DF-19` with running subtask `DF-21`, task menu open, pointer on Delete. Partial board: header, menu and tooltip | 1440 |
| Tasks - Retention / Desktop · deletion date | `/tasks/<key>` | manual seed (not built): completed `DF-10`, retention on, due in 4 days. Partial board: details only | 1440 |
| Tasks - Retention / Desktop · kept | `/tasks/<key>` | as Desktop · deletion date after "Keep". Partial board: details only | 1440 |
| Tasks - Retention / Desktop · deleted marker | `/tasks/<key>` | manual seed (not built): task with deleted parent `DF-19`, deleted subtask `DF-21`, subtask `DF-22`, deleted dependency `DF-23`, run 2 that created memory `m57`. Partial board: details only | 1440 |
| Tasks - Retention / Desktop · deleted task | `/tasks/<key>`, `/tasks?status=deleted` | manual seed (not built): deleted completed `DF-10` (PR #38) and deleted failed `DF-8` | 1440 |
| Tasks - Retention / Phone · delete confirmation | `/tasks/<key>` | as Desktop · delete confirmation. Partial board: dialog only | 390 |
| Tasks - Retention / Phone · deleted task | `/tasks/<key>` | as Desktop · deleted task | 390 |
| Chat - Retention / Archive · export and delete | `/chats` (archived chats modal) | manual seed (not built): archived chats; `DF-24-CHAT` selected, chat menu open | 1440 |
| Chat - Retention / Archive · deleted chats | `/chats` (archived chats modal) | manual seed (not built): deleted chats `DF-24-CHAT` and `DF-3-CHAT`, toggle on "Deleted" | 1440 |
| Chat - Retention / Archive · delete confirmation | `/chats` (archived chats modal) | archived `DF-3-CHAT`, Delete chosen in the chat menu. Partial board: dialog only | 1440 |
| Chat - Retention / Chat · export menu | `/chats` | active chat `DF-24-CHAT`, chat menu open. Partial board: header and menu | 1440 |
| Chat - Retention / Phone · deleted chat | `/chats` | deleted `DF-24-CHAT` | 390 |
| Config - Project retention / Settings · retention, admin | `/projects/<key>` (General tab) | admin; instance default 180 days, project `DF` with its own period of 30 days, completed `DF-1` and `DF-19` due in the next 7 days. Partial board: main column only | 1440 |
| Config - Project retention / Settings · retention, board member | `/projects/<key>` (General tab) | as above without the role `admin`. Partial board: main column only | 1440 |
| Config - Project retention / Settings · retention, save confirmation | `/projects/<key>` (General tab) | admin sets 30 days, Save clicked. Partial board: dialog only | 1440 |
| Config - Project retention / Phone · retention | `/projects/<key>` (General tab) | as Settings · retention, admin | 390 |
| Tasks - Sidecars / Task details · sidecars | `/tasks/<key>` | task `DF-7` with run 3 active, sidecars `playwright` (running, no restarts) and `postgres` (running, 2 restarts). Partial board: details only | 1440 |
| Tasks - Sidecars / Task details · sidecars, logs gone | `/tasks/<key>` | as Task details · sidecars after run 3 ended and its pod was deleted. Partial board: Sidecars section only | 1440 |
| Tasks - Sidecars / Sidecar log · postgres | `/tasks/<key>` | as Task details · sidecars; "Log" of `postgres` clicked; the log holds init-script lines, a line longer than the modal and a line with `<script>alert(1)</script>`. Partial board: modal only | 1440 |

The remaining boards follow the same pattern.

## Build order

1. This document, the mapping and the deviation list.
2. Fixtures for the task views (tasks DF-12, DF-14, WEB-3 and so on, queued messages, projects, personas) and a script that starts the app with them. Without them every comparison differs in content.
3. A skill or command `design-compare <view>` that runs the loop above.
4. Pilot on the traffic view, whose data already exists, and measure how noisy the structured comparison is. Then extend it view by view.

## Open points

- The archived OpenSpec changes still cite the old design files (for example `Main.dc.html:99-111`). They are history and stay as they are. The original canvas is still online.
- Whether queued messages (cap of 3 rows, scrolling) are covered by the first fixtures.
