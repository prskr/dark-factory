# Proposal

## Why

Syntax highlighting is slow and keeps much memory. On a task page in the dev environment it took 1.93 s of 2.15 s render time. `syntect` keeps its compiled regexes: in a static musl build, seven languages on 8 threads leave the process at 141 MB.

Peter Kurfer decided on 2026-12-27 to replace `syntect` with `arborium` (tree-sitter). In the same test, `arborium` leaves the process at 9 MB with the default languages of this change and at 21 MB with all languages of the test. It is 2 to 26 times faster on files of this repository (design, "Measurements").

This change builds on `lazy-tool-call-content`. That change makes the page small. This one makes the content of an opened row, an artifact and a long message fast.

## What Changes

- **`arborium` highlights all code on the server.** `syntect` is removed completely.
- **30 languages are built in.** New: TypeScript, TSX, TOML, Dockerfile, Protobuf, Starlark, HCL, INI and WIT. C#, PHP, Ruby and Scala stay. Languages that agents rarely write here become plain text, for example Lua, Perl, Haskell and LaTeX (design D3 has the list).
- **New option `web.preloadCodeLanguages`:** the languages that are loaded at startup. Default: `bash`, `python`, `json`, `yaml`, `typescript`, `markdown`. Every other built-in language loads when it is used first, once per process.
- **BREAKING: `web.codeTheme.light` and `web.codeTheme.dark` have new names.** Valid are the own theme `Dark Factory` and the 33 built-in themes of `arborium`, for example `GitHub Light` or `Gruvbox Dark`. The names of `syntect` themes are rejected.
- **The default is new:** `Dark Factory`, with one set of colors for light and one for dark. It meets the minimum contrast, on the tinted lines of a diff too. This closes the tech debt TD-148. Another theme is the decision of the operator and can miss the contrast.
- **Highlighting has a time limit.** One text can use 500 ms. What is not highlighted by then is shown as plain text. Without the limit, 64 KiB of `*` in a Markdown fence keep a thread busy for 17 s.
- **Diffs of Markdown files are highlighted.** They are plain today because `syntect` is too slow for them.
- **Two transcript fixes, found while testing this change (not about highlighting):** the input of a tool call with a `command` no longer repeats the command in its JSON, and an agent message with only whitespace (vibe closes a message with `\n\n` before its tool calls) is not shown and does not split a tool call group.
- **Five `arborium` grammars get a fix before use:** Markdown, YAML, Python, PHP and Ruby. In `arborium` 2.18.2 they have memory errors. About 510 bytes of nested Markdown or YAML, or any closed PHP heredoc, stop the process (design D2).

Known disadvantages:

- The control plane parses untrusted text with C code. `syntect` is Rust only (design, "Risks").
- The binary grows by about 38 MB. SQL is 9.7 MB of it, C++ 5.4 MB, C# 5.1 MB, Scala 4.1 MB.
- In a diff that holds only a part of a file, some code loses its color (design D6).
- Bold text and inline code in highlighted Markdown source have no color of their own: `arborium` has no grammar for them.

## Out of Scope

- **A highlight cache and highlighting in the browser:** not needed to reach the goal. Rejected.
- **A theme that a user chooses only for themselves:** backlog, DF-242.
- **Theme files of the operator:** stays in the backlog (DF-76). `.tmTheme` is the format of `syntect`; `arborium` has a TOML format.
- **Code themes that follow the inverted agent bubble:** stays in the backlog (DF-77).
- **An option that removes built-in languages, or adds new ones at runtime:** grammars are compiled in. A new language is one Cargo feature and one table row. Rejected.
- **The editor in the browser** keeps CodeMirror. Only its class names change.
- **Tech debt in the same directories that is not about highlighting** stays open. The paths `crates/df-web`, `deploy/helm/dark-factory` and `MODULE.bazel` match these entries, but each one needs work of its own:
  - TD-27 (container-backed tests cannot run on remote workers or in agent sandboxes): the change only adds crate annotations for the grammar crates to `MODULE.bazel`; remote execution and the `no-remote-exec` tag stay untouched. The fix (a container runtime in the executor image) is a project of its own.
  - TD-115 (a failed webhook delivery is lost): needs a periodic reconcile with the forge.
  - TD-120 (live rows of the traffic page stopped once): the cause is unknown; it needs repeated e2e runs on fresh clusters.
  - TD-122 (no browser test for the live Artifacts tab): new e2e timing in the delegation flow.
  - TD-127 (`*.blob.core.windows.net` in `extraHosts`): changes the egress policy matching, which needs its own security review.
  - TD-132 (`selected(row, event)` twice): belongs with merging the duplicated sheet handling of `workspace.ts` and `chatLayout.ts`.
  - TD-145 (overlapping row actions leave a list stale): the fix touches every config list and needs a browser check.
  - TD-155 (no browser test for the delete and Keep dialogs): a new e2e scenario.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `markdown-rendering`: new requirements for the supported and the preloaded languages, loading on first use, the time limit, and that no text can stop the process; "Code highlighting by fence language" also accepts aliases; "Code themes per color scheme" and "Code theme configuration" get the new themes and the contrast of the defaults.
- `task-ui`: a new requirement for a diff that holds a part of a file; "Syntax highlighting in diffs" covers Markdown and requires the minimum contrast for the default theme; a new requirement "Agent messages without text"; "Readable tool input and output" leaves `command` out of the JSON.
- `markdown-editor`: "Editor colors" uses the new default theme in its scenarios.
- `helm-deployment`: a new requirement "Preloaded code language values"; "Code theme values" gets the new names.

## Impact

- **Code:** `crates/df-web` (`src/markdown.rs`, a new module `src/highlight.rs`, `src/transcript/diff.rs`, `src/transcript/tool.rs`, `src/transcript/mod.rs`, `src/assets.rs`, `src/layout.rs`, `styles/input.css`, `editor/markdown-editor.ts`), `crates/df-core/src/config.rs`, `deploy/helm/dark-factory`, `crates/df-e2e/tests/contrast.rs`, `crates/df-e2e/tests/markdown_editor.rs`.
- **Dependencies:** `arborium` with 30 language features, `arborium-highlight`, `arborium-theme` and `arborium-tree-sitter` come in; `syntect` goes, and with it the `bincode` exception RUSTSEC-2025-0141 in `deny.toml`. `deny.toml` gets one entry in `allow-git` until an `arborium` release has the fixes.
- **Build:** a plain `cargo build` needs a C compiler for the grammars, and nothing else.
- **ADR:** a new ADR replaces the parts of ADR-0047 about `syntect` and themes.
- **Docs:** `docs/content/using/tasks.md`, `docs/content/using/setup.md`, `docs/content/observability/telemetry.md`, the configuration reference, `docs/design-system.md`, `docs/architecture.md`, `design/tech-stack.md`, `crates/df-web/README.md`, the chart README.
- **Domain model:** glossary unchanged.
- **Tech debt:** TD-148 is closed by this change (task 4.4). Five small entries in the same crates are fixed along the way (section 7): TD-20, TD-98, TD-128, TD-131 and TD-134. The others under "Out of Scope" stay open. TD-160 is new (task 6.4): the five patched grammar crates stay until an `arborium` release has the fixes.
