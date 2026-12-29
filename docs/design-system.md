# Design system of the web UI

Reference for everything that renders in `crates/df-web`. New views (egress log, approvals inbox, audit log) are composed from the components below and need no new styling decisions. Source of truth: tokens in `crates/df-web/styles/input.css`, components in `crates/df-web/src/components/`.

## Principles

1. **Tokens, not colors.** A component never names a palette color (`bg-slate-900`). It uses a semantic token (`bg-panel`, `text-muted`). Both themes come from the same utilities.
2. **One primary action per view.** Only the primary action is filled with the accent color. Everything else is secondary or ghost.
3. **The accent is a fill, not a text color on light surfaces.** `#00ff41` has a contrast of 1.4:1 on white. Text, links and focus rings use `accent-strong`; on the rail the focus ring uses `accent`, because `accent-strong` on `rail` is only 2.5:1.
4. **Phone first, desktop enhanced.** Controls are at least 44 x 44 px (`min-h-11`) below 1024 px. From 1024 px (`lg:`), buttons and inputs are 40 px, icon-only buttons 36 px, menu rows and segments 36 px. No hover-only interactions. No page-level horizontal scrolling; wide content scrolls in its own box.
5. **Server-rendered, testable.** Components are maud functions. Each has an HTML unit test; pages are asserted as HTML.
6. **Self-contained.** Fonts, icons, scripts and styles are served by the control plane; no third-party host.

## Tokens

Defined once in `styles/input.css`: CSS variables in `:root` (light), redefined in `@media (prefers-color-scheme: dark)`, exposed as Tailwind utilities through `@theme inline` (`bg-panel`, `text-text`, `border-border`, ...). The browser picks the theme before the first paint; there is no script and no switch in the UI.

