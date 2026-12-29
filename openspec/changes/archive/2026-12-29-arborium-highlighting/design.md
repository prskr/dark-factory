# Design

## Context

`crates/df-web/src/markdown.rs` highlights fences, artifacts and tool call content with `syntect` 5.3 (`regex-fancy`). `crates/df-web/src/transcript/diff.rs` highlights both sides of a diff line by line. All of this text is written by agents, so it is untrusted.

The decision for `arborium` is made (Peter Kurfer, 2026-12-27). This design says how.

## Goals / Non-Goals

**Goals:** less memory, a fast opened tool call row, a limit on the time of one text, one highlighter.

**Non-Goals:** a cache, highlighting in the browser, a theme per user (backlog, DF-242).

## Measurements

Sandbox, 2026-12-27, release build, `syntect` 5.3.0, `arborium` 2.18.2. **musl** is a static musl binary; its C code was compiled with the zig compiler of the Bazel toolchain, called by `cargo`.

**Time** (musl, highlighting plus HTML per line, files of this repository):

| File | syntect | arborium |
|---|---|---|
| Rust, 64 kB | 123 ms | 52 ms |
| Markdown, 51 kB | 366 ms | 14 ms |
| JSON, 48 kB | 10.1 ms | 3.2 ms |
| Bash, 32 kB | 26 ms | 5.2 ms |
| Python, 55 kB | 130 ms | 11 ms |
| YAML, 28 kB | 7.0 ms | 2.4 ms |
| SQL, 17 kB | 25 ms | 3.6 ms |
| TypeScript, 14 kB | not highlighted | 3.4 ms |

38 ms of the 52 ms for Rust go into the content of macros, which is parsed again as Rust.

**Memory** (musl, resident memory after all files were highlighted 3 times):

| Languages loaded | 1 thread | 8 threads |
|---|---|---|
| Default preload set (D5) | 7.9 MB | 9.2 MB |
| Default set and SQL | 17.4 MB | 19.3 MB |
| Default set, SQL and Rust | 19.6 MB | 21.5 MB |
| syntect, the same files as the row above | 67.6 MB | 140.6 MB |

All 30 languages loaded, nothing highlighted: 38 MB (measured 2026-12-28). The program itself uses 1.6 MB. With glibc the numbers are higher (default set on 8 threads: 33 MB), because every thread keeps its own heap.

**Loading** (musl): the default set 67 ms and 5.7 MB. Single languages: SQL 46 ms and 9.3 MB, TypeScript 41 ms, Scala 38 ms and 4 MB, Rust 32 ms and 3 MB, C# 30 ms and 5 MB, PHP 24 ms and 1 MB, Ruby 20 ms and 2 MB, the other five of the default set at most 6 ms each.

## Decisions

### D1: A small module on the tree-sitter API

A new module `crates/df-web/src/highlight.rs` holds a table of languages and one function that returns the colored parts of a text. `markdown.rs` and `diff.rs` keep their public functions and call it.

From `arborium` it uses the grammars and queries (`arborium`), the parser (`arborium-tree-sitter`), the mapping from query names to color groups (`arborium-theme`) and the function that makes overlapping parts flat (`arborium-highlight`). The benchmark has this module in about 200 lines, without `unsafe`.

Two details that the benchmark showed:

- **Empty parts must be dropped.** The Markdown query returns parts of length 0. The function of `arborium-highlight` then colors whole paragraphs as punctuation.
- **Injected languages** (CSS and JavaScript in HTML, Rust in Rust macros) are parsed up to 3 levels deep.

*Alternative:* the ready `arborium::Highlighter`. Rejected: it has no time limit, returns no lines, and compiles the same grammar on several threads at the same time (133 MB peak on 8 threads with glibc).

### D2: Build, and five grammars with a memory error

**Plain `cargo`:** each grammar crate compiles its checked-in C files with the `cc` crate. Only a C compiler is needed. The workspace already has C code (`ring`), so the rule in `AGENTS.md`, "Plain `cargo` builds", holds: no generator, no Bazel, no other tool.

**Static musl:** works. The benchmark with all 30 languages builds for `x86_64-unknown-linux-musl` with the zig compiler of the Bazel toolchain, and runs.

