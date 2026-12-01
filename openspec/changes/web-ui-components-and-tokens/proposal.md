# Proposal

## Why

`docs/design-system.md` promises that new views are built from components and tokens and need no new styling decisions. The code doesn't keep that promise. Confirmation dialogs, tab rows, status dots, count pills and field labels are rebuilt by hand in several places. Two PenPot components (`Task row`, `Request card`) live in page modules. 105 arbitrary type and radius values (tests and snapshots included) (`text-[13px]`, `rounded-[10px]`, …) bypass the token set. Several CSS tokens have different names from their PenPot tokens (`ink` vs `color.text`), so every comparison with the design needs a translation table that is only partly written down. The guard against raw palette colours covers only the task pages. Pre-MVP is the time for the breaking renames this needs. Five tech-debt entries sit in the same files (one-off composer classes, the stylesheet size cap, icon bodies, a toast hidden by modal dialogs, a PenPot board without its surface token) and are fixed along the way.

## What Changes

- **New components in `crates/df-web/src/components/`:** a confirmation dialog (`confirm_dialog`, replacing the 3 hand-built confirmations and the frame of the "Verify key" dialog), `tabs` (one tab row for the 6 hand-built `role="tablist"` rows), `status_dot` (replacing 7 copies of `size-2 rounded-full … dot_class()`, and the base of the existing `needs_you_dot`), `count_label` (the plain count after a tab label and the archive entry) and `count_pill` (the outlined subtask `done/total` chip), both as PenPot draws them, `field_label` / `legend_label` and `SMALL_HEADING_CLASS` (the 11 hand-written `block text-sm font-medium text-muted` labels and the uppercase `faint` headings).
- **Moved into `components/`:** the PenPot components `Task row` (`task_row`, from `task_pages/tree.rs`, as `task-list-tree` built it) and `Request card` (`request_card` with `CardData`, from `requests.rs`), and `count_badge` (the live pending count of the navigation, today imported by `components/shell.rs` from `requests.rs`).
- **Copies replaced** by the components above. The two hand-built tables (the egress events table and the token table of a run card) were checked against `data_table`. Neither fits, and the design records why.
- **PenPot mapping:** `docs/design-system.md` gets a table that maps each PenPot component and variant to its Rust function and enum value, and each PenPot token to its CSS token.
- **BREAKING (internal): CSS tokens renamed to their PenPot names:** `line` → `border`, `line-strong` → `border-strong`, `ink` → `text` (text) and `ink` (fills, as PenPot `color.ink`), `accent-text` → `accent-strong`, `danger` → `failed`, `bubble-agent` / `on-bubble-agent` → `agent-bg` / `agent-fg`, `bubble-me` → `me-bg`, `rail-hover` → `rail-active` (task 1.1 read the PenPot names: `accent-soft`, `on-accent` and `code-on-agent` keep theirs; `raised`, `fab-shadow`, `danger-soft` and `rail-ink` have no PenPot token and stay, "code only"). Utilities change with them (`border-line` → `border-border`, `text-ink` → `text-text`). The rendered UI looks the same.
- **Type and radius tokens:** `@theme` tokens in `styles/input.css` for every arbitrary font size (`text-meta` 13 px, `text-lead` 15 px, `text-lead-lg` 17 px, `text-2xs` 11 px, `text-3xs` 10 px, `text-4xs` 9 px, `text-code` 0.9 em) and radius (`rounded-control` 10 px, `rounded-t-sheet` 18 px). The arbitrary values are removed.
- **Styling guard for every page:** a test over the compiled stylesheet fails on any Tailwind palette colour utility and any arbitrary font-size, line-height, letter-spacing or radius utility anywhere in the crate. The rendered-page check of the task pages stays and uses the same rules.
- **Markdown tables:** cells wrap only between words (today `overflow-wrap: anywhere` on `.md-body` breaks words mid-word inside a narrow column). Rows are separated by a faint line, the header row is bold, and a wide table scrolls in its own box, everywhere Markdown is rendered. Inline code outside an agent bubble gets the background of its own surface. Today a plain Markdown body, such as the artifact view, inherits the agent bubble's `code-on-agent`.
- **Contrast check in the e2e suite:** axe-core's `color-contrast` rule runs over the main pages (inbox, task timeline and details, chat, artifact view, Markdown preview, settings) in light and dark mode and fails on text below 4.5:1 (3:1 for large text). The defects the `question-kinds` review found by eye are fixed: the avatar link underline (already fixed by `question-kinds` 5.6: `persona_avatar.rs`, test `an_avatar_inside_a_link_has_no_underline_in_any_state`; the check keeps it fixed), the details tab marker (non-text, which axe doesn't check; the `tabs` component fixes it) and inline code in non-bubble Markdown.