| Token | Light | Dark | Use |
|---|---|---|---|
| `app` | `#fafaf9` | `#0c0a09` | page background |
| `panel` | `#ffffff` | `#1c1917` | columns, cards, dialogs |
| `sunk` | `#f5f5f4` | `#292524` | request cards, tool-call rows, inline code, hover |
| `raised` | `#ffffff` | `#34302d` | cards lifted off a `sunk` canvas (graph nodes); in dark lighter than `sunk`, because a shadow does not show |
| `border` | `#e7e5e4` | `#2e2a27` | borders and dividers |
| `border-strong` | `#a8a29e` | `#57534e` | request-card and input borders |
| `text` | `#1c1917` | `#f5f5f4` | primary text, focus ring of a table row |
| `ink` | `#1c1917` | `#f5f5f4` | fills: the Interrupt button, the pending-count pill of the traffic page |
| `muted` | `#57534e` | `#d6d3d1` | secondary text |
| `faint` | `#6b6560` | `#a8a29e` | tertiary text, keys, timestamps |
| `accent` | `#00ff41` | `#00ff41` | filled primary actions only |
| `on-accent` | `#0c0a09` | `#0c0a09` | text on `accent` |
| `accent-strong` | `#00691a` | `#5cff8a` | links, active navigation, selection, focus ring |
| `accent-soft` | `#dcfce7` | `#052e16` | selected row, avatar, own messages |
| `fab-shadow` | `#0c0a09` at 18 % | same | shadow of the floating create button (`shadow-fab`: `0 4px 12px`); on the near-black dark `app` it barely shows, the accent fill carries the button |
| `failed` | `#b91c1c` | `#fca5a5` | error text |
| `danger-soft` | `#fee2e2` | `#450a0a` | error and notice background |
| `me-bg` | `#e7e5e4` | `#44403c` | bubble of a board member's message |
| `agent-bg` | `#1c1917` | `#e7e5e4` | bubble of an agent message (inverted in dark) |
| `agent-fg` | `#fafaf9` | `#1c1917` | text in an agent bubble |
| `code-on-agent` | `#44403c` | `#d6d3d1` | inline code and code blocks in an agent bubble |
| `rail` | `#1c1917` | `#000000` | navigation rail |
| `rail-ink` | `#d6d3d1` | `#d6d3d1` | text on the rail |
| `rail-active` | `#292524` | `#1c1917` | hover and current entry on the rail |
| `status-running-bg` / `-fg` | `#e0f2fe` / `#075985` | `#082f49` / `#7dd3fc` | badge: running |
| `status-waiting-bg` / `-fg` | `#fef3c7` / `#92400e` | `#451a03` / `#fcd34d` | badge: waiting |
| `status-queued-bg` / `-fg` | `#f5f5f4` / `#44403c` | `#292524` / `#d6d3d1` | badge: queued |
| `status-completed-bg` / `-fg` | `#dcfce7` / `#166534` | `#052e16` / `#86efac` | badge: completed |
| `status-failed-bg` / `-fg` | `#fee2e2` / `#991b1b` | `#450a0a` / `#fca5a5` | badge: failed |
| `status-limited-bg` / `-fg` | `#ffedd5` / `#9a3412` | `#431407` / `#fdba74` | badge: rate limited, limit reached |
| `status-review-bg` / `-fg` | `#ede9fe` / `#5b21b6` | `#4c1d95` / `#ddd6fe` | badge: in review |
| `diff-add` | `#166534` at 15 % | `#86efac` at 15 % | added line of a diff (the status colour as a wash) |
| `diff-del` | `#991b1b` at 15 % | `#fca5a5` at 15 % | removed line of a diff |
| `diff-word-add` | `#166534` at 20 % | `#196c2e` at 40 % | changed words of an added diff line, over its tint (20 % in light: at 30 % several code colors would miss the minimum contrast on a changed word; the dark theme's status colours are too light for its text) |
| `diff-word-del` | `#991b1b` at 20 % | `#b62324` at 60 % | changed words of a removed diff line, over its tint |
| `hl-bg` / `hl-text` | `#ffffff` / `#1c1917` | `#292524` / `#f5f5f4` | background and text of highlighted code (the `.hl-*` classes, no Tailwind utility): the `Dark Factory` code theme, the default of `web.codeTheme` |
| `hl-keyword` | `#701a75` | `#f0abfc` | highlighted code: keywords, tags |
| `hl-string` | `#14532d` | `#86efac` | highlighted code: strings, links |
| `hl-number` | `#7c2d12` | `#fdba74` | highlighted code: numbers, constants |
| `hl-type` | `#134e4a` | `#5eead4` | highlighted code: types, namespaces |
| `hl-function` | `#1e3a8a` | `#93c5fd` | highlighted code: functions, macros, Markdown headings |
| `hl-property` | `#0c4a6e` | `#bae6fd` | highlighted code: properties, attributes |
| `hl-comment` | `#44403c` | `#d6d3d1` | highlighted code: comments |
| `avatar-1-bg` / `-fg` | `#dcfce7` / `#166534` | `#14532d` / `#bbf7d0` | persona avatar, color 1 of 8 |
| `avatar-2-bg` / `-fg` | `#dbeafe` / `#1e40af` | `#1e3a8a` / `#bfdbfe` | persona avatar, color 2 |
| `avatar-3-bg` / `-fg` | `#ede9fe` / `#5b21b6` | `#4c1d95` / `#ddd6fe` | persona avatar, color 3 |
| `avatar-4-bg` / `-fg` | `#fef3c7` / `#92400e` | `#78350f` / `#fde68a` | persona avatar, color 4 |
| `avatar-5-bg` / `-fg` | `#ffe4e6` / `#9f1239` | `#881337` / `#fecdd3` | persona avatar, color 5 |
| `avatar-6-bg` / `-fg` | `#ccfbf1` / `#115e59` | `#134e4a` / `#99f6e4` | persona avatar, color 6 |
| `avatar-7-bg` / `-fg` | `#ffedd5` / `#9a3412` | `#7c2d12` / `#fed7aa` | persona avatar, color 7 |
| `avatar-8-bg` / `-fg` | `#e2e8f0` / `#334155` | `#334155` / `#e2e8f0` | persona avatar, color 8 |

### Contrast ratios

Measured with the WCAG 2.x formula; every text pair meets 4.5:1. The unit test `every_text_pair_meets_the_minimum_contrast_in_both_themes` (`crates/df-web/src/components/mod.rs`) computes these pairs from `styles/input.css`.

| Pair | Light | Dark |
|---|---|---|
| `text` on `app` / `panel` | 16.7 / 17.5 | 18.1 / 16.0 |
| `muted` on `app` / `panel` / `sunk` | 7.3 / 7.6 / 7.0 | 13.3 / 11.7 / 10.2 |
| `faint` on `app` / `panel` / `sunk` | 5.5 / 5.7 / 5.3 | 7.8 / 6.9 / 6.0 |
| `text` / `muted` / `faint` / `failed` on `raised` | 17.5 / 7.6 / 5.7 / 6.5 | 12.0 / 8.8 / 5.2 / 6.9 |
| `text` on `sunk` (inline code of a preview) | 16.0 | 13.9 |
| `failed` on `panel` (preview errors) | 6.5 | 9.2 |
| `faint` on `accent-soft` | 5.2 | 5.9 |
| `accent-strong` on `panel` / `accent-soft` | 6.9 / 6.3 | 13.4 / 11.4 |
| `on-accent` on `accent` | 14.5 | 14.5 |
| `failed` on `app` / `danger-soft` | 6.2 / 5.3 | 10.4 / 8.5 |
| `text` on `me-bg` | 13.9 | 9.4 |
| `agent-fg` on `agent-bg` / `code-on-agent` | 16.7 / 9.8 | 13.9 / 11.7 |
| `rail-ink` on `rail`; `accent` on `rail` | 11.7; 12.8 | 14.1; 15.4 |
| status `-fg` on `-bg`: running, waiting, queued, completed, failed, limited, review | 6.6, 6.4, 9.4, 6.5, 6.8, 6.4, 7.6 | 8.3, 10.4, 10.2, 10.6, 8.5, 9.3, 7.9 |
| avatar `-fg` on `-bg`: colors 1 to 8 | 6.5, 7.1, 7.6, 6.4, 6.7, 6.7, 6.4, 8.4 | 7.5, 7.3, 7.9, 7.3, 6.8, 7.5, 6.9, 8.4 |

### Network traffic page

`/egress/log` (`crates/df-web/src/egress/log/`) is a split view of a connection graph and an events table, driven by one SSE stream per viewer. The page is served with the backlog already rendered (rows, graph, counts, empty state: the same state the stream's first message carries), so it shows the buffered events before the stream connects; the stream's first message replaces it. The stream is unfiltered; the server keeps the latest event per (sandbox, destination, port) edge and the counts, so graph and counts see every event while rows are filtered. Messages are `<hx-partial>`s: `#flows tbody` (rows), `#graph` (replaced, not morphed: positions are inline styles), `#count-all|blocked|allowed`, `#event-count` and `#flows-empty`; graph and counts are only sent when they changed.

- **Header and filters.** Title, a *Live* / *Paused* / *Reconnecting* badge, *Pause*/*Resume* and a link to the egress rules. The filter bar (`#filters`) sits outside `#traffic`; a change sends `hx-get` of the page with `hx-select="#traffic"`, `hx-select-oob` for the segment counts (they depend on the filter) and `hx-push-url`, so the URL is shareable and the search input keeps focus. The bar is right-aligned as in the design: *Clear filters* (only while a filter is set), search (300 px), verdict segments, *Advanced* with a count badge. *Advanced* opens an inline right-aligned row (controls as wide as their content, not `INPUT_CLASS`, which is full width): *Persona* (a select of the personas by name, value = persona id) and *Task* (task key, any case). *Rows* (100, 250, 500, 1000, 2500, 5000; default 500) at the end of the bar sets how many rows the table keeps; it is a view setting, so *Clear filters* keeps it. Parameters: `q`, `verdict` (`all|blocked|allowed`), `persona`, `task`, `rows` (only when not 500); `denied=1` (= `verdict=blocked`) and `host` (= `q`) still work, `project` and `sandbox` are ignored. *Blocked* means `Verdict::Denied`; open tunnels count as allowed.
- **Pause** aborts the stream (`_htmx.sse.abortController.abort()`, then `reader.cancel()`) and then removes the SSE connect element. Removing the element alone would leave the stream open, because htmx does not observe the removal and the extension's cleanup never runs. *Resume* inserts the element again; the backlog replaces rows, graph and counts. A filter change while paused resumes.
- **Graph.** Sandboxes (run number and task key) at `x = 20`, 176 px wide, 160 px pitch; destinations right-aligned (host icon, `host`, port chip) with a 70 px pitch; the first node of the taller column 60 px from the top and the shorter column centred on it; bezier edges in a gutter SVG with an explicit width (`calc(100% - columns)`: an SVG does not stretch between `left` and `right`), stretched horizontally only. The graph is a size container (`container-type: inline-size`) and the destination width is CSS, `clamp(120px, 100cqw - 276px, 260px)` (276 = sandbox column 196 + minimum gutter 60 + right padding 20), shared by the destination nodes, the *Destinations* heading and the SVG width, so nodes never overlap and the gutter stays at least 60 px at any panel width down to the 398 px minimum. The arrowhead is part of each destination node (one per node, `failed` when blocked), so the stretch never distorts it and the edges always end at the node. At most 12 sandboxes and 30 destinations (most recently seen), the rest is counted in a "not shown" note. Allowed edges are solid `faint`, blocked edges dashed `failed` with a `failed` destination border; nodes and edges excluded by the filters have `opacity-30`. The graph sits on the panel as in the design; the sandbox column (heading and nodes) is in a dashed group box (`border-dashed border-border-strong`, `bg-sunk/50`, 12 px around the nodes) that holds the column heading and grows only as far as the nodes need, so it moves with the centred sandboxes (as in the design, its top need not line up with the destinations heading). Nodes are `raised` cards with a `border-strong` border and a light shadow (`raised` is `panel` in light and lighter than `panel` in dark). A sandbox node is a `rounded-xl` card with an icon tile on the left (`rail` square, near-black in both themes, with a green `accent` Lucide `box` icon, `Icon::Box`) and two lines: the run number (`#2`, mono, medium) and the task key (`DF-7`, muted, truncated); an event without a run number (an older gateway) shows the short run id (8 characters) instead of `#2`, a connection from an unknown source its source IP; destination nodes use the same card. The nodes are text (the SVG is `aria-hidden`), so a screen reader gets sandbox, destination and port. Edges are drawn on the panel (non-text, needs 3:1): `faint` 5.7 (light) / 6.9 (dark), `failed` 6.5 / 9.2 (inside the sandbox box, on `sunk/50`, `faint` stays above 5.4). `border-strong` (2.5 in light) is not used for strokes.
- **Divider.** `role="separator"` with `aria-valuenow/min/max`, pointer capture drag (text selection is suppressed while dragging), arrow keys (32 px, Shift 96 px), Home/End for the limits, double click resets to 520 px. The graph panel is at least 398 px (graph minimum 396 px plus the 1 px border on both sides; at that width the destination nodes are 120 px wide and the gutter 60 px), the table keeps at least 520 px. The width is stored in `localStorage['df.traffic.graph-w']` (`try/catch`); the Alpine component sits outside `#traffic`, so the width is re-applied after every swap.
- **Events table.** At most the *Rows* limit of rows, the newest: the backlog sends only those, and after each live swap the page drops the oldest past `data-limit` on the `tbody`; the viewer mirrors this, so the close of a dropped open flow is a new row. "Events · newest first" with "N of M" (flows matching the filters of flows seen, independent of the row limit; an opening and its closing event are one flow; gaps count as neither). Columns: time (UTC), sandbox (task key and run number, `DF-7 #2`; the short run id without a number), destination with host icon, verdict pill (*Allowed*, *Blocked*, *Open*) and actions (*Details*, *Rule* for rows with a matched rule that were not blocked, *+ Allow* for rows denied with `not-allowlisted` from a run). The events panel is a container (`@container`): from 680 px the verdict column and the inline actions show; below, the verdict is the left edge of the row (solid green, or dashed red with a tint for blocked; the verdict stays in the text for assistive technology) and the actions are one menu button named "Actions for host:port at time". Bytes and duration are in the details only.
- **Request details.** A dialog (`role="dialog"`, closes with Escape and the close button, focus returns to the row) filled by Alpine from the row's `data-flow` JSON, which the server builds and maintains: destination and host icon, time, sandbox and task, method, status (HTTP status or verdict), duration, bytes sent and received, SNI, source IP, gateway pod, reason with a one-sentence explanation (every documented reason code has one) and the matched rule linked to `/egress/allowlist?highlight=<rule>:<port>`, otherwise "No rule matched". The panel re-reads its row after every swap, so an open tunnel that closes updates it; it closes when the row disappears. **What it cannot show:** URL, query, headers and response content type. HTTPS is tunnelled and not inspected (`design/egress.md` §7), so the data does not exist, and the panel says "Requests inside TLS tunnels are not inspected."
- **Empty states.** "No network traffic yet" (nothing seen) and "No events match these filters" with *Clear filters*.
- **Allow.** (`log/allow.rs`, design D5 of `iter2-egress-approvals`.) A row denied with `not-allowlisted` from a run has *+ Allow* in the action slot and *+ Allow…* in the narrow menu; other denials (IP literal, unknown source) offer only the details. A destination node whose edges end in such denials shows a popover on hover or focus of the node (`host:port`, "Blocked for DF-7 and DF-8", *+ Allow*; the button stays in the tab order while the popover is transparent). Both open the "Allow egress" dialog (`GET /egress/log/allow?host=&port=&task=&project=`, a modal fragment): read-only destination, never a wildcard, and the scopes as radios, the first preselected. A row offers its own task, project and *Everywhere*; a node offers the task only if all its denied edges belong to one task, the project only if they all belong to one project, and *Everywhere* always. *Create rule* posts to `/egress/log/allow`; the dialog closes and `#allow-toast` (`role="status"`) shows "Rule created" with a *View rule* link.

## Type

Inter (variable, Latin) for text, JetBrains Mono (variable, Latin) for task keys, times, paths, commands and numbers. Both are `woff2` under `assets/fonts/` (SIL OFL 1.1, licence texts next to the files), served with immutable cache headers and `font-display: swap`.

| Use | Token |
|---|---|
| Initials of the 20 px persona avatar | `text-4xs` |
| Monogram of the 24 px host icon tile | `text-3xs` |
| Time raised of a request card, tool row metadata, monogram of the 28 px tile | `text-2xs` |
| Badges, keys | `text-xs` |
| Mono values, details lines, definition-list labels, compact fields | `text-meta` |
| Body, list rows, labels | `text-sm` |
| Task row title, card and group titles, dialog text on phones | `text-lead` |
| Inputs (no zoom on phones) | `text-base` |
| Empty-panel title on phones | `text-lead-lg` |
| Section and header titles | `text-base`, `text-lg` |
| Page titles | `text-xl` |
| Inline code in rendered Markdown | `text-code` |

`text-4xs`, `text-3xs`, `text-2xs`, `text-meta`, `text-lead`, `text-lead-lg` and `text-code` are `@theme` tokens of `styles/input.css`; the rest is Tailwind's scale. The small sizes extend that scale downwards, the in-between sizes are named by role. A new size is a new token, not an arbitrary value (`text-[14px]` is rejected by the guard, see the review checklist).

## Spacing, radius, breakpoints

- Spacing: Tailwind's 4 px scale; gaps between related controls 8 px (`gap-2`), blocks 12-16 px (`space-y-3`, `p-4`).
- Radius: inputs and icon buttons 8 px (`rounded-lg`), text buttons, composer chips and queued message rows 10 px (`rounded-control`), request cards 12 px (`rounded-xl`), other cards and dialogs 16 px (`rounded-2xl`), the top corners of the phone details sheet 18 px (`rounded-t-sheet`), chips and badges full (`rounded-full`). `rounded-control` and `rounded-sheet` are `@theme` tokens.
- Breakpoints: below 768 px phone layout (bottom bar with a floating create button, one screen at a time); `md` 768 px (rail, list and transcript side by side, details as a panel over the transcript, so a browser split screen keeps the desktop shell); `lg` 1024 px (smaller touch targets: text buttons and inputs 40 px, icon buttons 36 px); `xl` 1280 px (details become a column).

## Icons

`logo()` renders the Dark Factory mark (`src/components/icons/logo.svg`: a saw-tooth roof over six sandboxes, four lit) on a dark 44 px tile with a 1.5 px accent ring, the first entry of the rail. The mark keeps its brand colours (tile `#0c0a09`, roof `#e7e5e4`, lit `#00ff41`, dark `#44403c`) instead of tokens, so it looks the same in both themes. `assets/logo.svg` is the favicon: the same mark on the tile without the ring (`<link rel="icon">` in `layout`). The avatar for forge bot accounts lives in `docs/brand/`. `icon(Icon::Plus)` renders an inline Lucide SVG (ISC licence, `src/components/LICENSE-Lucide.txt`) with `currentColor` and `aria-hidden`. A control that holds only an icon needs an `aria-label`. Add an icon by copying the inner elements of its Lucide SVG into `Icon::body`. `Wrench` (tool call), `BotMessage` (`bot-message-square`, a row written by the system), `Trash` (delete), `Box` (sandbox), `Server` (cluster service, IP literal), `Globe`, `Filter` (`list-filter`, the *Advanced* filters), `GitCommit` (`git-commit-horizontal`, a push in the transcript), `PullRequestDraft` (`git-pull-request-draft`, an opened draft PR in the transcript) and `Ellipsis` are Lucide icons as well (ISC).

`host_icon(host, HostIconSize::{Table, Graph, Panel})` (`components::host_icon`) is the icon of an external host in the egress pages (rules table, events table, graph nodes, details panel). Precedence: a project host, a provider glyph, the provider's letter monogram (when it has no glyph), the `Server` icon for IP literals, the globe. The third argument is the `ProjectHosts` lookup (`components::project_host`), built from the project catalog with `ProjectHosts::from_projects(forge, &projects)`; the egress handlers build it once per stream connection and per rules page request. A project host matches exactly (case, trailing dot, port and brackets ignored; no subdomains, no `*.` entries) and shows the forge icon (`forge_icon`: Forgejo, GitHub or Git; `data-host-icon="forge-forgejo"`, `forge-github`, `forge-git`) of the repository host, the same forge icon for the project's forge API host (the `apiUrl` host of the route that serves its repository, e.g. `api.github.com`; only for a project with a served integration, "Forge API on a separate host", "Forge API host without a served project"), or the issue icon (`issue`) of a tracker on another host. `project_roles` maps a project's repository and issue tracker URLs to roles (the project form and list use only it); `ProjectHosts::from_projects` adds the forge API host role. Scenarios: "Project host before provider monogram" (`github.com` and `api.github.com` of a served project both show the forge icon, not the glyph), "Forge API on a separate host", "Forge API host without a served project" (provider glyph). Otherwise the icon is a rounded square in the provider's tone with its glyph (`data-host-icon="brand-github"`, `brand-anthropic`, `brand-npm`, `brand-go`, `brand-python`, `brand-google`, `brand-bazel`, `brand-kubernetes`, `brand-helm`, `brand-nodejs`, `brand-rust`, `brand-gitlab`, `brand-codeberg`, `brand-aws`, `brand-debian`, `brand-ubuntu`, `brand-alpine`, `brand-fedora`, `brand-redhat`) from the embedded table `components/brands.json`, or its letter monogram if the entry has no glyph (the value is the monogram), or the globe. `brands.json` is an array of `{ "name", "domains", "monogram", "tone", "path" }` objects (`tone` is a status tone name, `path` is optional); a provider is added by one JSON object, no Rust change. `path` is the `d` attribute of a filled 24x24 path from Simple Icons (CC0 1.0, simpleicons.org, simple-icons@14.0.0), drawn with `currentColor` in the tone foreground; the GitHub forge icon (`forge_icon`) uses the `github` entry's path. A test checks that the file parses, names and domains are unique and normalized, and paths contain only path data. The table lists provider domains: GitHub (`github.com`, `githubusercontent.com`, `ghcr.io`, `github.io`), Anthropic (`anthropic.com`), npm (`npmjs.org`), Go (`golang.org`, `go.dev`, `goproxy.io`), Python (`pypi.org`, `pythonhosted.org`), Google (`googleapis.com`, `google.com`, `gcr.io`, `pkg.dev`), Bazel (`bazel.build`), Kubernetes (`k8s.io`, `kubernetes.io`), Helm (`helm.sh`), Node.js (`nodejs.org`), Rust (`rust-lang.org`, `crates.io`), GitLab (`gitlab.com`; only a provider glyph, a GitLab project's repository host keeps the generic Git icon), Codeberg (`codeberg.org`; a project served by the Forgejo integration shows the Forgejo icon), AWS (`amazonaws.com`, `ecr.aws`, `awsstatic.com`, `aws.amazon.com`, `cloudfront.net`; `amazon.com` itself is not AWS; for `cloudfront.net` the glyph names the CDN operator, not the content owner), Debian (`debian.org`), Ubuntu (`ubuntu.com`), Alpine (`alpinelinux.org`), Fedora (`fedoraproject.org`) and Red Hat (`redhat.com`, `redhat.io`); a host matches if it is the domain or a subdomain of it on a label boundary (`api.github.com` yes, `evilgithub.com` no). IP literals (IPv4, IPv6) get the `Server` icon. A wildcard entry (`*.github.com`) uses its suffix. The tones are status tokens (so both themes work). Tiles are 24 px (`Table`), 28 px (`Graph`) and 36 px (`Panel`); every glyph inside, project icons included, is 16 px (`[&_svg]:size-4`, which also reaches the svg that `forge_icon` and the issue icon wrap in a span). The icon is decorative: the host is always written next to it.

## Components

All in `df_web::components`; signatures abbreviated.

### Actions

- `ButtonKind::{Primary, Secondary, Ghost, Danger}`: filled with the accent, outlined, text only, outlined in the danger color (`panel` fill, `failed` border at 40 %, `failed` label, `danger-soft` on hover; confirms something destructive, such as "Cancel task" in its confirmation).
- `button(kind, label)`, `submit_button(kind, label)`, `link_button(kind, href, label)`: a `type=button` button, a submit button, a link that looks like a button.
- Buttons are 44 px high below 1024 px and 40 px from there on, radius 10 px, padding 16 px, width follows the label. Primary labels are `font-semibold`, Secondary and Ghost `font-medium`. Secondary borders use `border` (the label names the control, so the 3:1 border contrast does not apply); inputs keep `border-strong`.
- Designed, not built (`ButtonKind` has no variant for it until a screen needs one): `Ink` (`ink` fill, inverse label `app`; a strong action on a light surface where the accent would compete with another primary action).
- Radios and checkboxes use `accent-color: var(--accent-strong)` (base layer of `styles/input.css`), as PenPot `color.accent-strong`.
- `action_class(kind)`: the classes, for elements that need their own attributes (`hx-*`, `x-*`).
- `icon_label(icon, label)`, `button_with_icon(kind, icon, label)`: a button with a leading icon: Lucide icon 14 px, 8 px before the label, as PenPot's detached `Button` copies ("Edit MCP server" with `Icon::Pencil`, "Delete MCP server" with `Icon::Trash`). `icon_label` is the content for an element that carries `action_class` and its own attributes (`hx-*`).
- `ICON_BUTTON_CLASS`: the one icon-only control (PenPot `Icon button`): ghost (no fill, `muted` icon, `sunk` fill and `text` icon on hover), square 44 px, 36 px from 1024 px, radius 8 px, 20 px icon; needs `aria-label`. Every square icon-only control uses it (dialog close, remove, delete, details, row menu); a color variant goes on top where the design keeps an accent icon (PR / issue links of the details strip: `text-accent-strong!`). Round icon controls (`ROUND_ACTION_CLASS`: Send, Create task; the composer's round "Task options" toggle) are their own control. A chip that is itself the link (the phone project filter) is not an icon button.
- `ROUND_ACTION_CLASS` / `ROUND_PILL_CLASS`: the round accent action inside a message box or card: an icon in a 44 px circle (Send, Create task; needs `aria-label`) and the pill with a word (Save). Use them instead of repeating the classes.
- **Labels name the action, not the object, when the context is clear.** A button that acts on the object the page or row shows says only the verb: "Edit", "Delete", "Connect". A button that acts on another object, or leads to another object's page, names that object: "Edit MCP server" on a credential's page. Icons go next to the label, never in place of it (Lucide `pencil` for edit, `trash` for delete). Icon-only buttons in lists still name the object in their `aria-label` ("Delete credential reference `old-key`"): a screen reader announces the button without its row. Existing pages follow with DF-195.

Do: one primary action per view; give icon buttons an `aria-label`. Don't: use `Primary` for navigation or dismissal.

### Badges and chips

- `Tone::{Running, Waiting, Queued, Completed, Failed, Cancelled, Limited, Review}`: color family (`Review` for `in_review`, `Cancelled` outlined without fill); `Tone::of_status(TaskStatus)`, `Tone::of_run(RunState)`.
- `status_badge(TaskStatus)`: the status name in its tone. `tone_badge(tone, label)`: any label in a tone.
- `chip(label)`: neutral label, for project keys and similar.
- `status_dot(tone)`: a decorative 8 px dot in the color of the tone, next to text that says the same. `StatusDot { tone, size, label }.render()` for the other cases: `DotSize::{Small (6 px, inside a badge), Regular (8 px), Medium (10 px), Large (12 px, the status in the details strip and chat header)}`; a `label` makes it an image with that `aria-label` and `title`. `needs_you_dot(name)` is a labelled `Medium` `Limited` dot ("Needs you" without a name). The hollow dot of a dependency that is not met and the subtask `status_ring` are not status dots.
- `count_label(label)`: a plain count after a label (a tab, the archived chats row): 13 px, `faint`, no pill (PenPot: the `count` layer of `Tab`). `count_pill(label)`: the outlined `done/total` chip of a task with subtasks, mono 11 px `muted` in a `border` outline (PenPot: `subtasks chip`).
- `filter_chip(label, href, active)`: a filter choice; the current one has `aria-current` and the accent-soft style.

Do: derive the badge from the status. Don't: invent a color for a new status; map it to a tone.

### Forms

- `FormErrors`: validation errors by field; the empty name is a message for the whole form.
- `field(label, name, errors, hint, control)`, `text_field`, `textarea_field`, `select_field`: labelled controls with hint (`<name>-hint`) and error (`<name>-error`, `role=alert`); the control references both with `aria-describedby` and sets `aria-invalid` while the field has an error. `INPUT_CLASS` is the shared control style.
- **Dropdowns.** A select hides the browser's arrow (`appearance-none`, `SELECT_CLASS`) and draws the custom chevron (`select_chevron()`: Lucide `ChevronDown`, `muted`, 12 px from the right edge) in a `relative` wrapper; the option list stays native. The browser's own arrow ignores `padding-right` and sits on the edge.
- `markdown_field(&MarkdownField { label, name, submit_name, value, hint, rows, preview, label_hidden }, errors)`: a Markdown text field (monospace, 16 px below 1024 px and on touch-only devices, 13 px otherwise; grows with its text up to 70 % of the viewport and then scrolls) with a view switch centred above it (a segmented radio group, `role=radiogroup`, hidden until the Alpine component `markdownField` runs) and the preview rendered by the server (`POST /markdown/preview`, `markdown::render`). The hint, error, `aria-describedby` and `aria-invalid` work as in `textarea_field`. Use `Preview::Switch` in modals and narrow places (views Editor and Preview, opens on Editor). Use `Preview::PlainTabs` for a short answer inside a card (the text answer of a question): the label on the left and the tabs "Write" and "Preview" (`role=tablist`, arrow keys, opens on Write) at the right end of the same row, the field or preview below at full width; it never attaches the highlighting editor, never loads the editor bundle and has no view switch, "Highlighting" switch or indent hint at any width. Use `Preview::Split` where the field has a page or tab of its own: from 1280 px the switch also offers Split (editor left, preview right, equal height up to the visible page, each column scrolls on its own, opens on Split), and the page already holds the rendered preview; below 1280 px it offers Editor and Preview. `label_hidden` keeps the label for screen readers only, for a field that fills a tab of the same name. `name` is the base of the DOM ids and the key of the field's error; `submit_name` sets the name of the form value when it must differ, so several fields of one page (the text answers of the cards in the inbox) keep unique ids. The view is not stored. Without the script the field is a plain labelled textarea. The preview states are messages inside the field: "Nothing to preview", "Preview not up to date" (Split), "Preview not available" with "Retry", "Text too long for a preview (max 256 KiB)" and the end of the session. The switch renders no `role=tab`, so it never interferes with the `tabs` component of a settings page.
- **Highlighting editor.** From 768 px the `markdownField` component replaces the textarea of a `markdown_field` by the CodeMirror editor of `/assets/editor.js` (`crates/df-web/editor/markdown-editor.ts`; the bundle is loaded on demand and only a build with it has `data-editor-src` on `<body>`). Its theme uses only the CSS variables of the tokens (`--panel`, `--text`, `--border-strong`, `--accent-strong`, `--sunk`, `--faint`, `--muted`), so the color scheme switches without code. Markdown: markers (`#`, `-`, `*`, backticks, fence lines, link brackets and URL) `faint`; heading text semibold in the function color of the configured code theme (the `hl-function` class, colored by the `--hl-function` variable: `Dark Factory` `#1e3a8a` in light, `#93c5fd` in dark, overridden by `/assets/code-theme.css` for a configured theme of `arborium`; the `#` marker stays `faint`; the boards draw `text` headings, the theme color is the decided deviation); strong text semibold `text`; link text `accent-strong`; plain text `text`; inline code on `sunk`. Code inside a fence gets the nine `hl-` classes of the code theme, one per Lezer tag group (keywords and tags `hl-keyword`, types and namespaces `hl-type`, numbers and constants `hl-number`, functions `hl-function`, properties and attributes `hl-property`, strings `hl-string`, comments `hl-comment`), colored by the `--hl-*` variables of `input.css` and overridden by `/assets/code-theme.css` for a configured theme, so a fence looks like the preview; the mapping from Lezer tags is approximate. The editor has a 1 px `border-strong` border, radius 8, the text size and minimum height of the text field, a 2 px `accent-strong` focus ring and no animation. Tab is not bound, Escape is not bound. The switch "Highlighting" (`role="switch"`, 13 px medium `muted` label, a 28 × 16 px track: `accent-strong` on, `muted` off, `panel` knob) sits at the right end of the row of the view switch and shows only where an editor can attach; the hint "Tab moves to the next field. Indent with Ctrl+] and Ctrl+[." (12 px `faint`) shows below the editor while it is attached and describes it for screen readers.
- `readonly_field(label, name, value, errors, hint)`: a value that is shown, submitted and linked to its hint and error but cannot be changed (the project key after creation).
- `readonly_field_compact(…)`: the same for dialogs: 36 px (`h-9`), `sunk` without border, the value in 13 px mono (the destination of "Allow egress").
- `field_label(for_id, text)` and `legend_label(text)`: the label of a control and the legend of a group of controls (`block text-sm font-medium text-muted`). `field` and `markdown_field` use the same class; a hand-built field uses these two.
- `form_error(errors)`: the form-wide message. `field_error(Option<&str>)`: the error of a field or input group.
- `search_menu(button_label, items)` with `MenuItem { href, label, hint, current }`: a button that opens a list of links with a search field (Alpine; filtering happens in the browser over the rendered entries).
- `icon_menu(icon, label, items)`: an icon button (`label`, the current option, is its accessible name and tooltip) that opens a menu of `menuitemradio` links without search; the current one has `aria-checked` and a check icon. The task list's sort menu (`Icon::ArrowDownUp`).
- `form_group(title, body)`: a region named by its `h3` heading (15 px semibold) with a `border` separator above every group but the first of its parent. The General tab, the new-project form and the Integrations tab use it.

Do: render the submitted values again with the errors (HTTP 422, htmx swaps it). Don't: validate in the browser only.

### Overlay

- `dialog(id, title, body)`: native `<dialog>` that opens itself (`showModal()`: focus trap and Escape), removes itself on close and is a bottom sheet below 768 px. A click on the backdrop closes it. `dialog_with(id, title, style, body)` takes a `DialogStyle`: `Sheet` (the default), `Form` (a full-height sheet below 768 px, for forms with many fields) and `Bare` (no frame: the body is the card, as in the new-task composer; the body adds `dialog_close()` itself). `wide_dialog_with_action(id, title, action, body)` is a `Wide` dialog with `action` (a button) in its header, before the close button, as in the sidecar log. `dialog_close()` is a plain close button that may sit inside the dialog's own form. A `modal-close` event on the window (`HX-Trigger`) closes the open dialog.
- `details_panel(title, body)`: the details of the workspace: bottom sheet on phones, slide-over from 768 px, permanent column from 1280 px. Expects the workspace Alpine state in a parent: `WORKSPACE_STATE` in `task_pages.rs` documents `details`, `collapsed`, `sheet`, `dragging`, the named thresholds (`closeBelow`, `fullAbove`, `dragSlop`) and the methods (`setCollapsed`, `sheetToggle`, `sheetDrag*`). The header has the heading on the left and the controls grouped on the right: "Close details" below 1280 px, "Hide details" from 1280 px (no display utility on the header: the stylesheet hides it when collapsed). "Hide details" collapses the column to a 4 rem **strip** that shows only: a "Show details" button, the status dot and icon links to the pull request and issue (name and tooltip as `aria-label` / `title`). The strip is rendered by the live `#task-details` region (`ws-strip`); what it hides is marked `ws-details-full`. The choice is kept in `localStorage['df.details.collapsed']` (read and written in `try/catch`) and applies to all tasks.

**Phone sheet.** Below 768 px the details are a bottom sheet with an 18 px top radius; handle and header stay in view and only the body scrolls, and the sheet does not animate while it is dragged (`data-dragging`). A grey handle (40 x 5 px, `border` token, 8 px from the top) is a real button, "Resize details" (`aria-expanded` while full height). The sheet opens at half the viewport height; dragging the handle up makes it 90 % high, dragging down returns to half, or closes it when released below 25 % of the viewport. A tap or the keyboard toggles half and full. Escape, the backdrop and "Close details" close it. The drag is a small Alpine pointer handler (`setPointerCapture`, no library); the height transition runs only under `prefers-reduced-motion: no-preference`. Without pointer support the sheet keeps its half height. From 768 px nothing changes. The phone bottom bar hides on the transcript screen through a variant on the bar itself (`[body[data-view=task]_&]:hidden`), because a stylesheet rule in the components layer loses against its `flex` utility; the same applies to any element that mixes a display utility with a state rule.

- `ref_dialog(x_ref, title_id, title, open_on_load, body)` (`components::dialog`): a native modal `<dialog>` that lives in the page and is opened by `$refs.<x_ref>.showModal()`, from a menu or a button; the frame (`DIALOG_CLASS`: centered from 768 px, a bottom sheet below), a card with the `h2` title and the body. A click on the backdrop closes it. `open_on_load` opens it as soon as it renders (a dialog that reports a failed action). The "Verify key" dialog is built on it.
- `confirm_dialog(&Confirm { x_ref, title_id, title, body, keep_label, confirm, open_on_load })`: `ref_dialog` with the button row of a confirmation: the keep button (`keep_label`, secondary, closes the dialog) comes first in the DOM, so it stacks below the confirm button on a phone, then the `confirm` button, which the caller builds (a danger button with its own `hx-*` attributes). `body` holds paragraphs of `DIALOG_TEXT_CLASS` and an error line. "Cancel task", "Reset workspace" and "Rotate key" use it.

Do: put the dialog's trigger target in `#composer-slot` (htmx `hx-get`, `innerHTML`). Don't: nest a `<form method="dialog">` in a form; use `dialog_close()`.

### Tabs

- `tabs(label, style, &[TabItem { id, panel_id, label, count, no_save }], selected)` (`components::tabs`): the tab row for the Alpine component `tabs` (`scripts/tabs.ts`), which holds the open tab in `tab` and moves it with the arrow keys, Home and End. Every tab has `role="tab"`, the id `tab-<id>`, `aria-selected`, a roving `tabindex` and `aria-controls` (its panel); the row has `role="tablist"` and `aria-label`. The panels, their `x-show` and the component's `x-data` stay with the caller. `count` adds a `count_label` after the label.
- `TabsStyle`: `Underline` (a page: a 2 px `accent-strong` line under the open tab; the project and persona settings), `Side` (a wide modal: the tabs on the left, a 3 px bar at the left edge; the model provider dialog), `Inline` (the details column of a task or chat, with counts: the same 2 px line, so the selection doesn't rest on two text colours), `Folder` (a card: the open tab joins the panel; the create-issue card). `tab_class(style)` gives the classes of one tab for a tab that is a link (the archive's Transcript and Artifacts tabs, which carry `aria-selected` and a `tab_marker` and load their content with htmx; no arrow keys).
- The view switch of `markdown_field` is not built from `tabs`: the Alpine component `markdownField` runs it (`view`, `select()`).

### Tables

`data_table(head, rows)` with `th(Cell, …)`, `td(Cell, …)` and `tr(…)` (`components::table`) is the one table of the configuration lists (Projects, Credentials, Model providers; PenPot: Config - Projects / "Projects · table with task counters", Config - Credentials / "Credentials · table", Config - Model providers / "Model providers · table"): a card (`rounded-xl`, border, `panel`), an uppercase `faint` header row, `px-5` first cells and `px-3` others, `py-3.5` rows with a top border. `Cell` is `First` (the name), `Text`, `Mono` (URLs, branches, keys), `Number` (right-aligned counters) or `Actions` (the edit button). The card has `min-w-0 max-w-full overflow-x-auto`: a wide table scrolls inside it and never widens the page; its parents must be able to shrink (`min-w-0`).

Two tables are hand-built on purpose, because `data_table` would need options only they use:
- The events table of the network traffic page (`egress/log/page.rs`): it sits inside the events panel without a card of its own, has a sticky header, a column that shows from a container width (`@[680px]:table-cell`) and a live `tbody` whose rows `rows.rs` builds.
- The token table of a run card (`task_pages/view.rs`): three centred mono columns in `text-xs` inside a card of the details column, a compact definition grid rather than a list of entries.

### Configuration views

The project, persona and credential lists share one shape: a `#config-list` region that holds the `page_header` (title, count, create button, phone profile menu on Projects) and the list, so a save updates the count with the list.

- **Form layout.** A modal form is a two-column grid from 768 px and one column below (`form_grid`, `full_row`): project key and name share a row, repository URL, issue tracker URL and image take full rows, base branch and forge credential share a row; persona harness and model share a row; credential fields stack. The footer sits at the bottom right: Cancel (`type=button`, closes the dialog) and the primary action, "Create project" / "Save project" (likewise "persona" and "credential reference"). The project key is typed at creation and read-only afterwards (muted field, hint "The key cannot change after creation."); an edit request with another key is refused with 422.
- **Modal forms.** Create buttons (and the edit buttons of credentials) `hx-get` a form fragment (`/projects/new`, `/personas/new`, `/credentials/{id}/edit`) into `#composer-slot`. The fragment is a `dialog_with(…, DialogStyle::Form, …)`: a centered card from 768 px, a full-height sheet below. A 422 replaces only the `#form` inside the open modal (values kept, error at the field). A successful save answers with the updated list region and the headers `HX-Retarget: #config-list`, `HX-Reswap: outerHTML` and `HX-Trigger: modal-close`, so the list updates and the modal closes without a page load. A plain browser request for a fragment route (no `HX-Request`) redirects to the list; there are no full-page form routes.
- **Project table.** The page uses the full content width (padding 32 / 40 px from 768 px); the header reads "Projects <count>" with the New project button. From 768 px a table card: Project (key chip and name), Repository (forge icon and URL), Branch and the counters Queued / Running (running and rate limited) / Waiting (waiting and limit reached) / Done (completed, cancelled and failed), each with a status dot in the header, and an edit button. Each count is a right-aligned link to the task list of the project with exactly those statuses (`status=queued|running|waiting|done`); zeros are muted (`faint`). Below 768 px the same data is a compact list (PenPot: Config - Projects / "Phone · projects"): per row the key chip, the name and a "Tasks ›" link on top, the forge icon next to the repository URL (mono, truncated), the counts as `<dot> <number> <state>` links with lower-case states, and the edit button as a full-height column at the right. The table scrolls inside its card, never the page.
- **Forge icon.** `forge_icon(Option<&ForgeKind>)`: Forgejo, GitHub or generic Git, named by `aria-label` and `title`. The kind is the integration the instance runs (`WebState.forge`), shown for projects that have a forge credential; never guessed from the host. Licences: the Forgejo logo is the one on the design canvas (viewBox 212, orange and red strokes, so it does not follow the text color), Forgejo logo (c) Forgejo contributors, CC BY-SA 4.0, https://forgejo.org, shown only to identify the forge; the GitHub mark (CC0, simple-icons) is used only to identify GitHub as the forge next to a repository; the generic Git glyph is Lucide (ISC).
- **Forge feedback in the project form.** The Repository URL and Issue tracker URL fields hold their icon inside the field. Typing (`keyup changed delay:300ms`) fetches `GET /projects/forge` and swaps three htmx partials: the two icons and the one-line hint (`#forge-hint`, `aria-live="polite"`). A valid HTTPS repository URL (owner and repository segments) shows the integration and names it in the hint; anything else shows the generic icon and "No forge integration applies". The issue tracker shows the forge icon on the repository's host and a plain tracker icon elsewhere.
- **Persona card.** Cards are ordered by handle. Per card: the 40 px persona avatar, the display name with the muted `@handle`, the commit email (muted, small), "Claude Code · model", a three-line excerpt of the description or the system prompt (`line-clamp-3`; "No system prompt yet" in `faint` when both are empty), the model provider and the edit link (`aria-label="Edit persona <display name>"`). The display name and the edit link open the persona settings page.
- **Persona settings page.** `/personas/{id}` is built from `settings_page_frame`, `tabbed_form(…, TabsStyle::Underline)` and `saved_response` like the project page (`config_pages/persona_page.rs`). Header: the 40 px avatar, the display name (24 px semibold) and "harness · model" (14 px `muted`; below the name row on a phone), the "Persona saved" status and "Save persona". Tabs: **General** (the groups Identity and Agent in the 640 px column; a change of harness or model provider swaps only `#agent-fields`), **System prompt** (a `markdown_field(Preview::Split, rows: 20, label_hidden: true)` at the full width of the panel and nothing else) and **Commits** (the group Commits with the signing key; "Rotate key" and "Verify key on Forgejo" do not save the form). `?tab=system-prompt` and `?tab=commits` open a tab, an unknown value opens General. A 422 opens the tab of the first error and keeps every value. The modal "New persona" holds Identity, Agent (without the system prompt) and Commits (commit email and the no-key note); saving it opens the new page on the System prompt tab (`HX-Redirect`). The system prompt is optional.
- **Persona form.** The 56 px avatar preview (48 px on a phone) left of "Display name" and "Handle" (an input with a fixed `@` in front of it), then "Commit email" with the hint "Author and committer of this persona's commits. Edits apply to runs started after saving.". The preview follows the display name (Alpine component `personaAvatar`, `scripts/persona-avatar.ts`) and is neutral (`sunk` background, `muted` text) until the persona is saved. A handle or email that another persona uses is rejected at its field: "Already used by @linus.".
- **Persona avatar.** `persona_avatar(id, display_name, size)` renders `<span role="img" aria-label="<display name>">` with the first letters of up to two words, centred in a circle. The color is `avatar-<n>` (tokens above): FNV-1a over the bytes of the persona id modulo 8, so renaming a persona keeps its color. Sizes (`AvatarSize`): 56 form (48 phone), 40 card, 32 transcript, 20 task row and task details. It makes no request: no image, no external host. `PersonaLabel { id, name, handle }` is how a persona appears as an author.
- **Empty task list and workspace** (`EmptyPanel`). The list says "No active tasks" (the filter's name) with one sentence about what shows up there and a "Show all tasks" text link; the workspace without a task shows the Tasks icon in a round accent-soft tile, "No task selected", a sentence and the primary New task button with a plus.
- **Empty lists.** `empty_panel` with a sentence on what the item is for and the create button; the empty project list also links to the credential references.

Do: render the list page and the save answer from the same region function. Don't: link to a form page.

### Lists

- `SMALL_HEADING_CLASS`: the small uppercase `faint` 12 px heading, as a class because the element varies (`h2`, `h3`, a header row, a `summary`). Table header rows and the headings of the events table and the request details use it. The labels of an opened tool row ("Input", "Output") are a denser variant of their own (11 px semibold, `text-2xs`).
- `section(title, body)`: titled block of a panel: uppercase faint 12 px header (`SMALL_HEADING_CLASS`), 16 / 20 px padding and a bottom border. `definition_list(&[(label, value)])`: label and value pairs in a grid with a 76 px label column (faint 13 px labels, left-aligned medium values).
- `empty_state(text)`: what an empty list says. `empty_panel(title, text, action)` and the fuller `EmptyPanel { size, icon, title, text, phone_hint, action }` (sizes `Page`, `List`, `Workspace`): the empty state of a list or column: an optional round icon, a title ("No active tasks", "No task selected"), at most one sentence on what the thing is for (plus a phone-only hint) and its one action (a "Show all tasks" text link, a "New task" button).

### Transcript

`components::transcript`: `user_message`, `agent_message(id, author, at, body, markdown)`, `thought`, `run_divider`, `queued_message`, `tool_row(&ToolRow)`, `tool_group`, `plan`, `turn_end`, `notice`, `system_row`, `webhook_row`, `unreadable`. Each takes the DOM id that live updates target. All text is escaped; Markdown is rendered without raw HTML (`crate::markdown::render`).

The transcript reads as a conversation:

- **Bubble.** A board member's message is a right-aligned bubble on `me-bg`, the agent's a left-aligned bubble on `agent-bg` with `agent-fg` text (dark in the light theme, light in the dark one). Name and time (`Peter · 10:42`, UTC) sit under the bubble. Inline code and code blocks in an agent bubble use `code-on-agent`; links keep the bubble's text color.
- **Author.** The author of an agent message is the persona: "Display name @handle · time" under the bubble and the 32 px persona avatar (class `avatar`) at its side; both are read from the current persona, so a rename also renames old transcripts. The author of a board member's message keeps `avatar(initials)`. Task list rows show the 20 px persona avatar (label: display name) before the time; the Persona value of the task details is the avatar, the display name and the muted `@handle`, linked to `/personas`.
- **Avatar.** Every message renders its avatar (class `avatar`). Items carry `data-author="human|agent"` (tool rows and thoughts count as `agent`); CSS hides the avatar of an item when the next sibling has the same author, so only the last message of a group shows it and live appends regroup without re-rendering. Without `:has()` every message keeps its avatar.
- **Tool row.** One line indented to the bubble: the Lucide `wrench` in front (muted, decorative), title, kind, status and a `ChevronDown` at the end that turns 180° when the row is open. The row renders without its content: the panel holds a **Load content** button whose `hx-get` loads the content from the row's endpoint (`/tasks/{key}/tool-calls/{item}`, `/chats/{key}/tool-calls/{item}`) when the row is opened or the button is pressed, with `hx-swap="outerHTML"` and `aria-live="off"` so a screen reader does not read the loaded text by itself; a row that changed in a live update carries its new content already (`ToolPanel::Content`). Every tool row has a thin `border` border above and below; a tool or notice row directly after another drops its top border, so consecutive rows share one line (CSS sibling rule on `[data-tool]` and `[data-system]`). Plans are no tool rows and get no line.
- **Tool details.** `tool_content(locations, blocks, truncated)` renders the content of an opened tool row: a sunk panel (`bg-sunk`, 12 px padding) with sections under small uppercase labels: "Input" (a `command` string as its own highlighted shell block, then the pretty-printed JSON in its own block), "Output" (Markdown once the call is finished, plain text while it runs), "Diff" (highlighted, the path as caption) and "Result" (pretty-printed JSON). Code blocks take their colors from the code theme; text that is not JSON stays plain.
- **Thinking row.** `thought(id, text, body, markdown)` is a tool row (`data-tool`) with the Lucide `brain`, "Thinking" in `muted`, the first non-empty line truncated in `faint` and the chevron. Its open body sits in the same sunk panel; it is plain text while the turn runs and Markdown after it ended.
- **Tool call group.** Two or more consecutive tool calls form a group (`tool_group(id, head, items)`): one `data-tool` wrapper with a head and the nested rows. The head is a button with the `wrench`, "N tool calls", "· N failed" in `status-failed-fg` when any failed, a spinning `loader-circle` with "running" in `status-running-fg` while a call is in progress, and the chevron. Thoughts and notices after the first call of the streak are nested too; a thought before it is not. The nested rows are indented 24 px and drawn without their own outer lines. A group of one call hides its head and looks like a plain tool row. The open state is Alpine's (`open` on the wrapper, `aria-expanded` on the head button).
- **Notice row.** `notice(id, level, code, message)` is a `details` like the tool row (`ml-11`, `data-author="agent"`, `data-system`): the Lucide `bot-message-square` in front (muted; the same for every level, it marks the source), the code in mono tinted by level (`failed` for error, `status-waiting-fg` for warning, `muted` otherwise), the message truncated and a `ChevronDown` that turns when open. Opening the row shows the full message. No background box.
- **System row.** `system_row(id, icon, danger, lead, link, tail)` renders what the control plane did on the forge, and the interrupted-turn row (`Stop` icon, "Interrupted by <name>"), as one non-expandable line in the notice layout (`ml-11`, `data-author="agent"`, `data-system`, so it shares divider lines with tool and notice rows): the icon, then the text tinted `accent-strong` (`failed` for a failed push). Icons: `GitCommit` (`git-commit-horizontal`) for a push, `PullRequestDraft` (`git-pull-request-draft`) for an opened draft PR, `PullRequest` for an opened non-draft PR and a PR marked ready. Texts: `Pushed <branch> <old7>..<new7>` (`<new7>` alone for a created branch), `Push to <branch> rejected <reason>`, `Opened draft PR #<n>`, `Opened PR #<n>`, `PR #<n> ready for review`. The `#<n>` is a link (`rel="noopener noreferrer"`, new tab) only for an `http` or `https` URL, otherwise plain text.
- **Webhook row.** `webhook_row(id, lead, link, tail)` is a received forge event in the notice layout (`ml-11`, `data-system`): the Lucide `webhook` and the link in `accent-strong` (underlined, the PR number or the CI check name, only for an `http(s)` URL), the rest of the sentence in `muted` ("alice requested changes on PR #41", "CI check test failed on factory/task/DF-12"). The queued stack shows the same sentence after the "Forge events: " prefix.
- **Hidden block.** A content block marked `hidden` (an instruction for the agent) is not shown unless the instance option `web.showHiddenBlocks` is set. Then `user_message` shows it below the visible text in the bubble: a `border` rule above, `muted` text and the `faint` label "Instruction for the agent" (`text-xs`). The queued stack shows it inline in the single-line row, `muted` and with the same label (`data-hidden`, no rule above); a queued message of only hidden blocks has no row and is not counted unless the option is set.
- **Run divider.** `run_divider(id, number, started_at)`: a rule with "Run #2 started · Oct 23 10:20" in front of the first item of each run.
- **Queued stack.** `pending_region` renders the `#pending` stack above the message input, oldest first: a header "N queued · <persona> reads them at the next turn" ("N queued · sent with the next run" on a `failed` or `completed` task) and a list capped at three rows that scrolls inside itself, so the input keeps its place (board "Desktop · many queued messages"). The stack lists every undelivered message (human, agent or system). Each message is a row, `queued_message(key, id, author_prefix, parts, queued_at, QueuedState)`: a single line (`h-11 lg:h-9`, text truncated with the full text in `title`, queue time and buttons inline). Only non-human rows carry a prefix, `<author>: ` in `text-xs text-faint` with the agent's persona name or the system's display name (e.g. "Task assignment: ", never the reason code); `author_prefix` is `None` for human authors. `QueuedState` is `Editable`, `WaitingForDelivery` or `NotDelivered`. Held-back messages offer "Edit queued message" (loads the text into the input) and "Remove queued message" (`hx-delete`); forwarded ones offer neither and say where they stand: "waiting for delivery", or "not delivered, sent with the next run" on a `failed` or `completed` task (the next run sends them again). The row has a dashed `border-strong` border, a 10 px radius and the app background; it is highlighted (accent-soft) while it is being edited.
- **Message input.** One rounded box holds the text and the round Send button ("Send"; "Save" while editing), as on the canvas. `message_box(textarea, actions)` (`components::forms`) renders the box (`#message-box`, `group`, a `focus-within` border) with the `sr-only` label "Message" for `#message` before it; the caller builds the textarea (class `MESSAGE_TEXTAREA_CLASS`, its Alpine attributes) and the action slot (`composer_action`, Save).
- **Stop and cancel.** "Stop run" is a compact secondary button in the head row of an active run card (not while it is `finalizing`) and an entry of the status switch. While a turn of the active run is `running` and the message box is empty, the round Send button is an Interrupt button (`ink` background, square icon): it ends the turn and keeps the run, with no confirmation. It is Send again as soon as text is typed, so queueing a message during a turn still works (CSS only: `group-has-[textarea:placeholder-shown]`), and it disappears when the turn ends. "No turn is running" shows in the queued stack when the turn had ended meanwhile. "Cancel task…" opens a native `<dialog>`: title "Cancel <KEY>?", what happens (stops run #n, discards N queued messages, closes the pending requests; PR and issue stay), the hint "A new message reopens the task.", and "Keep task" (secondary) and "Cancel task" (danger). Centered from `md`, bottom-anchored on a phone with full-width stacked buttons, danger first. A `cancelled` task or run has the outlined badge (`border-border-strong`, `bg-panel`, `text-muted`). Boards: "Desktop · stop and cancel", "Desktop · cancel task confirmation", "Phone · stop and cancel", "Phone · cancel task confirmation", "Phone · stop from composer"; `Status badge` variant `Cancelled`.
- **Details overview.** Sections in this order, each with the uppercase header: Now (status dot and the status line, or the status label), Links (PR and issue cards, or "No pull request or issue yet."), the status / project / persona (with its harness, muted) / branch list, Description, Runs. The **Status** row is a select like the project filter (plain trigger with the status name and a chevron; menu with a check on the current status, "Mark done" (disabled while the task is `queued` or `running`) and "Cancel task…" last in the danger color, no chips); a `completed` task shows the plain status name instead. Board: "Desktop · in review" (menu open). A run without recorded usage (finished or still running) shows "<model or default model> · no token usage recorded" instead of the token table. Runs is the last section and has no bottom border. Runs is a disclosure (`<details>`, closed by default, not persisted) whose summary is the section header with a chevron (right when closed, down when open) and the run count ("Runs 2"); the runs are listed newest first. From 768 px only the runs list scrolls: the sections above stay fixed, the open `<details>` fills the remaining column height and its header stays in view; the Description text is cut after three lines with the full text in `title`. Boards: "Desktop · runs collapsed" (closed), "Desktop · light" (open) and "Desktop · many runs" (scrolling list). The Description is a disclosure whose summary looks like the other section headers.
- **List row.** The selected task has a 3 px accent edge and the accent-soft background, the others a transparent edge (nothing shifts); title 15 px medium on one line.
- **Run card.** In the details (each card is an `li` with the id `run-card-<run id>`, so morphing keeps an open disclosure with its run): `#n` as a link to the run divider in the transcript (`#run-n`; `accent-strong`, underline on hover), status badge, start time on the right, one line of the failure reason (longer or multi-line text: the full text in a `<details>` disclosure) and the token table per model: the model name on its own line (truncated, full name in `title`), below it the columns in / out / cache (read / write) with right-aligned compact counts (`9.4k`, `182k`, `1.2M`; the exact value in `title`). A run without recorded usage shows the muted line "<model or default model> · no token usage recorded" instead of the table.
- **Editing bar.** While a queued message is edited, the message input shows "Editing a queued message" with Cancel (restores the earlier draft) and Save replaces Send (`hx-patch`). If the message was forwarded meanwhile, the answer (409) keeps the text in the input and shows "The agent has already received this message." above the stack.

Do: keep the stack and the input in one Alpine scope (`draft`, `saved`, `editing`). Don't: show queued messages inside the transcript.

### Markdown

Rendered Markdown (`md-body`, `markdown::render`) looks the same wherever it appears: agent and user bubbles, tool rows, request cards, the artifact view and the preview of a Markdown field. The rules are in `@layer components` of `styles/input.css`.

- **Tables.** A table keeps its natural width inside a box the width of the Markdown column and scrolls there (`overflow-x-auto`, a native scrollbar below it); the page never scrolls sideways. Cells are `px-3 py-1.5`, top-aligned and left-aligned in the surrounding text size, and wrap only at spaces (`overflow-wrap: normal`): a long word or URL widens the table instead of breaking in the middle. Every row, the last one included, has a 1 px line in the text color of its surface at 20 % (`border-current/20`); the header row is semibold with its line at 40 %. No fill: one rule serves the inverted agent bubble, the user bubble and panels. Design boards: PenPot page `Tasks - Markdown`.
- **Inline code.** Mono at 0.9 em (`text-code`), 4 px radius, 4 / 2 px padding, on `sunk` by default. The agent bubble is inverted and marks itself `md-agent`, which keeps `code-on-agent`; `md-user`, `md-tool`, `md-request` and the preview panel (`md-preview-panel`) sit on `panel` or `sunk` as before. A new place for Markdown needs no rule of its own. Known weak spot: in the dark theme the chip of the agent bubble (`code-on-agent` `#d6d3d1` on `agent-bg` `#e7e5e4`) barely stands out from the bubble; its text stays readable.

### Task rows and request cards

Both are PenPot components that live in `components/`; the pages build them from their data.

- `task_row(&TaskRow { key, href, level, current, dot, badge, chip, persona_id, persona_name, updated_at, title, placeholder_title, struck, detail, meta, control })` (`components::task_row`; PenPot: `Task row`): one `li` of the task list. The key line holds the needs-you dot, the key in mono, the status badge, the subtask chip (`count_pill`), the persona avatar and the time raised; below it the title (15 px for a top-level task, 14 px for a subtask; italic and muted while it is the placeholder, struck through when completed), one line of detail ("Resumes at …", "N subtasks need you" or the status line) and, on top-level rows, "project · persona". `RowLevel::Top` rows have a bottom divider; a `RowLevel::Sub` row sits 20 px further right below a vertical tree guide and has the divider only when it is the last one. The open task has `aria-current="page"`, a 3 px accent edge and the `accent-soft` fill. `control` is the link in the left gutter (the disclosure chevron or the scope link), which `task_pages::tree` builds from the list's filters. A row link swaps the task into the workspace without touching the list.
- `request_card(&CardData, error)` (`components::request_card`; PenPot: `Request card`; the routes, the loading and the live stream stay in `requests.rs`): a question or approval request on `sunk` with a `border-strong` border in both themes, a 12 px radius (`rounded-xl`), 16 px padding and 12 px block spacing. This neutral frame is shared by pending, answered, approved and denied cards; state colors stay on the semantic badges. Kind, task and state sit in the header row, the time raised at the bottom left (`text-2xs`, `faint`). A question card has a fixed order: header chip "Question · <kind>" (Single choice, Multiple choice, Text) and "Blocking" while pending, the question as Markdown, the input or the answer, the field error directly under the input (a card-wide `role=alert` line for server errors), the "Answer" button (right-aligned from 1024 px, full width below) and the time. All inputs sit in one form posting to `/requests/{id}/answer`. Single choice: a `<fieldset>` labelled by the question with one radio row per option (label in `text`, description in `muted` below) and "Other" last (`value="_other"`, with a text input below it). Multiple choice: the same rows as checkboxes and a limit hint line in `muted` (`aria-describedby`). Text: `markdown_field` with `Preview::PlainTabs`, label "Your answer", `rows: 4`. Rows are at least 44 px high below 1024 px (`min-h-11 lg:min-h-9`, 56 px when an option has a description), the whole row is the click target, the control is 20 px and checked controls use `accent-strong`; nothing is preselected. A rejected answer returns the card with status 422, the submitted values and the error under the input (`aria-invalid`, `<id>-error` with `role=alert`). The answered view lists every option read-only: chosen ones in `text` with the Lucide `circle-check` (single) or `square-check` (multiple) icon and the screen-reader text "chosen", the others in `muted`, then "Other: <text>"; a text answer is rendered Markdown on a `panel` block; below it "Answered by <name> · <time>". A pending approval offers a radio group of the scopes the type offers (narrowest preselected), an optional comment, Approve and Deny. Decided cards show the outcome and the decider without decision forms or actions. The same card is used on the `/requests` inbox, the task timeline and the chat timeline; it replaces itself (`outerHTML`) on a decision. Live updates send each card as a `<template data-request-card>` (and each removal as `<template data-request-delete>`) to the hidden sink `#request-updates` of the page; the Alpine component `requestCards` (`scripts/requestCards.ts`) inserts, replaces or removes the card and moves the old answer form into the new card while the question is pending and unchanged, so a draft survives.

### Shell

- `count_badge(id, count)` (`components::shell`): the pending count on the Requests entry of the rail and the bottom bar, hidden at zero; the pages render it empty and the live stream of the inbox fills it.
- `rail(active, compose_href, shell)`: navigation rail from 768 px (sections: Chats, Tasks, Requests, Routines (Lucide `calendar-clock`) and "Network traffic" at `/egress/log`; at the bottom above the avatar the Settings link, Lucide `settings`, href `/projects`, current on every page of the settings area, projects included). First the logo (link to `/tasks`, name "Dark Factory"), then the accent new-task button, then icon-only links to the sections. A section's name is its `aria-label` and `title` (tooltip); there is no visible label. The current section has `aria-current="page"` and a bar at the rail's edge. The rail ends with the profile menu: a 44x44 trigger (`aria-label="Account menu of …"`) holding the 34 px initials avatar. There is no separate log-out button.
- `bottom_bar(active)`: below 768 px: Requests, Tasks, Chats, Routines and Projects, with 8 px padding at the sides. Chats (in the middle) has the weight 86 and an 18 px icon with a 13 px label, the others the weight 72, a 16 px icon and a 12 px label; every icon sits in a 24 px box, so the labels share one baseline, and the Requests count badge hangs over the box's corner. The screen's create action is not in the bar but the round button (`CreateAction { label, href }`: "New project" on Projects, "New chat" on Chats, "New routine" on Routines, "New task" elsewhere; `layout` derives it from `Nav`). Personas and Credentials are not part of it and Log out moved to the profile menu. The bar is hidden while a transcript is shown (`body[data-view=task]`).
- `settings_sidebar(active)` (`components::shell`, rendered by `layout` for the pages in `SETTINGS_SECTIONS`: Projects, Personas, Credentials, Model providers, Egress rules, and for a project's settings page, `Nav::ProjectSettings`, which marks Projects and shows no bottom bar): a 224 px sticky column between rail and `main`, from 768 px only, with `panel` background and a right border. Title "Settings", then entries 36 px high with a 16 px icon and the label; the open entry is on `sunk` with a 3 px accent bar at its left edge and `aria-current="page"`.
- `profile_menu(shell)` (`phone_profile_menu(shell)` adds the `md:hidden` wrapper for the phone header): one component for the rail (bottom, from 768 px) and the phone (top right of the task list and Projects, wrapped in `md:hidden`). The avatar with the user's initials (`aria-label="Account menu of …"`) opens a menu with name and role ("board member"), a divider, Docs, Log out (`hx-post="/logout"`), a divider and the footer `Dark Factory <version>` (12 px, `text-faint`, 8 px vertical / 12 px horizontal padding; `dev` for unstamped builds). On phones the menu opens below the avatar, right-aligned; on the rail it opens above the avatar, left-aligned, 8 px gap, over rail and content. Docs is a link (`target="_blank"`, `rel="noopener"`, `aria-label="Docs (opens in a new tab)"`, same row style as Log out, 44 px high) to `https://www.dark-factory.eu/docs/<version>/` (`docs/dev/` for an unstamped build) with the Lucide `external-link` icon (`Icon::ExternalLink`) in front of the label. `Shell { display_name, version }` (extractor in `layout.rs`) carries both into `layout`.
- `page_header(title, count, actions)`: the title row of a page, "Projects 3" with the number of entries when `count` is given, and the page's actions on the right. `avatar(initials)`, `initials(name)`.
- `layout(title, nav, shell, body)` is the frame of a page outside the task workspace: it fills the content width (padding 16 px, 32 / 40 px from 768 px) and has no maximum width.
- `workspace_layout(title, view, compose_href, shell, body)` is the frame of the task workspace: it uses the full width, and `view` picks the screen a phone shows.

## Patterns

- **Page shell.** Rail (desktop) or bottom bar (phone) around `main`. The phone bottom bar holds Requests (count badge), Tasks, Chats, Routines and Projects (`bottom_bar`). The create action of the screen (New task, "New project" on Projects, "New chat" on Chats, "New routine" on Routines) is a separate round button (`floating_create`, 56 px, `accent`, shadow `shadow-fab`, plus icon 28 px, stroke 3) fixed 16 px from the right edge and 16 px above the bar, below 768 px only; it hides on the transcript screen like the bar. `main` pads 152 px at the bottom on phones (bar 64 + gap 16 + button 56 + gap 16), and the task list's own scrolling list 88 px, so the last row stays reachable. Pages outside the navigation (errors) use `Nav::None`.
- **Three-column workspace.** List, transcript, details (`/tasks`, `/tasks/{key}`, one template). `body[data-view=list|task]` says which screen a phone shows. Selecting a task is an `hx-get` of the page with `hx-select="#ws-detail"` and `hx-push-url`: the list and its stream stay untouched, the old detail stream closes with the replaced region.
- **List and detail on phones.** The list is a screen of its own; the transcript has a back link and the details open as a bottom sheet.
- **Composer details.** The project chip and the filter menu trigger are 10 px rounded rectangles; the assignee picker has no border; Create task uses the arrow-up icon; the text has no outline and the card shows focus with a stronger neutral border (`focus-within:border-border-strong`, no accent; the transcript message box does the same, both are `border-border` at rest); the close button is the shared icon button.
- **New-task composer.** A `Bare` dialog: no frame, the project chip and a linked-issue chip above a rounded card that holds the description, a round `+` button on the left (`ROUND_TOGGLE_CLASS`; "Task options", `aria-expanded`; `round_toggle_state(expr)` is its `:class` expression: outlined while closed, accent border and soft fill while open) that opens a 280 px popover below the card (group "Linked issue and branch": label "Linked issue", a mono `#` prefix and the numeric field `issue_number`, a help sentence naming the selected project; then label "Existing branch" and the text field `branch` with its help sentence; Escape and a click outside close it; inline below the card on phones, where the bottom sheet leaves no room) and, once a value is entered, an "Issue #n" chip and a "Branch name" chip (git-branch icon) above the card, each with a remove button, the assignee picker next to the round submit button ("Create task"); there is no "Options" text. A server error of the branch (held, invalid, several PRs, forge) shows in `text-failed` below the description, above the buttons, with the values kept; the task details mark an attached pull request with the neutral "attached" badge (`Tone::Queued`) after its link.
- **Sheets and dialogs.** A modal task (composer) is a `dialog`; context that belongs to a view (details) is a `details_panel`.
- **Forms and validation.** `hx-post` on the form with `hx-target="this"` (or `#form`) and `outerHTML`; failure answers 422 with the form. Success answers `HX-Redirect` (the composer opens the new task) or, for configuration forms in a modal, the updated list with `HX-Retarget` and `HX-Trigger: modal-close`.
- **Empty and loading states.** `empty_panel("No active tasks", …)` with its action; there are no spinners because pages are server-rendered and updates stream in.
- **Live updates.** Regions with a stable id (`#task-rows`, `#task-head`, `#task-details`, `#runs`, `#pending`, `#transcript`) are replaced over SSE with `outerMorph`; the morph ignores `open`, `style` and `aria-current` so client state survives.

## PenPot mapping

The design lives in the PenPot file "App Design" (`docs/design-workflow.md`). A CSS token has the name of its PenPot token (`color.<path>` is `<path>` with dots as hyphens), so a board is compared with the app by token name. The tables list what the file holds (read through the PenPot MCP, `openspec/changes/web-ui-components-and-tokens/penpot-inventory.md` has the values) and what the code does with it. "code only": the code has it, the file doesn't. "designed, not built": the file has it, the code doesn't.

### Components

| PenPot component | Variant | Rust |
|---|---|---|
| `Button` | Style Primary, Secondary, Danger | `button`, `submit_button`, `link_button`, `action_class` with `ButtonKind::{Primary, Secondary, Danger}` |
| `Button` | Style Ink | designed, not built |
| `Button` | Icon Plus | `icon(Icon::Plus)` inside a button |
| `Icon button` | Icon, Size Desktop / Phone, State Default / Hover | `ICON_BUTTON_CLASS` with `icon(Icon::…)`; Desktop and Phone are `size-11 lg:size-9`, Hover is `hover:` |
| `Status badge` | Queued, Awaiting dependencies | `status_badge(TaskStatus::Queued / AwaitingDependencies)`, `Tone::Queued` |
| `Status badge` | Running | `status_badge(TaskStatus::Running)`, `Tone::Running` |
| `Status badge` | Waiting, Blocked | `status_badge(TaskStatus::Waiting / Blocked)`, `Tone::Waiting` |
| `Status badge` | In review | `status_badge(TaskStatus::InReview)`, `Tone::Review` |
| `Status badge` | Completed | `status_badge(TaskStatus::Completed)`, `Tone::Completed` |
| `Status badge` | Rate limited | `status_badge(TaskStatus::RateLimited)` (and `LimitReached`), `Tone::Limited` |
| `Status badge` | Failed | `status_badge(TaskStatus::Failed)`, `Tone::Failed` |
| `Status badge` | Cancelled | `status_badge(TaskStatus::Cancelled)`, `Tone::Cancelled` |
| `Task row` | State Default / Selected, Sub No / Yes | `task_row(&TaskRow { current, level: RowLevel::{Top, Sub}, … })` |
| `Task row` | State Pending | `task_row` with the needs-you dot (`needs_you_dot`) |
| `Request card` | Kind, State, Size | `request_card(&CardData, error)`; Kind and State come from the request (`RequestKind`, `RequestState`), Phone is the same markup at a narrow width |
| `Answered option` | Mark Circle / Square / None | `question::answered` (`Icon::CircleCheck` for single choice, `Icon::SquareCheck` for multiple choice, no mark for an option not chosen) |
| `Question option` | Control Radio / Checkbox, State Off / On | `question::input` (radio and checkbox rows) |
| `Tab` | Style Underline | `tabs(…, TabsStyle::Underline, …)`; the details tabs (`TabsStyle::Inline`) and the archive link tabs (`tab_class(TabsStyle::Underline)`) are drawn as Underline |
| `Tab` | Style Side | `tabs(…, TabsStyle::Side, …)` |
| `Tab` | Style Boxed | `tabs(…, TabsStyle::Folder, …)` |
| `Field tabs` | Write, Preview | `markdown_field` with `Preview::PlainTabs` (tabs of the `markdownField` component) |
| `Rail` | Active | `rail(active, …)` |
| `Bottom bar` | Active | `bottom_bar(active, &CreateAction)` |
| `Settings nav` | Active | `settings_sidebar(active)` |
| `Profile menu` | none | `profile_menu`, `phone_profile_menu` |
| `Create button` | none | `floating_create(&CreateAction)` (phone) and the rail's create button |
| `Artifact type badge` | none | `type_label(mime_type)` on the artifact card |
| (none) | none | code only: `confirm_dialog`, `ref_dialog`, `status_dot`, `count_label`, `count_pill`, `field_label`, `message_box` |

### Tokens

Every row is a token of the sets `light` and `dark`. The values of a pair can differ between PenPot and `styles/input.css` (`me-bg`, `rail-active`, the dark status and avatar backgrounds): this mapping names the pairs, it does not compare values.

| PenPot token | CSS token | Note |
|---|---|---|
| `color.app` | `app` | |
| `color.panel` | `panel` | |
| `color.sunk` | `sunk` | |
| (none) | `raised` | code only |
| `color.border` | `border` | |
| `color.border-strong` | `border-strong` | |
| `color.text` | `text` | text and the focus ring |
| `color.ink` | `ink` | fills (the Interrupt button) |
| `color.on-ink` | (none) | designed, not built: fills use `text-panel` |
| `color.muted` | `muted` | |
| `color.faint` | `faint` | |
| `color.accent` | `accent` | |
| `color.on-accent` | `on-accent` | |
| `color.accent-strong` | `accent-strong` | |
| `color.accent-soft` | `accent-soft` | |
| `color.selected` | (none) | designed, not built: the selected row uses `accent-soft` |
| (none) | `fab-shadow` | code only |
| `color.failed` | `failed` | |
| `color.danger-soft` | `danger-soft` | notices and the board alert; badges keep `color.status.failed.bg` |
| `color.me-bg` | `me-bg` | the value differs (`#ECEBE9` / `#292524` in PenPot) |
| `color.avatar-me` | (none) | designed, not built: the own avatar uses `sunk` |
| `color.agent-bg` | `agent-bg` | |
| `color.agent-fg` | `agent-fg` | |
| `color.code-on-agent` | `code-on-agent` | |
| `color.rail` | `rail` | |
| (none) | `rail-ink` | code only |
| `color.rail-active` | `rail-active` | the dark value differs (`#292524` in PenPot) |
| `color.status.running.bg` | `status-running-bg` | |
| `color.status.running.fg` | `status-running-fg` | |
| `color.status.running.dot` | (none) | designed, not built: `Tone::dot_class` uses the `fg` token |
| `color.status.waiting.bg` | `status-waiting-bg` | |
| `color.status.waiting.fg` | `status-waiting-fg` | |
| `color.status.queued.bg` | `status-queued-bg` | |
| `color.status.queued.fg` | `status-queued-fg` | |
| `color.status.completed.bg` | `status-completed-bg` | |
| `color.status.completed.fg` | `status-completed-fg` | |
| `color.status.failed.bg` | `status-failed-bg` | |
| `color.status.failed.fg` | `status-failed-fg` | |
| `color.status.limited.bg` | `status-limited-bg` | |
| `color.status.limited.fg` | `status-limited-fg` | |
| `color.status.review.bg` | `status-review-bg` | |
| `color.status.review.fg` | `status-review-fg` | |
| (none) | `diff-add` | code only: line tint in diffs, the status colour at 15 % |
| (none) | `diff-del` | code only: line tint in diffs, the status colour at 15 % |
| (none) | `diff-word-add` | code only: word emphasis in diffs, not drawn on the boards |
| (none) | `diff-word-del` | code only: word emphasis in diffs, not drawn on the boards |
| `color.avatar.1.bg` | `avatar-1-bg` | |
| `color.avatar.1.fg` | `avatar-1-fg` | |
| `color.avatar.2.bg` | `avatar-2-bg` | |
| `color.avatar.2.fg` | `avatar-2-fg` | |
| `color.avatar.3.bg` | `avatar-3-bg` | |
| `color.avatar.3.fg` | `avatar-3-fg` | |
| `color.avatar.4.bg` | `avatar-4-bg` | |
| `color.avatar.4.fg` | `avatar-4-fg` | |
| `color.avatar.5.bg` | `avatar-5-bg` | |
| `color.avatar.5.fg` | `avatar-5-fg` | |
| `color.avatar.6.bg` | `avatar-6-bg` | |
| `color.avatar.6.fg` | `avatar-6-fg` | |
| `color.avatar.7.bg` | `avatar-7-bg` | |
| `color.avatar.7.fg` | `avatar-7-fg` | |
| `color.avatar.8.bg` | `avatar-8-bg` | |
| `color.avatar.8.fg` | `avatar-8-fg` | |
| `color.code.bg` | `hl-bg` | the `Dark Factory` code theme, the default of `web.codeTheme` |
| `color.code.text` | `hl-text` | |
| `color.code.keyword` | `hl-keyword` | |
| `color.code.string` | `hl-string` | |
| `color.code.number` | `hl-number` | |
| `color.code.type` | `hl-type` | |
| `color.code.function` | `hl-function` | Markdown headings and the editor headings |
| `color.code.property` | `hl-property` | |
| `color.code.comment` | `hl-comment` | |

PenPot has no typography, radius, spacing or shadow token. The type and radius tokens of the code (`text-meta`, `rounded-control`, see "Type" and "Spacing, radius, breakpoints") have no PenPot counterpart.

## Review checklist for a new view

- [ ] Built from components; no raw palette color, no hand-written hex value. The guard `no_page_uses_a_palette_colour_or_an_arbitrary_type_or_radius_value` (`components/mod.rs`) fails on a palette colour, `white`, `black` (the dialog scrim `backdrop:bg-black/50` and `bg-black/40` excepted) and on an arbitrary font size, line height, letter spacing or radius.
- [ ] Looks right in light and dark (switch the system setting).
- [ ] Usable at 390 px: no horizontal page scroll, targets of 44 px, nothing hover-only.
- [ ] One primary action; icon-only controls have an `aria-label`.
- [ ] Button labels follow the action-label rule ("Actions"): the verb alone on the page's own object, verb and object otherwise.
- [ ] Keyboard: every action reachable, focus ring visible, dialogs close with Escape.
- [ ] Text contrast of any new token pair is at least 4.5:1, listed above and added to `TEXT_PAIRS` in `crates/df-web/src/components/mod.rs`.
- [ ] Forms re-render with values and errors on 422.
- [ ] HTML unit test for new components; page test for the view.
- [ ] No third-party host (fonts, icons, scripts).
