//! Highlighting of untrusted text with the tree-sitter grammars of `arborium` (design D1 to D5
//! of the change `arborium-highlighting`).
//!
//! The language table (D3) holds one [`LazyLock`] per language (D5): a language is loaded on
//! first use, once per process, and threads that need it at the same time wait for the one that
//! loads it, so a parallel first use cannot compile the same grammar twice. A fence tag or a
//! file extension finds its language by name or alias, case insensitive; an unknown name gives
//! no highlighting. PHP text without an opening `<?php` tag is parsed with the tag in front
//! (D3).
//!
//! [`parts`] returns the colored parts of a text (D1): flat byte ranges with one of the nine
//! classes of D7, from the grammars and queries of `arborium`, the parser of
//! `arborium-tree-sitter`, the capture mapping of `arborium-theme` and the flattening of
//! `arborium-highlight`. Injected languages (CSS and JavaScript in HTML, Rust in Rust macros)
//! are parsed up to 3 levels deep. [`to_html`] renders the parts; the text is always escaped.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use arborium::tree_sitter::{
    Language, Node, ParseOptions, ParseState, Parser, Point, Query, QueryCursor,
    QueryCursorOptions, QueryCursorState, QueryMatch, StreamingIterator,
};
use arborium_highlight::{Injection, Span, html_escape, spans_to_flat_tokens};
use arborium_theme::{ThemeSlot, capture_to_slot};

/// Fenced blocks and files above this size are shown as plain text (D4).
pub const MAX_HIGHLIGHT_BYTES: usize = 64 * 1024;

/// How deep injected languages are parsed (D1: CSS and JavaScript in HTML, Rust in Rust macros).
const MAX_INJECTION_DEPTH: u32 = 3;

/// The time one text may use for highlighting (D4): parsing and queries together. Loading a
/// language does not count (D5: it happens once per process).
pub const TIME_LIMIT: Duration = Duration::from_millis(500);

/// The time budget of one text (D4): a Markdown text with all its fences, one file, or both
/// sides of one diff. Parsing and queries draw it down; loading a language does not. When it is
/// used up, the text — and everything after it in the same text — is shown as plain text. The
/// consumed time is an atomic, so a budget can sit in the comrak adapter, which must be `Sync`.
pub struct Budget {
    limit: Duration,
    consumed_nanos: AtomicU64,
}

impl Budget {
    /// A budget of `limit`; a test sets a small limit to exercise the stop.
    pub fn new(limit: Duration) -> Self {
        Self {
            limit,
            consumed_nanos: AtomicU64::new(0),
        }
    }

    /// The time drawn down so far.
    fn consumed(&self) -> Duration {
        Duration::from_nanos(self.consumed_nanos.load(Ordering::Relaxed))
    }

    /// Whether the budget is used up; the caller shows the rest of the text as plain text.
    pub fn exhausted(&self) -> bool {
        self.consumed() >= self.limit
    }

    /// Whether a call that started at `started` may continue.
    fn may_continue(&self, started: Instant) -> bool {
        self.consumed() + started.elapsed() < self.limit
    }

    /// Adds the time of a call that started at `started` to the budget.
    fn consume(&self, started: Instant) {
        let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.consumed_nanos.fetch_add(nanos, Ordering::Relaxed);
    }

    /// The progress callback that stops a parse or a query when the budget is used up (D4):
    /// `Continue` while a call that started at `started` may continue, `Break` once it may not,
    /// setting `cancelled` so the caller discards the partial result.
    fn progress<'a, S>(
        &'a self,
        started: Instant,
        cancelled: &'a Cell<bool>,
    ) -> impl FnMut(&S) -> ControlFlow<()> + 'a {
        move |_| {
            if self.may_continue(started) {
                ControlFlow::Continue(())
            } else {
                cancelled.set(true);
                ControlFlow::Break(())
            }
        }
    }
}

impl Default for Budget {
    fn default() -> Self {
        Self::new(TIME_LIMIT)
    }
}