- **Tech debt fixed** (design D13; each register entry is deleted with its fix):
  - TD-47: the message box (`#message-box` and its textarea) becomes the component `message_box`, and the round "Task options" toggle of the new-task composer (the entry's "Link issue" `+`) a named constant in `components/`.
  - TD-126: the stylesheet size test states its budget and why, and the three `focus-visible:after:ring-*` classes become one shared class, before the new components add variants.
  - TD-129: the panel of the PenPot project settings boards ("Config - Projects") is bound to the surface token, so the Dark theme preview matches the app.
  - TD-133: while a modal dialog is open, the toast region moves into it, so an error toast of a dialog action shows above the dialog and is announced.
  - TD-136: the SVG bodies of `Icon` move to `crates/df-web/src/components/icons/*.svg` and are included with `include_str!`; the `too_many_lines` opt-out goes. Not `assets/icons/` as the entry suggests: everything under `assets/` is served (design D13).

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `web-ui-shell`: "Controls follow the design system" names the renamed tokens (`border`, `accent-strong`). A new requirement says every page uses only design tokens for colour, type size and radius. "Failed actions show an error toast" adds that the toast of an action in an open modal dialog is visible and announced (TD-133).
- `markdown-rendering`: new requirement "Table layout" (wrapping, row and header lines, own scroll box, inline code background per surface).
- `e2e-runner`: new requirement "Contrast check of the main pages" (light and dark, 4.5:1, failure names page, theme, element and ratio).

## Impact

- **Code:** `crates/df-web` only: `styles/input.css`, `src/components/` (new modules `dialog`, `tabs`, `task_row`, `request_card`; additions to `badges`, `forms`, `lists`), the page modules that used the copies (`task_pages`, `config_pages`, `chat_pages`, `requests`, `artifacts`, `egress`, `project_webhook`, `project_subscriptions`), the callers of the moved `request_card` (`sse.rs`, `task_pages.rs`), `editor/markdown-editor.ts` (CSS variables by name), the tests that assert class strings, and the snapshots under `src/**/snapshots/`. For the tech debt: `scripts/htmxErrors.ts` (toast region), `components/icons.rs` with the new `src/components/icons/` (and its `compile_data` in `BUILD.bazel`), `assets.rs` (size budget), `components/table.rs` (focus ring) and `task_pages/view.rs` (message box, composer toggle). No route, no database, no configuration key, no protobuf message changes.
- **Tech-debt register:** `docs/tech-debt/TD-47.md`, `TD-126.md`, `TD-129.md`, `TD-133.md` and `TD-136.md` are deleted with their fixes.
- **E2e suite:** `crates/df-e2e` gets the contrast test (`tests/contrast.rs`) and its browser helpers, and a test of an error toast over an open dialog (TD-133). A new pinned npm dependency, `axe-core` (MPL-2.0), goes into `crates/df-e2e/package.json` with a `pnpm-lock.yaml`. `deploy/e2e/e2e-local.sh` and `.github/workflows/e2e.yaml` install it.
- **Docs:** `docs/design-system.md` (mapping table, token and type tables, new components), `docs/design-workflow.md` and skill `penpot` (the token-name exception table goes away). The published docs (`docs/content/`) don't describe the UI's tokens or components. Two pages change: `docs/content/using/tasks.md` (the table layout of rendered Markdown, and that the toast of a failed dialog action shows above the dialog) and `docs/content/using/artifacts.md` (a pointer to the table layout). `docs/demo.md` (contributor docs) names the axe-core install of the e2e run. The backlog row for an automated contrast check isn't needed: this change covers it.
- **Parallel work:** `task-list-tree` has landed (`ef2afad`). The plan builds on its task rows and its `needs_you_dot` (design D4, D9). Every open change that edits `df-web` markup rebases over the token rename. The rename is one mechanical commit, so redoing it is cheap.
- **Domain model:** unchanged. No glossary term and no ADR is added. The token rename is easy to revert, so it isn't an ADR (design D5).
- **Out of scope:**
  - A style-guide route that renders every component: backlog (proposed at archive).
  - htmx error handling, region IDs and inline JS, apart from TD-133: a separate task, backlog (proposed at archive).
  - TD-137 (the e2e runner's hand-kept list of excluded tests): this change only adds the axe-core install to `e2e-local.sh`, and `tests/contrast.rs` runs against the cluster like the other e2e tests, so the list doesn't change.
  - TD-46 (task statuses compared as strings): the fix parses statuses into `df_core::TaskStatus` at the database boundary, not in the UI components; `status_dot` takes a `Tone` and doesn't depend on it.
  - Splitting large files, except where a moved component needs it: backlog (proposed at archive).
  - Arbitrary spacing and size values (`pl-[17px]`, `w-[3px]`, `grid-cols-[76px_…]`): backlog (proposed at archive).
  - Drawing PenPot main components for the new code components (confirmation dialog, tabs, status dot, count pill): backlog (proposed at archive).
  - Arrow-key navigation for the archive's link tabs: backlog (proposed at archive; D3).
  - axe rules other than `color-contrast` (labels, landmarks, ARIA): backlog (proposed at archive).
