# df-web

Server-rendered web UI of the control plane: maud templates, htmx 4 and Alpine (npm packages pinned
in `package.json`, see "Third-party scripts"), TypeScript (`swc`) and Tailwind (standalone binaries, `build.rs` / Bazel genrules). Design: ADR-0004,
ADR-0011, ADR-0035, ADR-0037 and `openspec/changes/iter1-control-plane-web`.

**Design system:** tokens, components, patterns and the review checklist for new views are in
[`docs/design-system.md`](../../docs/design-system.md). Components live in `src/components/`.

## Routes

| Route | Purpose |
| --- | --- |
| `GET /healthz`, `GET /readyz` | Liveness, readiness (database ping). Only on the health router (`health_router`, port `server.healthPort`), never on the UI port. No login. With the chart's NetworkPolicies only the node's traffic (the kubelet) reaches that port; with `networkPolicy.enabled: false` every pod can. |
| `GET /assets/*` | Embedded assets, content-hashed URLs, `Cache-Control: immutable`. No login. |
| `GET /lifecycle-events/public-key` | Public key of the lifecycle event signatures (`whpk_<base64>`, `text/plain`); `404` without `lifecycleEvents.signingKeyFile`. No login. |
| `GET /login`, `GET /auth/callback`, `POST /logout` | OIDC login (`docs/content/authentication/_index.md`). |
| `/tasks?status=&project=&sort=`, `/tasks/{key}` | Task workspace: list with filters and sort (`sort=updated-asc` or `created`; the default `updated` and unknown values are left out of links), transcript, details (one template). |
| `GET /tasks/compose?project=`, `POST /tasks` | New-task composer (dialog), creation. |
| `POST /tasks/{key}/title`, `POST /tasks/{key}/messages` | Rename, message input. |
| `POST /tasks/{key}/done`, `POST /tasks/{key}/stop`, `POST /tasks/{key}/cancel` | Mark done (the PR is marked ready; answers the details region, 409 if not allowed), stop the active run (204; 409 without an active run), cancel the task (answers the details region, 409 for a `completed` or `cancelled` task). Stop and cancel are audited (`run.stop`, `task.cancel`). |
| `POST /tasks/{key}/reset-workspace` | Delete the task's volume (answers the details region, 409 while the task has a non-terminal run). Holds the task row lock during the deletion (30 s timeout), so no run starts meanwhile; audited as `task.reset_workspace`. |
| `PATCH /tasks/{key}/messages/{id}`, `DELETE /tasks/{key}/messages/{id}` | Edit or remove a queued message the agent has not received (409 after forwarding, 422 for an empty text). |
| `GET /tasks/events?status=&project=&sort=`, `GET /tasks/{key}/events` | SSE streams for the (filtered) list and the open task. |
| `/chats?project=`, `/chats/{key}` | Chat workspace: the projects with their chat counts, the project's chats (needs you first, then by last activity), transcript, details (tabs Overview, Subtasks, Artifacts). Without `project` the project of the chat active last. The task routes answer `404` for a chat key and the chat routes for a task key. |
| `GET /chats/compose?project=`, `POST /chats` | New chat dialog (fixed project, persona picker, first message), creation (answers `HX-Redirect` to the chat; `422` with the form for an empty message or no persona). |
| `POST /chats/{key}/messages`, `PATCH`/`DELETE /chats/{key}/messages/{id}`, `POST /chats/{key}/stop`, `POST /chats/{key}/interrupt` | The handlers of the task pages, for chats; a message to an archived chat is `409` and queues nothing. |
| `POST /chats/{key}/title` | Rename the topic (answers the overview region). |
| `POST /chats/{key}/archive`, `POST /chats/{key}/unarchive` | Archive an idle chat (`HX-Redirect` to the list; `409` with the reason in the overview region while the chat is `queued` or `running` or has an open request) and unarchive (`HX-Redirect` to the chat). Audited as `chat.archive` and `chat.unarchive`. |
| `GET /chats/archive?project=&q=&chat=&tab=&artifact=&part=body` | The archive modal of a project; `part=body` answers the modal body alone (search, selection, tabs and artifact are requests for it). |
| `GET /chats/events?project=`, `GET /chats/{key}/events` | SSE streams for the chat list of the project and the open chat. |
| `GET /chats/{key}/artifacts[/{name}[/raw]]` | The artifacts of a chat, as `/tasks/{key}/artifacts...` for a task. |
| `/projects`, `/personas`, `/credentials`, `/model-providers` | Configuration lists (`POST` creates; creating a project answers `HX-Location` to its page). `/projects` is the first section of the settings area. |
| `GET /projects/{key}?tab=`, `POST /projects/{key}` | The project settings page (full page; tabs General, Security and, for `admin`, Integrations; an unknown or forbidden `tab` opens General) and its save (answers the form with the stored values and, as htmx partials, the heading and the "Project saved" status; a validation error answers `422` with the form). `GET /projects/{key}/edit` no longer exists. |
| `GET /model-providers/{id}?tab=`, `POST /model-providers/{id}` | The model provider settings page (full page; tabs General and Models; an unknown `tab` opens General) and its save (answers the form with the stored values and, as htmx partials, the heading and the "Model provider saved" status; a validation error answers `422` with the form and opens the tab of the first error). `POST /model-providers` answers `HX-Location` to the new provider's page; `/model-providers/new` is a modal. `GET /model-providers/{id}/edit` no longer exists. |
| `GET /projects/{key}/webhook-secret` | The webhook secret of the plugin serving the project as `text/plain`, `Cache-Control: no-store` (role `admin`; `404` when the Incoming webhook group is unavailable). Each read is audited as `webhook_secret.read` (user, project, plugin; never the secret). |
| `/egress/allowlist` | Egress rules (`?highlight=host:port` marks rows; the Scope column shows "Everywhere", "Project <KEY>" or "Task <KEY>"; `POST /egress/allowlist/host` and `/service` add instance and project entries, `DELETE /egress/allowlist/{id}` removes an entry of any scope). Cluster services are checked against the cluster when saved, but only in the namespaces of `clusterTargets` (the control plane's RBAC); other namespaces are rejected. Desktop navigation only. |
| `/egress/log`, `/egress/log/events` | Network traffic (SSE): connection graph, events table, filters (`q`, `verdict`, `sandbox`, `persona`, `project`, `task`; `denied` and `host` still work) and a request details panel; see `docs/design-system.md`, "Network traffic page". The panel cannot show URL, query or headers: TLS tunnels are not inspected. Needs `gateway.headlessService`. Desktop navigation only. |
| `GET /egress/log/allow?host=&port=&task=&project=`, `POST /egress/log/allow` | "Allow egress" dialog of a blocked row or graph node (modal fragment; a plain request redirects to the log) and the entry it creates. The form posts `host`, `port` and `scope` (`task`, `project` or `instance`) with the `task` and `project` keys. The handler checks the scope itself (the task or project must exist), accepts only an exact host (no wildcard) and creates the entry like the allowlist form: validated, audited, announced to the gateways, and pending `network-access` requests it covers are approved. Answers 422 with the dialog and its error otherwise. |
| `GET .../new` (projects, personas, credentials), `GET /credentials/{id}/edit`, `POST .../{key or id}` | Form fragments (modal; a plain request redirects to the list) and update. A project and a persona are edited on their pages. The "New persona" modal has the groups "Identity", "Agent" (no system prompt) and "Commits"; creating answers `HX-Redirect: /personas/{id}?tab=system-prompt`. Saving a persona creates its signing key. |
| `GET /personas/{id}?tab=`, `POST /personas/{id}` | The persona settings page (full page; tabs General with the groups "Identity" and "Agent", System prompt with the Markdown field in the split layout, Commits with the group "Commits"; an unknown `tab` opens General; an unknown id and `/personas/{id}/edit` answer `404`) and its save (answers the form with the stored values and, as htmx partials, the heading and the status "Persona saved"; `422` with the form opened on the tab of the first error). The system prompt is optional and stored as typed (CRLF of a browser submit becomes LF). |
| `POST /personas/refresh` | A change of the harness or the model provider: answers `#agent-fields` (harness, model provider and model) as typed, with the lists of the new choice. |
| `POST /markdown/preview` | The preview of a Markdown field: the form field `source` rendered by `markdown::render`, wrapped in `<div class="md-body">`; "Nothing to preview" for an empty text. Board members only, behind the CSRF guard (`HX-Request`). `413` for a decoded text over 256 KiB or a body over 1 MiB. Stores and logs nothing. |
| `POST /personas/{id}/rotate-key` | Rotates the persona's signing key after the confirmation in the group "Commits". Answers `#signing-key` with the new public key and fingerprint and the status "Key rotated…"; `422` with the same region and the confirmation open (`x-init="$el.showModal()"`) and the error when the Secret could not be written; `404` for an unknown persona. Board members only, like every page. |
| `POST /personas/{id}/verify-key` | Signs the Forgejo verification token (`token`) with the persona's key in the namespace of the Forgejo domain (`domain`), for "Verify key on Forgejo" in the group "Commits". Answers the dialog body `#forge-verify-body` with the armored signature; `422` with the dialog body that keeps token and domain and shows the reason when the token or the domain is invalid or the key's Secret cannot be read; `404` when the instance does not load the `forgejo` plugin, for an unknown persona and for a persona without a stored key (nothing is signed or audited then). Board members only, like every page. Writes the audit entry `persona.signing_key.forge_verify` with the persona, the fingerprint and the domain. |
| `GET /projects/forge?repo_url=&issue_tracker_url=` | Forge icons and hint of the project form (htmx partials). |
| `/projects/{key}/subscriptions` | Lifecycle event subscriptions of the project (role `admin` as well; others get `403` naming it). The group "Lifecycle events" of the Integrations tab shows the instance public key with a link to `/lifecycle-events/public-key` and per subscription the last delivery (time, HTTP status or error). `GET .../new`, `GET .../{id}/edit` (modal), `POST` (create), `POST .../{id}` (update) and `DELETE .../{id}`; each change is audited as `event_subscription.create`, `.update` or `.delete` with URL and event types. The form accepts only `https` URLs whose host is not a literal loopback, private, link-local, unique-local or unspecified address, and known event types (none checked: all). The routes answer fragments (a plain browser request gets the fragment as well); the project list has no action for them. |

Everything except assets, login and the public key requires the role `board-member`;
the project subscription routes require `admin` in addition (`auth::require_admin`). Non-GET
requests need the `HX-Request: true` header (CSRF guard). `base_router(lifecycle_public_key)`
serves assets and the unauthenticated `GET /lifecycle-events/public-key` (the instance public
key as text, `404` while lifecycle events are off); `router(state)` adds the UI.
`health_router(pool)` serves `/healthz` and `/readyz` on the separate health listener
(`server.healthPort`); the UI listener answers them `404`. Other crates reuse `layout()` and
`auth::require_board_member`.

## How to stop a run, cancel a task, reopen it and reset its workspace

1. **Stop a run**: press "Stop" on the run card (details column, Runs), or press the round button of the message box while the task is `running` and the box is empty. A connected run (`preparing`, `running`, `awaiting_input`) is `finalizing` at once, the agent is told to stop and the task becomes `waiting` when it has; a run that is not connected yet (`pending`, `provisioning`, `connecting`) ends `cancelled` directly. A `finalizing` run is not stopped again. Queued messages stay queued but do not start a new run on their own. If the runtime has not reported after 120 s, the sandbox is deleted and the run ends `cancelled` (detail `stop-timeout`); the task volume is kept.
2. **Cancel a task**: Status menu, "Cancel task…", confirm. The run is stopped, queued messages are discarded and pending requests closed. The pull request and the issue stay as they are. A `completed` or `cancelled` task cannot be cancelled.
3. **Reopen a cancelled task**: send a message. The task becomes `queued` and a new run starts as soon as the stopped run has ended.
4. **Reset the workspace**: Status menu, "Reset workspace…", confirm with "Reset workspace". The task's volume (clone and build caches) is deleted; the next run clones the repository again and restores the WIP snapshot if there is one. Commits that were not pushed and uncommitted changes without a WIP snapshot are lost. While a run is active the item is disabled ("Stop the run first"): stop the run, wait until it has ended, then reset. Any task offers it, also a `completed` or `cancelled` one; unused volumes are deleted automatically after `volumes.retainAfterCloseSeconds` and `volumes.idleTtlSeconds` (`crates/df-agent-channel/docs/configuration.md`).

## Server-sent events

Each SSE message is a bundle of `<hx-partial hx-target=... hx-swap=...>` elements:

| Message | Partial |
| --- | --- |
| New transcript item | `#transcript`, `beforeend` |
| Item changed (growing agent message, tool call status, turn end) | `#<dom id>`, `outerMorph` |
| Head (title, status), details (status line, PR and issue links, project, persona, branch, collapsed strip, status menu with the cancel and reset dialogs), runs, queued message stack, Send/Stop button of the message box | `#task-head`, `#task-details`, `#runs`, `#pending`, `#composer-action`, `outerMorph` |
| Task list | `#task-rows`, `outerMorph` |

Transcript messages carry the id of the last event they contain as the SSE `id`. Agent chunks that
arrive within 150 ms are sent as one update; when a turn ends, its messages are re-rendered as
Markdown. Content blocks marked `hidden` are dropped from user messages unless `web.showHiddenBlocks` is set (`Folder::with_hidden_blocks`); a message without a shown block produces no item. The DOM id of an agent message is `msg-<message_id>`; ids from the runtime are reduced to
`[A-Za-z0-9_-]`.
A `TurnEnded` event completes the turn's agent messages but adds no item; it refreshes the runs and
details regions. Tool and notice rows (`data-tool`, `data-system`) get their separator lines from the stylesheet, so live
appends regroup without re-rendering.

In the run cards `#n` links to the run divider (`#run-n`). Token counts are compact (`9.4k`,
`182k`, `1.2M`) with the exact value as `title`.

The transcript container (`#transcript-scroll`) opens at the bottom and follows new and growing items
while the reader is within 48 px of the bottom (Alpine `x-data`/`x-init` with a `MutationObserver`).
The queued stack shows three rows and scrolls inside itself; the runs list (newest first) is a
`<details>` that starts closed, and its `open` state survives live updates (`morphIgnore`).
From `md` the details do not scroll as a whole: the sections above Runs keep their height and only the run list scrolls (minimum area 17 rem when open); the description is cut after three lines. The phone sheet scrolls as a whole.

## Markdown, code themes and diagrams

`markdown::render` is the one renderer for agent-written Markdown (the transcript, the request
cards; artifacts will reuse it). comrak runs with raw HTML escaped, images rewritten to links and
`rel="noopener noreferrer nofollow"` on links. `markdown::render_with_hard_breaks` shares the options
(one function) and also keeps a single newline as a line break; it renders the visible text of a
user message (`div.md-body.md-user`, inline code on the panel color). Hidden parts of a user message
and the queued stack stay plain text.

- **Highlighting**: fenced blocks with a language token that the language table of
  `highlight.rs` knows by name, alias or extension get the nine `hl-` classes of the change
  `arborium-highlighting` (no inline styles), highlighted by the tree-sitter grammars of
  `arborium`. No fallback to first-line detection; blocks without a language, with an unknown
  one, above 64 KiB (`highlight::MAX_HIGHLIGHT_BYTES`) or past the time budget of the text
  (`highlight::Budget`, 500 ms of parsing and queries per text) are escaped plain text. Every
  fenced block is `<pre class="hl-code">`. A language loads on first use (one `LazyLock` per
  language, so parallel first uses load it once); `web.preloadCodeLanguages` loads a configurable
  set at startup (default `bash`, `python`, `json`, `yaml`, `typescript`, `markdown`).
- **Themes**: the block and the nine `hl-` classes take their colors from the `--hl-*` variables
  of `styles/input.css` — the `Dark Factory` theme, the default of `web.codeTheme.light|dark` for
  both color schemes (D7). A configured theme of `arborium` (display name, validated at startup
  by `markdown::CodeTheme::new`) overrides the nine variables per scheme in one stylesheet,
  `GET /assets/code-theme.css?v=<hash>` (immutable cache), linked after `app.css`, each scheme in
  its own media block; with the defaults there is no stylesheet and no link. `hl-added` and
  `hl-removed` keep the diff tints of the page. `values.schema.json`, the configuration reference
  and the chart README list the same theme names; a test compares the three.
- **Diagrams**: a `mermaid` fence is `<pre class="hl-code" x-data="mermaidDiagram">` with the
  escaped source. `scripts/markdown.ts` (served as `markdown.js`) loads `/assets/vendor/mermaid.min.js` (URL from
  `data-mermaid-src` on `<body>`) on the first diagram of a page and draws with
  `securityLevel: 'sandbox'` (iframe; kept in Mermaid's `secure` list so `%%{init}%%` cannot lower
  it). It redraws when `prefers-color-scheme` changes. A parse error leaves the source and adds a
  one-line error.

## Third-party scripts

Mermaid, htmx with its SSE extension and Alpine are npm packages: `package.json` pins them,
`pnpm-lock.yaml` locks them (its `integrity` hashes replace a checked-in checksum), and
`pnpm-workspace.yaml` runs no install script. Files are served as published:

| Served path | Package | File |
|---|---|---|
| `/assets/vendor/mermaid.min.js` | `mermaid` | `dist/mermaid.min.js` (IIFE) |
| `/assets/vendor/htmx.min.js` | `htmx.org` | `dist/htmx.min.js` |
| `/assets/vendor/hx-sse.min.js` | `htmx.org` (same version as htmx) | `dist/ext/hx-sse.min.js` |
| `/assets/vendor/alpine.min.js` | `alpinejs` | `dist/cdn.min.js` |

The table is `VENDOR` in `build_assets.rs`. Bazel copies the files from the lockfile (`:vendor_scripts`) and
passes them as `VENDOR_SCRIPTS`; a Bazel build fails without them. Plain `cargo` reads `node_modules`: run
`pnpm install --frozen-lockfile` in `crates/df-web`. Without it the build warns and embeds none of them
(`df_web_vendor` is not set, the UI does not work and diagrams stay source with the error "Diagram renderer
not available"). The versions at the switch (2026-11) equal the files checked in before: Mermaid 11.17.2,
`htmx.org` 4.0.0, `alpinejs` 3.17.5.

The page loads htmx, the `sse-cleanup` extension and `hx-sse` as one script, `/assets/vendor/htmx-bundle.js`
(joined in that order by `stage_htmx_bundle` in `build_assets.rs`): a `defer` script starts htmx on a timer
that can fire while a later script still downloads, and htmx would process the page before `hx-sse` is
registered, so its `hx-sse:connect` elements would never connect. The parts keep their own served paths
above, byte for byte.

## Spike: htmx 4 SSE (task 1.1, htmx 4.0.0, `hx-sse.js`)

Result from reading the extension source (`dist/ext/hx-sse.js`):

- **`Last-Event-ID` is sent on reconnect.** The extension remembers the last `id:` of the stream and
  sets the `Last-Event-ID` header when it re-fetches after a dropped connection or after the tab
  was hidden (`pauseOnBackground` cancels the reader and reconnects with backoff when the tab is
  visible again). It is only sent for reconnects of an existing stream; a new page load starts
  without it.
- **Decision: header with `?after=` as the initial value.** The page is rendered with the transcript
  up to event id N and connects to `/tasks/{key}/events?after=N`. A reconnect carries
  `Last-Event-ID`, which wins over `?after=`. Events between page render and first connect are
  replayed because the stream starts at N.
- Unnamed messages are swapped like a normal response. With `hx-swap="none"` on the connecting
  element, the partials in the message do the swapping; empty swaps are suppressed.
- **Morph of a stable id.** `outerMorph` on `#msg-<message_id>` patches the element in place.
  Morph syncs attributes, so a user-opened `<details>` (tool call) would be closed again;
  `htmx-config` sets `morphIgnore` to include `open`.
- htmx 4 swaps every response status except 204 and 304, so validation errors are returned as
  `422` with the form HTML.
- Not verified in a real browser in this environment (no phone/desktop browser session); see the
  manual checks in `openspec/changes/iter1-control-plane-web/tasks.md` (5.1).

Added after the spike:

- **Cleanup of a swapped-out stream.** The extension's `htmx_before_cleanup` aborts the request and
  then cancels the reader of the aborted stream without handling the rejection: an uncaught
  `AbortError` on every swap of `#ws-detail`. `scripts/sse-cleanup.ts` registers a hook that runs
  first (loaded between htmx and `hx-sse`; htmx calls hooks in registration order) and cancels
  the reader of the still open stream. The e2e test
  `opening_tasks_from_the_list_keeps_the_console_clean_and_the_details_tab`
  (`crates/df-e2e/tests/ui.rs`) checks it.

## Assets and styles

The stylesheet (`styles/input.css`), the component scripts (`scripts/*.ts`) and the editor bundle
(`editor/markdown-editor.ts` with the CodeMirror packages of `package.json`, served as
`/assets/editor.js`) are compiled, not checked in: Bazel builds them with the pinned `tailwindcss`,
`swc` and `esbuild`; plain `cargo` runs the tools from `PATH` (`TAILWIND_BIN` / `SWC_BIN` /
`ESBUILD_BIN`) in `build.rs` and warns when one is missing. The page names the bundle in
`data-editor-src` of `<body>` only when it is embedded. How and what the tests do then:
`docs/development.md`, "Web assets".

Alpine attributes with `@` are not valid in maud; use `x-on:click`. Attribute names with `.`
(`x-on:event.window`) are written as strings.

## Tests

Handlers are tested without a browser: `tower::ServiceExt::oneshot` against a PostgreSQL database
from `df-test-postgres` (needs a container socket), a `wiremock` OIDC provider for the login and
`insta` snapshots for the transcript rendering (`src/transcript/snapshots/`).