/// The compiled grammar of one language: the tree-sitter language and its queries. Loading
/// compiles the queries, which is the expensive part; parsing reuses them.
struct Grammar {
    language: Language,
    highlights: Query,
    injections: Option<Query>,
    /// The capture indices of `injection.content` and `injection.language` in the injections
    /// query, like `CompiledGrammar` of `arborium-highlight` precomputes them.
    injection_content: Option<u32>,
    injection_language: Option<u32>,
}

impl Grammar {
    /// Compiles the queries of the pinned grammar crate. `None` when a query does not compile:
    /// the language is then treated as unknown and its text stays plain.
    fn load(language: Language, highlights: &str, injections: &str) -> Option<Self> {
        let highlights = Query::new(&language, highlights).ok()?;
        let injections = if injections.is_empty() {
            None
        } else {
            Some(Query::new(&language, injections).ok()?)
        };
        let (injection_content, injection_language) =
            injections.as_ref().map_or((None, None), |query| {
                let mut content = None;
                let mut language = None;
                for (index, name) in query.capture_names().iter().enumerate() {
                    match *name {
                        "injection.content" => content = u32::try_from(index).ok(),
                        "injection.language" => language = u32::try_from(index).ok(),
                        _ => {}
                    }
                }
                (content, language)
            });
        Some(Self {
            language,
            highlights,
            injections,
            injection_content,
            injection_language,
        })
    }
}

/// One row of the language table (D3): the canonical name, the aliases a fence tag or file
/// extension can use, and the grammar, loaded on first use.
struct LanguageEntry {
    name: &'static str,
    aliases: &'static [&'static str],
    grammar: &'static LazyLock<Option<Grammar>>,
}

impl LanguageEntry {
    /// The opening tag a text of this language is parsed with when the text does not contain
    /// one (D3: PHP without `<?php`); the positions are moved back after parsing. `None` for
    /// every other language.
    fn opening_tag(&self) -> Option<&'static str> {
        (self.name == "php").then_some("<?php ")
    }

    /// The class of D7 for a theme slot in this language. The `diff` grammar captures an added
    /// line as a string and a removed line as a keyword; for `diff` only, the table maps these
    /// two to `hl-added` and `hl-removed` (D7).
    fn class_for(&self, slot: ThemeSlot) -> Option<&'static Class> {
        let name = match (self.name, slot) {
            ("diff", ThemeSlot::String) => "hl-added",
            ("diff", ThemeSlot::Keyword) => "hl-removed",
            _ => return class_for_slot(slot),
        };
        CLASSES.iter().find(|class| class.name == name)
    }
}

/// Defines one `LazyLock` per language and the table that finds them (D5).
macro_rules! languages {
    ($( $name:literal => $module:ident, $static:ident [ $( $alias:literal ),* ] );* $(;)? ) => {
        $(
            static $static: LazyLock<Option<Grammar>> = LazyLock::new(|| {
                // Three crates hold their highlights query in a `LazyLock<String>` instead of a
                // `&str` const; the borrow coerces both to `&str`.
                Grammar::load(
                    arborium::$module::language().into(),
                    &arborium::$module::HIGHLIGHTS_QUERY,
                    &arborium::$module::INJECTIONS_QUERY,
                )
            });
        )*

        /// All supported languages (D3). A `static`, so that every lookup returns the same
        /// entries (a `const` would be inlined at each use site).
        static LANGUAGES: &[LanguageEntry] = &[
            $(
                LanguageEntry {
                    name: $name,
                    aliases: &[$($alias),*],
                    grammar: &$static,
                },
            )*
        ];
    };
}

