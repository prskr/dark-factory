# Tasks

Write each test first and watch it fail (TDD). Quoted names are scenarios of this change's specs. E2e tests follow skill `e2e`; state in the report which tests could not run without a container socket. The tasks assume that `lazy-tool-call-content` is merged.

## 1. Go or no-go

Nothing else starts before 1.1 to 1.3 pass. If one fails, stop and ask Peter Kurfer with the evidence.

- [x] 1.1 Bazel build: add the dependencies of design D1 with the 30 features of D3 and the patch of 1.2 to the workspace, use one grammar in a `df-web` test, and build the control plane image as static musl. Verify in CI or on a developer machine: `bazel --bazelrc=.bazelrc.agents build //...` passes, the binary is static, and its size grew by no more than about 45 MB. Write the size into `design.md` (D3).
- [x] 1.2 Memory errors (design D2). First write an artifact with instructions for Peter Kurfer, who provides the GitHub repository: the settings and the content from the list in D2, as numbered steps with commands that can be copied (download the five crates from crates.io, commit them, apply each fix, add the licenses and the README, push), the five patches, and a command that checks the result. Try the steps in an empty local repository first. Ask Peter Kurfer for the address of the repository and the commit. Then pin the commit in `[patch.crates-io]` and `allow-git` of `deny.toml`, and add a test in `df-web` for each input of the table. If Bazel cannot use the Git source, use copies in this repository. Run a fuzzer with the address sanitizer for at least 10 minutes on each of the 30 grammars. Verify: no error; write the run times into D2.
- [x] 1.3 `cargo deny check` with the new dependencies, and a plain `cargo build -p df-web` without `.bazel_env`. Verify: both pass without a new license or advisory entry.
- [x] 1.4 Ask Peter Kurfer for the "before" values of design D9 in the dev environment and write them into D9. Run `cargo xtask tech-debt for --change openspec/changes/arborium-highlighting` and compare it with `proposal.md`.

## 2. Highlighter

- [x] 2.1 Unit tests, then the language table in `crates/df-web/src/highlight.rs` (design D3, D5): "Extension as language", "TypeScript and TOML", "Unknown language", "PHP without the opening tag"; every language of the table loads, and its name and aliases are unique. One `LazyLock` per language; "First use on several pages at once" with threads.
- [x] 2.2 Unit tests, then the colored parts of a text (design D1, D7): the classes for Rust, JSON, Bash and Markdown samples, no part of length 0, CSS inside HTML, escaping ("Markup inside code"), and an upper limit for the HTML of 64 KiB of `[`.
- [x] 2.3 Unit tests, then the time limit (design D4) with a clock or a limit that the test sets: "Deeply nested code", "Nesting that brackets do not show", "Several difficult fences". Also "Deep nesting in a short text" and "PHP heredoc". Every scenario checks that the whole text is still there.
- [x] 2.4 Rewire `render`, `highlight_by_extension` and `highlight_lines` in `crates/df-web/src/markdown.rs` to call the new module (design D1: the public functions, their wrappers and their call sites stay) and remove `syntect` from the code, both `Cargo.toml` files, `Cargo.lock` and `MODULE.bazel.lock`, and the `bincode` entry from `deny.toml`. `syntax.highlight` keeps its attributes. Verify: `grep -rn syntect crates Cargo.toml deny.toml` finds nothing, `cargo nextest run -p df-web` passes.

## 3. Diffs

- [x] 3.1 Unit tests in `crates/df-web/src/transcript/diff.rs`, then the change (design D6): "Line inside a block comment", "Part of a file", "Markdown file" (remove `PLAIN_EXTENSIONS`), "Unknown extension", emphasised words inside a colored part, and one time limit for both sides.

## 4. Colors

- [x] 4.1 PenPot already holds the values of design D7 in the tokens `color.code.*` (`design-boards.md`). The nine variables with the values of `Dark Factory`, the nine classes and the new light word tints in `crates/df-web/styles/input.css`.
- [x] 4.2 Unit tests, then `CodeTheme` on the themes of `arborium` (`crates/df-web/src/markdown.rs`, `layout.rs`, the defaults in `crates/df-core/src/config.rs`; design D7): "Operator picks Solarized", "Typo in a theme name", an old `syntect` name is rejected, every theme sets all nine variables, "Only one theme configured", no stylesheet and no link with the defaults. Then the names in `values.yaml`, `values.schema.json` and the Helm tests: the scenarios of "Code theme values". List all names in the configuration reference (`crates/df-agent-channel/docs/configuration.md`) and the chart README ("Operator looks for a theme"). A test compares the names in the schema and in both documents with the valid names.
- [x] 4.3 The nine classes in `crates/df-web/editor/markdown-editor.ts` and the checks in `crates/df-e2e/tests/markdown_editor.rs`: "Heading in the code theme", "Fence in the code theme", "Color scheme changes".
- [x] 4.4 Contrast e2e tests in `crates/df-e2e/tests/contrast.rs`: "Readable in both themes" with a `.rs` diff that has a keyword, a string, a comment and an emphasised word, and "Default themes" with a fence. Delete `docs/tech-debt/TD-148*`.