**Bazel:** works since task 1.1 (go). The generated `build.rs` of every grammar crate reads its C sources through compile-time `env!("CARGO_MANIFEST_DIR")`, which rules_rust bakes as the compile action's sandbox path — that path is gone when the build script runs, so the build scripts fail under Bazel. The decision (Peter Kurfer, 2026-12-28) is the Bazel-native way: under Bazel the build scripts are off (`gen_build_script = "off"` per crate in `MODULE.bazel`) and one shared `cc_library` (`build/arborium_grammar_cc.build`) compiles `grammar/src/parser.c` and the optional `grammar/scanner.c` with the include paths and flags the `build.rs` sets, linked through `link_deps`; plain `cargo` keeps the build scripts. `arborium-just` does not compile with zig (it needs C assertions; upstream issue 207), so `just` is not in the list.

**Memory errors.** Five scanners of `arborium` 2.18.2 stop the process on small inputs:

| Grammar | Input | Cause | Fix in the original grammar |
|---|---|---|---|
| Markdown | 255 times `> ` or `- ` (510 bytes) | writes outside a buffer of 1024 bytes | `tree-sitter-md` 0.5.4 |
| YAML | 254 times `- ` (508 bytes) | same | open: issue 48, pull requests 47 and 53 |
| Python | about 520 levels of indentation and an open string | same | open: issue 350 |
| Ruby | a heredoc with a name of 256 to 1019 characters | the length is saved in one byte; at 1019 characters also a write outside the buffer | on the main branch, not released (issues 269, 300) |
| PHP | every closed heredoc, for example 4 lines | removes the heredoc several times | `tree-sitter-php` 0.25.2 (`arborium` issue 229) |

`arborium`'s main branch has the same code for all five (checked 2026-12-28). The fix is 1 to 5 lines per scanner. With it, the inputs above render. A fuzzer with the address sanitizer found no further error in any of the 30 grammars, with 30 to 60 seconds for each. That is short: it did not find the Ruby error by itself. So the code that saves the state was also read for all 30 grammars, and only the five above have an error there. Task 1.2 repeats the fuzzer for longer.

**Fuzzer result (task 1.2, 2026-12-28):** each of the 30 grammars fuzzed for 600 s on a dedicated core (aarch64 sandbox, gcc 15.3 `-fsanitize=address`, tree-sitter runtime from `arborium-tree-sitter` 2.18.2; the five patched crates from the pinned repository `455d6c5`, the other 25 from crates.io 2.18.2). Inputs: the crate samples, the D2 inputs and mutated token soup, 4.8 million parses in total (43,000 to 241,000 per grammar). No error in any grammar. 121 inputs in TypeScript and TSX exceeded the 5 s parse timeout of the harness — quadratic nesting (D4), not a memory error.