languages! {
    "bash" => lang_bash, BASH [ "sh", "shell", "zsh" ];
    "c" => lang_c, C [ "h" ];
    "c-sharp" => lang_c_sharp, C_SHARP [ "cs", "csharp" ];
    "cpp" => lang_cpp, CPP [ "c++", "cxx", "hpp" ];
    "css" => lang_css, CSS [];
    "diff" => lang_diff, DIFF [ "patch" ];
    "dockerfile" => lang_dockerfile, DOCKERFILE [ "docker", "containerfile" ];
    "go" => lang_go, GO [ "golang" ];
    "hcl" => lang_hcl, HCL [ "terraform", "tf" ];
    "html" => lang_html, HTML [ "htm" ];
    "ini" => lang_ini, INI [ "cfg", "conf" ];
    "java" => lang_java, JAVA [];
    "javascript" => lang_javascript, JAVASCRIPT [ "js", "jsx", "cjs", "mjs" ];
    "json" => lang_json, JSON [ "jsonc" ];
    "make" => lang_make, MAKE [];
    "markdown" => lang_markdown, MARKDOWN [ "md", "mdx" ];
    "php" => lang_php, PHP [];
    "proto" => lang_proto, PROTO [ "protobuf" ];
    "python" => lang_python, PYTHON [ "py", "py3", "python3" ];
    "ruby" => lang_ruby, RUBY [ "rb" ];
    "rust" => lang_rust, RUST [ "rs" ];
    "scala" => lang_scala, SCALA [];
    "sql" => lang_sql, SQL [ "mysql", "postgres", "postgresql", "sqlite" ];
    "starlark" => lang_starlark, STARLARK [ "bazel", "bzl" ];
    "toml" => lang_toml, TOML [];
    "tsx" => lang_tsx, TSX [];
    "typescript" => lang_typescript, TYPESCRIPT [ "ts", "cts", "mts" ];
    "wit" => lang_wit, WIT [ "wasm-interface" ];
    "xml" => lang_xml, XML [ "svg", "xsl", "xslt" ];
    "yaml" => lang_yaml, YAML [ "yml" ];
}

/// The table entry that `token` names (a name, an alias or a file extension), case insensitive.
/// `None` for an unknown name: its text is shown as plain text, without an error.
fn find(token: &str) -> Option<&'static LanguageEntry> {
    LANGUAGES.iter().find(|entry| {
        entry.name.eq_ignore_ascii_case(token)
            || entry
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(token))
    })
}

/// A name of `web.preloadCodeLanguages` that is not a language of the table (D5).
#[derive(Debug, thiserror::Error)]
pub enum PreloadError {
    #[error("unknown code language {name:?} in web.preloadCodeLanguages; valid languages: {valid}")]
    Unknown { name: String, valid: String },
}

/// Every name `web.preloadCodeLanguages` accepts: the canonical names of the language table and
/// their aliases (D3), sorted, in lower case (the lookup ignores case, so any case is valid
/// too). They go into the error of an unknown name and into the list a test compares with the
/// values schema; the documents list the canonical names only.
pub fn language_names() -> Vec<&'static str> {
    let mut names: Vec<&str> = LANGUAGES
        .iter()
        .flat_map(|entry| std::iter::once(entry.name).chain(entry.aliases.iter().copied()))
        .collect();
    names.sort_unstable();
    names
}

/// The canonical names of the languages whose grammar is loaded in this process (D5), sorted:
/// preloaded at startup or loaded on first use. For the test binaries that observe loading
/// (under `tests/` of this crate): loaded state is per process, so the observation must not
/// share a process with the unit tests of this module, which load most of the table. Not for
/// production code.
#[doc(hidden)]
pub fn loaded_languages() -> Vec<&'static str> {
    let mut names: Vec<&str> = LANGUAGES
        .iter()
        .filter(|entry| LazyLock::get(entry.grammar).is_some())
        .map(|entry| entry.name)
        .collect();
    names.sort_unstable();
    names
}