## 5. Preload option

- [x] 5.1 Config tests, then `web.preloadCodeLanguages` in `crates/df-core/src/config.rs` and the loading at startup (design D5): "Default languages", "Language of the operator's domain", "Typo in a language name", empty list.
- [x] 5.2 Helm tests in `deploy/helm/dark-factory/tests/instance_config_test.yaml`, then `values.yaml`, `values.schema.json`, `templates/configmap.yaml` and the chart README: the scenarios of `helm-deployment`. List the names in the configuration reference and the chart README. A test compares the names in the schema and in both documents with the language table.

## 6. Docs and integration checks

- [x] 6.1 New ADR "Highlighting with arborium" (C code for untrusted text, patched grammars, time limit, own default theme, preload). ADR-0088 was the next free number in the file names of all `origin` branches on 2026-12-27; check all branches again. Mark the replaced parts in ADR-0047 and ADR-0004, and update `docs/adr/README.md`.
- [x] 6.2 Docs: `docs/content/using/tasks.md` (languages, time limit, a link to the theme names in the configuration reference, and that only the default theme is checked for contrast), `docs/content/using/setup.md` (editor colors), `docs/content/observability/telemetry.md` (`syntax.name`), the configuration reference, `docs/design-system.md`, `docs/architecture.md`, `design/tech-stack.md`, `crates/df-web/README.md`.
- [x] 6.3 `cargo clippy --all-targets --all-features -- -D warnings`, `cargo machete`, `cargo deny check`, `cargo nextest run -p df-web -p df-core`, Helm tests, `just e2e-local` or the e2e workflow, `openspec validate arborium-highlighting --strict --no-interactive`.
- [x] 6.4 Ask Peter Kurfer for the "after" values of design D9 with the change deployed, and write them into D9. Verify: the expected values are reached; if not, report it before archiving. If an `arborium` release has the five fixes, remove the patch and the `allow-git` entry; if not, record tech debt.

## 7. Tech debt along the way

Small entries in the crates this change touches. Each task deletes its file in `docs/tech-debt/` and keeps the behaviour unless it says otherwise.

- [x] 7.1 TD-98: a test that the truncated host and the namespace/service cell of an egress rule (`crates/df-web/src/egress/allowlist/rows.rs`) carry the full target as `title`, then the `title` attributes. Delete `docs/tech-debt/TD-98.md`.
- [x] 7.2 TD-134: unit tests, then one shared helper for the size and duration labels that owns the `f64` cast and its single `expect` (`crates/df-web/src/components/`), used by `bytes_label` and `duration_label` (`src/egress/log/rows.rs`) and `size_label` (`src/artifacts/view.rs`). The labels stay as they are, `1.5 KB` and `1.25 MB` included. Delete `docs/tech-debt/TD-134.md`.
- [x] 7.3 TD-128: round-trip tests, then one type for the "Applies to" value (instance, project key, `task:<KEY>`) with parse and format, used by the four sites in `crates/df-web/src/egress/allowlist/dialogs.rs` (the option values, the prefill of the edit dialog, the "Task <KEY>" label, `resolve_scope`). `Origin` produces the `project:<KEY>` value of `return`, also for `hx-vals` in `src/egress/project_tab.rs`. The tests in `src/egress/tests/edit.rs` pass unchanged. Delete `docs/tech-debt/TD-128.md`.
- [x] 7.4 TD-131: two tests in `crates/df-web/src/config_pages/tests/signing_key.rs` for `POST /personas/{id}/verify-key`: an unknown persona id gets 404, with nothing signed and no `persona.signing_key.forge_verify` audit entry; a persona with a stored key whose Secret is missing gets 422 with the reason in the dialog. If either fails, fix the code (TDD). Delete `docs/tech-debt/TD-131.md`.
- [x] 7.5 TD-20: the chart README (row `tls.ca.existingIssuer.name`, and the paragraph on `tls.ca.create: false`) and the comment in `values.yaml` say that the existing issuer must be a CA issuer that fills `ca.crt`, or the control plane does not start. Delete `docs/tech-debt/TD-20.md`.

## 8. Transcript fixes

Found while testing this change; not about highlighting (design D10).

- [x] 8.1 Tests for the scenarios "Shell command input" and "Command only" (`crates/df-web/src/transcript/tests/tool_output.rs`), then `json_parts` in `src/transcript/tool.rs` leaves `command` out of the JSON and shows no JSON block when no other field is left.
- [x] 8.2 Tests for the scenarios "Blank message between tool calls" (after a reload) and "Blank message live" (e2e, or a stream test if it shows the same), then agent messages whose text is only whitespace are not shown, also while they stream only whitespace, and do not split a tool call group (`src/transcript/mod.rs`, the grouping and the live update).
- [x] 8.3 Docs: `docs/content/using/tasks.md`, where it describes the tool details or the message bubbles.

## Workflow follow-up

- At archive (skill `backlog`): propose to rewrite DF-76 (`.tmTheme` files of the operator) for the TOML format of `arborium` and DF-77 (inverted agent bubble) for the new variables. DF-242 (a theme per user) stays open; update its reference to the archived change.