**Decision:** The errors are reported to `arborium`: PHP is issue 229, the other four are [issue 230](https://github.com/bearcove/arborium/issues/230) (filed by Peter Kurfer on 2026-12-28). Until a release has them, a small GitHub repository that he provides holds the five crates as published on crates.io plus the fix. `[patch.crates-io]` points to a fixed commit of it, and `deny.toml` allows this one Git source. The change does not ship with an unfixed grammar. A fork of `arborium` itself cannot be used: its repository does not contain the generated `Cargo.toml` files and most of the generated `parser.c` files.

What the repository needs:

- Public, so that `cargo`, Bazel, CI and sandboxes can fetch it without credentials.
- One directory per crate with the files from crates.io, the same name and the same version 2.18.2. Otherwise `[patch.crates-io]` does not use it. No Cargo workspace is needed: `cargo` finds a crate in a Git repository by its name.
- The fix of each crate as a commit of its own, after a commit with the unchanged files. So everyone can see what is different.
- The license texts of the five original grammars (all MIT), because the published crates do not contain them.
- A README that says why it exists, links the `arborium` issues, and says that it is deleted after the release with the fixes.
- A default branch without force pushes, because Dark Factory pins a commit.

The implementer cannot push to that repository. So the implementer writes the exact steps and commands for Peter Kurfer (task 1.2).

The benchmark used the patched crates through a path. A Git source with Bazel is tested since task 1.1: crate_universe fetches the pinned commit `455d6c5`, and the five D2 inputs pass under `bazel test` as part of the `df-web` suite.

*Alternatives:* leaving out the five languages (rejected: three are half of the default set, and Peter Kurfer wants PHP and Ruby); copies of the crates in this repository (rejected: about 30 MB, mostly generated C; it is the fallback if Bazel cannot use the Git source); a limit on nesting before the parser (rejected: it would have to know the block rules of each language).

### D3: Languages

| Group | Languages |
|---|---|
| Written by agents in this repository | Rust, Bash, Python, JSON, YAML, TOML, Markdown, TypeScript, TSX, JavaScript, HTML, CSS, SQL, Diff, Dockerfile, Protobuf, Starlark, WIT, XML, Make, INI |
| Common in other projects | Go, Java, C, C++, HCL, C#, PHP, Ruby, Scala |

Peter Kurfer confirmed the list on 2026-12-28 and added C#, PHP, Ruby and Scala.

A fence or an extension finds its language through names and aliases in the table (`rs`, `sh`, `shell`, `zsh`, `yml`, `py`, `ts`, `js`, `md`, `patch`, `bzl`, `Containerfile`, `tf`, `svg`, `cs`, `csharp`, `rb` and so on).

**PHP without `<?php`:** the grammar treats such a text as HTML and colors nothing. Fences and parts of a file in a diff usually leave the tag out. So a PHP text without `<?` is parsed with `<?php ` in front, and the positions are moved back.

**Cost in the binary:** about 38 MB in total. SQL 9.7 MB, C++ 5.4, C# 5.1, Scala 4.1, Ruby 2.1, Rust 2.0, TSX 1.5, TypeScript 1.4, Bash 1.3, PHP 1.0, every other language at most 0.6. Memory is only used by languages that were loaded (D5).

**Measured (task 1.1, 2026-12-28):** the 31 grammar archives of the Bazel build total 37.7 MB, which matches the estimate. The control plane binary grows by 408 bytes at this stage (133,729,896 against 133,729,488 bytes before the dependency), because no production code references the grammars yet; section 2 links them.

**Measured (task 2.4, 2026-12-28):** with the highlighter wired in, the control plane binary of `//deploy:dark_factory` (static musl, opt) is 170,733,904 bytes against the baseline of 133,729,488 bytes before the dependency: a growth of 37,004,416 bytes (37.0 MB), inside the limit of about 45 MB and matching the estimate of about 38 MB.

**Lost, plain text from now on:** ActionScript, AppleScript, ASP, Batch, BibTeX and LaTeX, Clojure, D, Erlang, Graphviz, Groovy, Haskell, Java properties, JSP, Lisp, Lua, MATLAB, OCaml, Objective-C, Pascal, Perl, R, reStructuredText, Tcl and Textile. The repository history has none of them. `arborium` has grammars for many of them, so one can come back with one feature and one table row.

### D4: Time limit for difficult input

Parse time grows with the square of the nesting depth. Slowest of 108 difficult inputs of 64 KiB, without a limit: Markdown `*` 17.2 s, YAML `[` 12.6 s, Scala `{` 12.1 s, Markdown `- ` 7.9 s, Rust `(` 6.8 s.

| Option | Result |
|---|---|
| Smaller size limit | 16 KiB still allows about 1 s (calculated from the square), and real files of 64 kB lose their colors |
| Limit on nesting depth | Counting brackets misses `*` in Markdown and `a<` in C++; each language needs its own rule |
| **Time limit** | tree-sitter calls a progress function while it parses and while it queries. It stops when the time is used up |

**Decision:** the time limit. One rendered text (a Markdown text with all its fences, one file, or both sides of one diff) has **500 ms** for parsing and queries together. A fence or a side that does not finish is shown as plain text, and so is everything after it in the same text. The limit of 64 KiB per fence stays.

The slowest normal file took 52 ms, so there is a factor of about 10 for a busy server. The check is not exact: with a limit of 250 ms the slowest inputs stopped after 469 ms (C++) and 274 ms (all others). Loading a language does not count, because it happens once per process.

`MAX_LINES_HTML_BYTES` (8 MiB) goes away: colored parts are flat, so 64 KiB cannot grow to 300 MB of HTML any more. A unit test keeps this true.

### D5: Preloaded languages

`arborium` compiles the queries of a grammar when it is used first, and keeps them. A language costs memory and time only after that.

- **`web.preloadCodeLanguages`** is a list of language names. A name resolves like a fence tag: an alias or file extension (`py`, `rs`) and any case (`Python`) name the language (confirmed by Peter Kurfer on 2026-12-28). The values schema of the chart lists the canonical names and aliases in lower case only. These languages are loaded at startup, one after the other, before the server accepts requests. Default: `bash`, `python`, `json`, `yaml`, `typescript`, `markdown`.
- **Every other built-in language loads on first use.** The table holds one `LazyLock` per language. If several threads need a language at the same time, one loads it and the others wait, so there is no peak from a parallel start.
- **An unknown name stops the startup** with an error that lists the valid names, as `web.codeTheme` does today. An empty list is valid.
- **Languages stay in memory** until the process ends. The upper limit is all 30 languages, 38 MB, also if an agent uses every one of them.

**SQL is not in the default.** It needs 9.3 MB, more than the six others together (5.7 MB). Without preload, the first SQL text waits 46 ms once per process. Confirmed by Peter Kurfer on 2026-12-28.

**What the option brings:** it saves at most about 46 ms once per language and process. It does not change which languages work.

*Alternative:* load everything at startup, without an option. It costs 38 MB in every installation. Rejected by Peter Kurfer's request for a configurable set.

### D6: Diff lines

The parser gets the whole text of a side, as today, and the result is cut into lines. A part that spans several lines (a block comment) is closed at the end of a line and opened again in the next one. So "a line in the context of its whole text" stays true.

A diff of an edit often holds only a part of a file. tree-sitter continues after errors, but some code stays without color. Share of characters with the same color as in the whole file, for 200 parts per size:

| Part of | 3 lines | 10 lines | 40 lines |
|---|---|---|---|
| Rust | 92 % | 97 % | 99 % |
| TypeScript | 97 % | 97 % | 98 % |
| Python | 96 % | 93 % | 96 % |
| Bash | 98 % | 99 % | 99 % |
| Markdown, TOML, JSON | 100 % | 100 % | 100 % |
| CSS | 79 % | 95 % | 97 % |
| YAML | 99 % | 83 % | 50 % |

The rest mostly has no color; a wrong color is rare (CSS 12 % at 3 lines, Rust 1 %). YAML is the weak case: when a part starts deeper than it continues, the lines after that point stay plain. `syntect` works line by line and has 100 % there. This is accepted: the text is correct and readable, only colors are missing.

`PLAIN_EXTENSIONS` goes away. It keeps Markdown diffs plain only because `syntect` is slow.

### D7: Colors, classes and themes

An own theme is the default. It is called `Dark Factory` and has one set of colors for each color scheme. An operator can choose a built-in theme of `arborium` instead. Peter Kurfer decided this on 2026-12-28: the defaults are accessible, and another choice is the decision of the operator.

The prefix `hl-` stays. The many scope classes of `syntect` become nine:

| Class | Used for | `Dark Factory` light, on `#ffffff` | `Dark Factory` dark, on `#292524` |
|---|---|---|---|
| `hl-keyword` | keywords, tags | `#701a75` | `#f0abfc` |
| `hl-string` | strings, links | `#14532d` | `#86efac` |
| `hl-number` | numbers, constants | `#7c2d12` | `#fdba74` |
| `hl-type` | types, namespaces | `#134e4a` | `#5eead4` |
| `hl-function` | functions, macros, headings | `#1e3a8a` | `#93c5fd` |
| `hl-property` | properties, attributes | `#0c4a6e` | `#bae6fd` |
| `hl-comment` | comments | `#44403c` | `#d6d3d1` |
| `hl-added` | added lines of a `diff` fence | background `--diff-add` | background `--diff-add` |
| `hl-removed` | removed lines of a `diff` fence | background `--diff-del` | background `--diff-del` |

Variables, operators and punctuation get no element. This keeps the HTML small. The heading marker of Markdown (`##`) is punctuation in the `arborium` grammar, so only the heading text has `hl-function`.

The `diff` grammar captures an added line as a string and a removed line as a keyword. For the language `diff` only, the table maps these two to `hl-added` and `hl-removed`.

**A theme is nine CSS variables:** background, text and the seven colors of the table. `styles/input.css` holds the rules of the classes and the values of `Dark Factory`, next to the other tokens. The page and the Markdown editor use the same variables.

**`web.codeTheme.light` and `web.codeTheme.dark` stay**, with new names:

- Valid are `Dark Factory` (the own colors of that scheme) and the 33 themes of `arborium`, by their display name, for example `GitHub Light`, `Solarized Dark` or `Gruvbox Dark`. An unknown name stops the startup with an error that lists the valid names, as today. The names of `syntect` themes are no longer valid.
- **An operator finds the names in the configuration reference** (`crates/df-agent-channel/docs/configuration.md`, published with the docs) and in the chart README. Both list all 34 names, with light and dark themes apart. The user docs link to the reference. The error at startup lists them too, and the values schema of the chart lets an editor suggest them. A test compares the lists with the valid names, so they stay correct when `arborium` adds a theme. The same holds for the names in `web.preloadCodeLanguages`.
- **Light themes:** Alabaster, Ayu Light, Catppuccin Latte, Dayfox, GitHub Light, Gruvbox Light, Light Owl, Lucius Light, Melange Light, Rustdoc Light, Solarized Light. **Dark themes:** Ayu Dark, Catppuccin Frappé, Catppuccin Macchiato, Catppuccin Mocha, Cobalt2, Desert256, Dracula, EF Melissa Dark, Evergarden Fall, GitHub Dark, Gruvbox Dark, Kanagawa Dragon, Melange Dark, Monokai, Nord, One Dark, Rosé Pine Moon, Rustdoc Ayu, Rustdoc Dark, Solarized Dark, Tokyo Night, Zenburn.
- `/assets/code-theme.css` stays, but it only sets the nine variables for a scheme whose theme is not `Dark Factory`. With the defaults there is nothing to set, and the page does not link it.
- Every theme of `arborium` has a background, a text color and all seven colors (checked). Its bold and italic styles are not used.

**Contrast of `Dark Factory`** (calculated): the seven colors have at least 4.7:1 on the code background, on both line tints and on both word tints. For this the word tints of the light theme (`--diff-word-add`, `--diff-word-del`) go from 30 % to 20 %; with 30 %, several colors would be below 4.5:1 on a removed word. The contrast test of the e2e suite checks the result (task 4.4).

`docs/design-system.md` lists tokens `color.code.bg` to `color.code.comment` as designed but not built. PenPot held the old `syntect` values (the light comment colour missed the contrast). On 2026-12-28 they were replaced with the values above, and `number`, `type` and `property` were added (`design-boards.md`).

The Markdown editor uses the same nine classes instead of the pairs of scope classes. A heading has `hl-function`, as now.

**Contrast of the themes of `arborium`** (calculated for the lowest of the seven colors, 4.5:1 is the minimum):

| Theme | Code background | Line of a diff | Changed word in a diff |
|---|---|---|---|
| GitHub Light | 4.55 | 3.48 | 2.49 |
| every other light theme | 3.98 or less | 3.07 or less | 2.22 or less |
| GitHub Dark | 6.15 | 4.38 | 3.08 |
| Desert256 (dark) | 10.15 | 7.84 | 4.89 |
| `Dark Factory`, light | 9.11 | 6.97 | 4.98 |
| `Dark Factory`, dark | 8.41 | 5.74 | 4.71 |

No light theme of `arborium` meets the minimum in a diff. So the contrast requirement holds for `Dark Factory`, and the operator docs say that other themes can miss it. TD-148 is about the default themes and is closed.

*Alternatives:* fixed own colors without an option (not chosen: nobody should be forced into one theme); `GitHub Light` and `GitHub Dark` as default (rejected: diffs miss the minimum contrast).

A theme per user is a follow-up in the backlog (DF-242). The nine variables make it possible without a change of the classes.

### D8: Licenses and supply chain

- `arborium`, `arborium-highlight`, `arborium-theme`: MIT OR Apache-2.0. `arborium-tree-sitter`: MIT. Grammars: MIT, except HCL and INI (Apache-2.0) and WIT (Apache-2.0 WITH LLVM-exception). All are on the allow list of `deny.toml`. This was read from the crate metadata; `cargo deny` itself did not run in the sandbox (task 1.3).
- The grammar crates contain no license text. A list of third-party licenses for a release would need the texts from the original repositories.
- The exception RUSTSEC-2025-0141 (`bincode`) goes away with `syntect`. No other entry names `syntect`.
- All crates come from one project with one release cycle. The version is pinned in `Cargo.lock`.

### D9: Measuring before and after

`syntax.highlight` keeps its attributes; `syntax.name` is now the name from the language table.

| Value | How | Who | When |
|---|---|---|---|
| `highlight.secs` and duration of `transcript.render`, page of the same task | trace in the dev environment | Peter Kurfer | with `lazy-tool-call-content` deployed, before and after this change |
| Load time of one opened row: a large Rust diff, a Markdown output | duration of the `http.request` span of the route `/tasks/{key}/tool-calls/{item}`, second request | Peter Kurfer | same |
| Memory of the control plane | working set of the pod, after opening the same 5 task pages | Peter Kurfer | same |
| Render time and memory in the sandbox | the tables above | done | 2026-12-27 |

The old value of 1.93 s is from before `lazy-tool-call-content`, so it is not the baseline.

**Before (task 1.4, Peter Kurfer, 2026-12-28, dev environment with `lazy-tool-call-content` deployed):** `highlight.secs` 0.0565 s and `transcript.render` 83.6 ms, both from the trace of one task page. Load time of one opened row, the `http.request` span of `/tasks/{key}/tool-calls/{item}` on the server: a Markdown edit tool call about 120 ms (129 ms in the browser console), a Bash call about 25 ms (about 30 ms in the browser console); no large Rust diff was measured. Memory: about 220 MB working set after several task pages, the process live for about 4 h — not the same 5 task pages of the table. Task 6.4 takes the "after" values the same way.

**After (task 6.4, Peter Kurfer, 2026-12-29, dev environment with this change deployed):** `highlight.secs` 0.00706 s for the whole page load (−88 %) and `transcript.render` 25.19 ms (−70 %). Load time of one opened row: a Markdown edit tool call 40 ms in the browser console (129 ms before, −69 %), a Bash call 19 ms in the browser console (30 ms before) and about 10 ms in the trace (25 ms before, −60 %). Memory: 34 MB working set after about 1 h with many task pages opened (about 220 MB before, after about 4 h; the uptimes differ, as before not the same 5 task pages). All expected values are reached. No `arborium` release has the five fixes (2.18.2 is the latest on 2026-12-29): the patch stays, recorded as TD-160.

**Expected:** `highlight.secs` and the load time of the rows below half of the value before, memory at least 50 MB lower. If not, the implementer reports it before the change is archived.

### D10: Two transcript fixes

Found while testing this change; not about highlighting.

- **Command input:** the details of a call with a top-level `command` show the command as a shell line and the JSON without it. With no other field, there is no JSON block.
- **Agent messages with only whitespace:** vibe closes a message with `\n\n` before its tool calls; on `DF-101` 7 of 26 agent messages are `\n\n` (query by Peter Kurfer, 2026-12-29). Such a message has no bubble. While it streams only whitespace it has none either; the bubble appears with the next save of the draft that holds text which is not whitespace (about a second; live deltas to a hidden message are not shown, no text is lost). A page that reconnects gets such a message as a new item. The tool call grouping treats a hidden message as absent, live as after a reload. Accepted (confirmed by Peter Kurfer on 2026-12-29): a hidden message that gets text only after later tool calls arrived appears at the end of the live page, but between two groups after a reload; vibe does not produce this order.

## Risks / Trade-offs

- [C code parses untrusted text in the control plane, which holds secrets. A further memory error could stop the process or be exploited] → The known errors are fixed first (D2), all 30 grammars pass a longer run of the fuzzer with the address sanitizer before the change is built (task 1.2). Peter Kurfer accepted the risk that is left on 2026-12-28.
- [The repository with the fixed crates lives longer than planned] → It holds five small fixes. Task 6.4 removes the patch, or records tech debt.
- [Many slow texts on one page add up, 500 ms each] → Accepted. An agent can do this only to pages of its own task, and today's limit is similar.
- [Highlighting depends on the load of the server: a slow moment can make a large text plain] → Accepted. A reload shows it again.
- [The image grows by about 38 MB] → Accepted. SQL, C++, C# and Scala are 24 MB of it.

## Migration

An installation that sets `web.codeTheme` must remove it or choose a new name: the configuration and the chart reject the old names. No data changes. Going back means deploying the version before.

## Open Questions

None. Decided by Peter Kurfer on 2026-12-28:

- C code for untrusted text, with own fixed copies of the grammar crates until upstream has the fixes (D2): yes. PHP and Ruby joined the list of crates after this decision.
- SQL in the default preload set (D5): no.
- The language list with SQL and C++ (D3): yes, plus C#, PHP, Ruby and Scala.
- Own colors as default, the themes of `arborium` as a choice (D7). A theme per user goes to the backlog (DF-242).