/// Loads the languages `names` name now, at startup, before the server accepts requests (D5):
/// a name resolves like a fence tag — the canonical name, an alias or a file extension, in any
/// case; an unknown name is an error that names the option and lists the valid names. An empty
/// list loads nothing. A language not named here loads on first use, as always, so the option
/// does not change which languages are highlighted.
pub fn preload(names: &[String]) -> Result<(), PreloadError> {
    for name in names {
        let entry = find(name).ok_or_else(|| PreloadError::Unknown {
            name: name.clone(),
            valid: language_names().join(", "),
        })?;
        // Force the `LazyLock`: the grammar and its queries compile now, not on first use.
        let _loaded = LazyLock::force(entry.grammar);
    }
    Ok(())
}

/// One class of D7: its name, the canonical capture a span is rewritten to before flattening,
/// and the tag `spans_to_flat_tokens` returns for that capture. The flattening of
/// `arborium-highlight` works in arborium's tag space, so a span is rewritten to the canonical
/// capture of its class first; the tag that comes back names the class again.
pub(crate) struct Class {
    pub(crate) name: &'static str,
    capture: &'static str,
    tag: &'static str,
    /// The theme slot whose color the class takes in a theme of `arborium` (the code theme
    /// stylesheet, `markdown::theme_css`).
    pub(crate) slot: ThemeSlot,
}

/// The nine classes of D7.
pub(crate) const CLASSES: &[Class] = &[
    Class {
        name: "hl-keyword",
        capture: "keyword",
        tag: "k",
        slot: ThemeSlot::Keyword,
    },
    Class {
        name: "hl-string",
        capture: "string",
        tag: "s",
        slot: ThemeSlot::String,
    },
    Class {
        name: "hl-number",
        capture: "number",
        tag: "n",
        slot: ThemeSlot::Number,
    },
    Class {
        name: "hl-type",
        capture: "type",
        tag: "t",
        slot: ThemeSlot::Type,
    },
    Class {
        name: "hl-function",
        capture: "function",
        tag: "f",
        slot: ThemeSlot::Function,
    },
    Class {
        name: "hl-property",
        capture: "property",
        tag: "pr",
        slot: ThemeSlot::Property,
    },
    Class {
        name: "hl-comment",
        capture: "comment",
        tag: "c",
        slot: ThemeSlot::Comment,
    },
    Class {
        name: "hl-added",
        capture: "diff.addition",
        tag: "da",
        slot: ThemeSlot::DiffAdd,
    },
    Class {
        name: "hl-removed",
        capture: "diff.deletion",
        tag: "dd",
        slot: ThemeSlot::DiffDelete,
    },
];

/// The class of D7 for a theme slot; the mapping from query names to color groups comes from
/// `arborium-theme` (`capture_to_slot`). `None` for the slots that get no element (D7:
/// variables, operators and punctuation get none, to keep the HTML small).
fn class_for_slot(slot: ThemeSlot) -> Option<&'static Class> {
    let name = match slot {
        ThemeSlot::Keyword | ThemeSlot::Tag => "hl-keyword",
        ThemeSlot::String | ThemeSlot::Link => "hl-string",
        ThemeSlot::Number | ThemeSlot::Constant => "hl-number",
        ThemeSlot::Type | ThemeSlot::Namespace => "hl-type",
        ThemeSlot::Function | ThemeSlot::Macro | ThemeSlot::Title => "hl-function",
        ThemeSlot::Property | ThemeSlot::Attribute => "hl-property",
        ThemeSlot::Comment => "hl-comment",
        ThemeSlot::DiffAdd => "hl-added",
        ThemeSlot::DiffDelete => "hl-removed",
        ThemeSlot::Variable
        | ThemeSlot::Operator
        | ThemeSlot::Punctuation
        | ThemeSlot::Constructor
        | ThemeSlot::Label
        | ThemeSlot::Strong
        | ThemeSlot::Emphasis
        | ThemeSlot::Literal
        | ThemeSlot::Strikethrough
        | ThemeSlot::Embedded
        | ThemeSlot::Error
        | ThemeSlot::None => return None,
    };
    CLASSES.iter().find(|class| class.name == name)
}

