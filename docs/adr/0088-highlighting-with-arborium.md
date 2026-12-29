# ADR-0088: Highlighting with arborium

- **Status:** Accepted (change `arborium-highlighting`)
- **Date:** 2026-12-28
- **Related:** [ADR-0047](0047-markdown-rendering-syntect-classes-mermaid-sandbox.md), [ADR-0004](0004-server-rendered-ui-maud-htmx-alpine.md), [ADR-0058](0058-hermetic-c-toolchain.md)

## Context

ADR-0047 highlights code on the server with `syntect`. All rendered text is agent-written and untrusted. `syntect` keeps its compiled regexes in memory (seven languages on 8 threads leave a static musl process at 141 MB) and is slow (1.93 s of 2.15 s render time on a task page in the dev environment). `arborium` (tree-sitter) is 2 to 26 times faster on the files of this repository and leaves the process at 9 MB with the default languages. Its grammars are C code, though, and five of them in `arborium` 2.18.2 have memory errors that stop the process on small inputs (about 510 bytes of nested Markdown or YAML, any closed PHP heredoc). The control plane holds secrets, so running C code over untrusted text is a real risk.

## Decision

- **Highlighter:** `arborium` replaces `syntect` completely. A small own module (`crates/df-web/src/highlight.rs`) sits on the tree-sitter API: a table of 30 languages with names and aliases, one `LazyLock` per language, the colored parts of a text with injected languages 3 levels deep, captures mapped through `arborium-theme` to nine CSS classes (`hl-` prefix). `markdown.rs` and `diff.rs` keep their public functions and call it. PHP without `<?php` is parsed with the tag in front and the positions moved back.
- **C code for untrusted text:** accepted (Peter Kurfer, 2026-12-27), with the known errors fixed first. The five broken grammar crates (Markdown, YAML, Python, Ruby, PHP) come only from the pinned repository `github.com/prskr/arborium-fixed-grammars` (`[patch.crates-io]`, one `allow-git` entry in `deny.toml`), which holds the crates as published plus the 1-to-5-line fixes. A fuzzer with the address sanitizer ran 600 s on each of the 30 grammars without an error. The patch and the `allow-git` entry come out when an `arborium` release has the fixes.
- **Bazel-native grammar build:** the generated `build.rs` of every grammar crate reads its C sources through compile-time `env!("CARGO_MANIFEST_DIR")`, which rules_rust bakes as the compile action's sandbox path, gone when the build script runs. So under Bazel the build scripts are off (`gen_build_script = "off"` per crate in `MODULE.bazel`) and one shared `cc_library` (`build/arborium_grammar_cc.build`) compiles `parser.c` and the optional `scanner.c`, linked through `link_deps`; plain `cargo` keeps the build scripts (the `cc` crate, no other tool).
- **Time limit:** one rendered text (a Markdown text with all its fences, one file, both sides of one diff) has 500 ms for parsing and queries together. tree-sitter's progress callback stops parse and queries when the budget is used up; what does not finish stays plain text, and so does everything after it in the same text. Loading a language does not count. The 64 KiB limit per fence stays.
- **Preload:** every language loads on first use, once per process; `web.preloadCodeLanguages` loads a configurable set at startup (default `bash`, `python`, `json`, `yaml`, `typescript`, `markdown`). An unknown name stops the startup with an error that lists the valid names.
- **Themes:** the own theme `Dark Factory` is the default, one set of nine CSS variables per color scheme, and meets the minimum contrast on the tinted lines and words of a diff too. `web.codeTheme.light` and `web.codeTheme.dark` accept `Dark Factory` or one of the 33 bundled `arborium` themes by display name; the `syntect` names are rejected at startup. `/assets/code-theme.css` is generated only for a scheme whose theme is not `Dark Factory`; with the defaults the page links nothing. Two capture details of the grammars are accepted as they are: the Markdown heading marker is punctuation and stays in the text colour (only the heading text gets `hl-function`), and for the language `diff` only the grammar's string capture maps to `hl-added` and its keyword capture to `hl-removed`.
- **Diffs:** the parser gets the whole text of a side and the result is cut into lines, so a line keeps the context of its whole text; both sides of one diff share one time budget. A diff that holds only a part of a file can lose colours (accepted: the text stays correct and readable). Markdown diffs are highlighted like any other language.

## Consequences

- The control plane parses untrusted text with C code; a further memory error could stop the process or be exploited. Mitigated by the fixes and the fuzz run; the remaining risk is accepted.
- The control plane binary grows by 37.0 MB (measured, against a limit of about 45 MB).
- Highlighting is faster and uses far less memory; an operator can preload the languages of their domain.
- Installations that set `web.codeTheme` must choose a new name: the old ones are rejected (breaking).
- The patch repository lives until an `arborium` release has the five fixes; then the patch comes out, or the wait is recorded as tech debt.

## Alternatives considered

- **`syntect` stays:** the memory and time goals are not reachable with it.
- **The ready `arborium::Highlighter`:** no time limit, returns no lines, and compiles the same grammar on several threads at the same time (133 MB peak on 8 threads with glibc).
- **Leaving out the five broken languages:** three of them are half of the default preload set.
- **Copies of the five crates in this repository:** about 30 MB, mostly generated C; the fallback if Bazel cannot use the Git source.
- **A fork of `arborium` itself:** its repository does not contain the generated `Cargo.toml` files and most of the generated `parser.c` files.
- **A smaller size limit or a nesting-depth limit instead of the time limit:** 16 KiB still allows about 1 s and real files of 64 kB lose their colours; counting brackets misses `*` in Markdown and `a<` in C++, each language would need its own rule.
- **`GitHub Light`/`GitHub Dark` as the default theme:** no light `arborium` theme meets the minimum contrast in a diff.
- **Client-side highlighting:** contradicts the server-rendered approach of ADR-0004 (already rejected in ADR-0047).