/// A byte offset as a u32, or `None` when it does not fit. The texts of [`parts`] are at most
/// 64 KiB, so every offset fits; a text that ever did not would stay plain instead of stopping
/// the process.
fn offset(byte: usize) -> Option<u32> {
    u32::try_from(byte).ok()
}

/// The spans and injection points of one parse.
struct Parsed {
    spans: Vec<Span>,
    injections: Vec<Injection>,
}

/// Parses `text` with `grammar`: the highlight spans and the injection points, like
/// `CompiledGrammar::parse` of `arborium-highlight`, but with the progress callbacks that stop
/// the parse and the queries when the budget is used up (D4). `None` when the budget stopped
/// the work: the text stays plain.
fn parse(grammar: &Grammar, text: &str, budget: &Budget) -> Option<Parsed> {
    let mut parser = Parser::new();
    parser.set_language(&grammar.language).ok()?;
    let started = Instant::now();
    let cancelled = Cell::new(false);
    let mut progress = budget.progress::<ParseState>(started, &cancelled);
    let bytes = text.as_bytes();
    let mut read = |i: usize, _: Point| -> &[u8] { bytes.get(i..).unwrap_or_default() };
    let tree = parser.parse_with_options(
        &mut read,
        None,
        Some(ParseOptions::new().progress_callback(&mut progress)),
    );
    budget.consume(started);
    // A stopped parse returns no tree; the flag says the same, so a partial tree is never used.
    if cancelled.get() {
        return None;
    }
    let tree = tree?;
    let root = tree.root_node();
    let mut cursor = QueryCursor::new();
    let spans = highlight_spans(grammar, &mut cursor, root, bytes, budget)?;
    let injections = match &grammar.injections {
        Some(query) => injection_points(grammar, query, &mut cursor, root, bytes, budget)?,
        None => Vec::new(),
    };
    Some(Parsed { spans, injections })
}

/// The highlight spans of one parse; `None` when the budget stopped the query.
fn highlight_spans(
    grammar: &Grammar,
    cursor: &mut QueryCursor,
    root: Node<'_>,
    source: &[u8],
    budget: &Budget,
) -> Option<Vec<Span>> {
    let started = Instant::now();
    let cancelled = Cell::new(false);
    let mut progress = budget.progress::<QueryCursorState>(started, &cancelled);
    let mut spans = Vec::new();
    let mut matches = cursor.matches_with_options(
        &grammar.highlights,
        root,
        source,
        QueryCursorOptions::new().progress_callback(&mut progress),
    );
    while let Some(m) = matches.next() {
        for capture in m.captures {
            let Some(name) = grammar
                .highlights
                .capture_names()
                .get(capture.index as usize)
            else {
                continue;
            };
            // Internal captures and the injection captures are not colors.
            if name.starts_with('_') || name.starts_with("injection.") {
                continue;
            }
            let node = capture.node;
            let (Some(start), Some(end), Some(pattern)) = (
                offset(node.start_byte()),
                offset(node.end_byte()),
                offset(m.pattern_index),
            ) else {
                continue;
            };
            spans.push(Span {
                start,
                end,
                capture: (*name).to_owned(),
                pattern_index: pattern,
            });
        }
    }
    budget.consume(started);
    // A stopped query ends the iteration early with partial spans; they are discarded.
    if cancelled.get() {
        return None;
    }
    Some(spans)
}

/// The injection points of one parse; `None` when the budget stopped the query.
fn injection_points(
    grammar: &Grammar,
    query: &Query,
    cursor: &mut QueryCursor,
    root: Node<'_>,
    source: &[u8],
    budget: &Budget,
) -> Option<Vec<Injection>> {
    let started = Instant::now();
    let cancelled = Cell::new(false);
    let mut progress = budget.progress::<QueryCursorState>(started, &cancelled);
    let mut injections = Vec::new();
    let mut matches = cursor.matches_with_options(
        query,
        root,
        source,
        QueryCursorOptions::new().progress_callback(&mut progress),
    );
    while let Some(m) = matches.next() {
        if let Some(injection) = injection_of(grammar, query, m, source) {
            injections.push(injection);
        }
    }
    budget.consume(started);
    if cancelled.get() {
        return None;
    }
    Some(injections)
}

/// The injection point of one match of the injections query, like `CompiledGrammar::parse` of
/// `arborium-highlight` collects them.
fn injection_of(
    grammar: &Grammar,
    query: &Query,
    m: &QueryMatch<'_, '_>,
    source: &[u8],
) -> Option<Injection> {
    let mut content = None;
    let mut language = None;
    let mut include_children = false;
    for prop in query.property_settings(m.pattern_index) {
        match prop.key.as_ref() {
            "injection.language" => {
                if let Some(value) = &prop.value {
                    language = Some(value.to_string());
                }
            }
            "injection.include-children" => include_children = true,
            _ => {}
        }
    }
    for capture in m.captures {
        if Some(capture.index) == grammar.injection_content {
            content = Some(capture.node);
        } else if Some(capture.index) == grammar.injection_language && language.is_none() {
            language = capture.node.utf8_text(source).ok().map(str::to_owned);
        }
    }
    let (node, name) = (content?, language?);
    Some(Injection {
        start: offset(node.start_byte())?,
        end: offset(node.end_byte())?,
        language: name,
        include_children,
    })
}

/// Collects the spans of `text` and of its injected languages (up to `depth` levels, D1), each
/// moved by `base` into the coordinates of the whole text. `None` when a parse fails or the
/// budget is used up.
fn collect(
    grammar: &Grammar,
    text: &str,
    base: u32,
    depth: u32,
    budget: &Budget,
    spans: &mut Vec<Span>,
) -> Option<()> {
    if budget.exhausted() {
        return None;
    }
    let parsed = parse(grammar, text, budget)?;
    for span in parsed.spans {
        spans.push(Span {
            start: span.start + base,
            end: span.end + base,
            ..span
        });
    }
    if depth == 0 {
        return Some(());
    }
    for injection in parsed.injections {
        let start = injection.start as usize;
        let end = injection.end as usize;
        if start >= end {
            continue;
        }
        let Some(injected) = text.get(start..end) else {
            continue;
        };
        let Some(entry) = find(&injection.language) else {
            continue;
        };
        let Some(grammar) = entry.grammar.as_ref() else {
            continue;
        };
        collect(
            grammar,
            injected,
            base + injection.start,
            depth - 1,
            budget,
            spans,
        )?;
    }
    Some(())
}

/// One colored part of a text: a byte range and its class (D7). Parts are flat: sorted,
/// non-overlapping, and every byte is in at most one part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub start: usize,
    pub end: usize,
    pub class: &'static str,
}

/// Whether the text already opens PHP: `<?php` or `<?=` anywhere, or `<?` after leading
/// whitespace. A `<?` anywhere else — the XML declaration of a string in tagless PHP — is not
/// an opening tag.
fn has_php_opening_tag(text: &str) -> bool {
    text.contains("<?php") || text.contains("<?=") || text.trim_start().starts_with("<?")
}

/// The colored parts of `text` in the language `token` names (a name, an alias or a file
/// extension, D3), within `budget` (D4). `None` for an unknown language, a text above 64 KiB,
/// a grammar that does not load, or a budget that is used up before the text is done; an empty
/// list when the language is known but nothing in the text is colored.
pub fn parts(token: &str, text: &str, budget: &Budget) -> Option<Vec<Part>> {
    if text.len() > MAX_HIGHLIGHT_BYTES {
        return None;
    }
    let entry = find(token)?;
    if budget.exhausted() {
        return None;
    }
    let grammar = entry.grammar.as_ref()?;
    // One DEBUG span per call, with the name of the language table (not the fence tag or
    // extension, which come from the agent) and the input size (D9), and one highlight phase.
    let span = tracing::debug_span!(
        "syntax.highlight",
        syntax.name = entry.name,
        input.bytes = text.len() as u64,
    );
    let _entered = span.enter();
    let _phase = crate::render_timing::track(crate::render_timing::Phase::Highlight);
    // D3: PHP without an opening tag is parsed with it in front, the positions moved back. A
    // text that already opens PHP keeps its own tag; a `<?` anywhere else (the XML declaration
    // of a string in tagless PHP) does not count.
    let (parse_text, prefix) = match entry.opening_tag() {
        Some(tag) if !has_php_opening_tag(text) => (Cow::Owned(format!("{tag}{text}")), tag.len()),
        _ => (Cow::Borrowed(text), 0),
    };
    let mut spans = Vec::new();
    collect(
        grammar,
        &parse_text,
        0,
        MAX_INJECTION_DEPTH,
        budget,
        &mut spans,
    )?;
    // Keep the spans with a class of D7, moved back over the opening tag, and rewrite each
    // capture to the canonical capture of its class. Spans without a class are dropped first,
    // so they never hide the color beneath them; empty parts are dropped (D1).
    let mut rewritten = Vec::new();
    for span in spans {
        let Some(class) = entry.class_for(capture_to_slot(&span.capture)) else {
            continue;
        };
        let Some(start) = (span.start as usize).checked_sub(prefix) else {
            continue;
        };
        let end = (span.end as usize).saturating_sub(prefix);
        if start >= end || end > text.len() {
            continue;
        }
        let (Some(start), Some(end)) = (offset(start), offset(end)) else {
            continue;
        };
        rewritten.push(Span {
            start,
            end,
            capture: class.capture.to_owned(),
            pattern_index: span.pattern_index,
        });
    }
    let parts = spans_to_flat_tokens(text, rewritten)
        .iter()
        .filter_map(|token| {
            let class = CLASSES.iter().find(|class| class.tag == token.tag)?;
            Some(Part {
                start: token.start as usize,
                end: token.end as usize,
                class: class.name,
            })
        })
        .collect();
    Some(parts)
}

/// The HTML of `text` with its `parts` wrapped in `<span class="…">`. The text is escaped, so
/// markup in the code is shown as text ("Markup inside code"). A part outside the text or on a
/// wrong character boundary is skipped; the text around the parts is always shown whole.
pub fn to_html(text: &str, parts: &[Part]) -> String {
    to_html_range(text, parts, 0, text.len())
}

/// The HTML of `text[start..end]` with the parts clipped to that range: a part that crosses a
/// boundary is closed there and opened again in the next range, so a line keeps the color of a
/// comment or string that began above it (D6). Like [`to_html`], the text is escaped and always
/// shown whole.
pub fn to_html_range(text: &str, parts: &[Part], start: usize, end: usize) -> String {
    // Parts are flat, sorted and non-overlapping, so only the slice that overlaps [start, end)
    // can color it: skip the parts ending at or before `start`, stop at the first part starting
    // at or after `end`.
    let first = parts.partition_point(|part| part.end <= start);
    let parts = parts.get(first..).unwrap_or_default();
    let last = parts.partition_point(|part| part.start < end);
    let parts = parts.get(..last).unwrap_or_default();
    let mut html = String::with_capacity(end.saturating_sub(start) + parts.len() * 32);
    let mut pos = start;
    for part in parts {
        let from = part.start.max(start);
        let to = part.end.min(end);
        if from < pos || from >= to {
            continue;
        }
        let (Some(before), Some(colored)) = (text.get(pos..from), text.get(from..to)) else {
            continue;
        };
        html.push_str(&html_escape(before));
        html.push_str("<span class=\"");
        html.push_str(part.class);
        html.push_str("\">");
        html.push_str(&html_escape(colored));
        html.push_str("</span>");
        pos = to;
    }
    if let Some(rest) = text.get(pos..end) {
        html.push_str(&html_escape(rest));
    }
    html
}

#[cfg(test)]
mod tests;
