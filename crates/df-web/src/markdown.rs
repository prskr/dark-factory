//! Markdown to HTML for text that agents write: the transcript now, artifacts later.
//!
//! Fenced code blocks with a known language are highlighted by syntect with CSS classes
//! (prefix `hl-`); the colors come from the theme stylesheet ([`CodeTheme`]), so the HTML does
//! not depend on the configured themes.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::sync::{Arc, LazyLock};

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::response::IntoResponse;
use axum::routing::get;

use comrak::adapters::{
    CodefenceMeta, CodefenceRendererAdapter, SyntaxHighlightMeta, SyntaxHighlighterAdapter,
};
use maud::{Markup, PreEscaped, html};
use sha2::{Digest, Sha256};
use syntect::highlighting::ThemeSet;
use syntect::html::{
    ClassStyle, ClassedHTMLGenerator, css_for_theme_with_class_style, line_tokens_to_classed_spans,
};
use syntect::parsing::{ParseState, ScopeStack, ScopeStackOp, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::emphasis::Emphasis;
use crate::render_timing as timing;

/// Fenced blocks above this size are shown as plain text; highlighting costs CPU per page view.
const MAX_HIGHLIGHT_BYTES: usize = 64 * 1024;
/// The HTML of `highlight_lines` per text above which it gives up: each line reopens every open
/// scope, so a nested comment or 1000 `[` makes 300 MB from 64 KiB; a realistic 60 KB JSON makes
/// about 6.5 MB.
const MAX_LINES_HTML_BYTES: usize = 8 * 1024 * 1024;
/// Class prefix of the highlight spans and of the theme stylesheet.
const CLASS_PREFIX: &str = "hl-";
/// Info string of fences that the browser draws as diagrams.
const MERMAID: &str = "mermaid";
/// Path of the code theme stylesheet; the URL in pages adds `?v=<hash>`.
const CODE_THEME_PATH: &str = "/assets/code-theme.css";

static HIGHLIGHTER: LazyLock<Highlighter> = LazyLock::new(|| Highlighter {
    syntaxes: SyntaxSet::load_defaults_newlines(),
});

/// Renders Markdown without raw HTML: markup in the source is escaped, unsafe link schemes are
/// dropped. The text is untrusted, so the browser must not fetch anything by itself: images
/// become plain links and every link carries `rel="noopener noreferrer nofollow"`.
pub fn render(source: &str) -> Markup {
    render_with(source, None, &options())
}

/// Like [`render`] for text a person typed (a user message): a single newline stays a line break.
/// Blank lines still separate paragraphs, and several in a row count as one.
pub fn render_with_hard_breaks(source: &str) -> Markup {
    let mut options = options();
    options.render.hardbreaks = true;
    render_with(source, None, &options)
}

/// The image artifacts of one task that a Markdown artifact may show inline.
pub struct ImageArtifacts<'a> {
    pub task_key: &'a str,
    pub names: &'a [String],
}

/// Like [`render`] for an artifact: an image whose destination is byte-equal to the name of an
/// image artifact of the same task becomes `<img>` of the image endpoint; every other image stays
/// a link, so the browser fetches nothing an agent names.
pub fn render_with_images(source: &str, images: &ImageArtifacts<'_>) -> Markup {
    render_with(source, Some(images), &options())
}

/// The options of every render: raw HTML is escaped, never passed through. One place, so that the
/// settings for untrusted input cannot diverge between the variants.
fn options() -> comrak::Options<'static> {
    let mut options = comrak::Options::default();
    options.render.escape = true;
    options.render.r#unsafe = false;
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options
}

fn render_with(
    source: &str,
    images: Option<&ImageArtifacts<'_>>,
    options: &comrak::Options<'_>,
) -> Markup {
    let _phase = timing::track(timing::Phase::Markdown);
    let arena = comrak::Arena::new();
    let root = comrak::parse_document(&arena, source, options);
    for node in root.descendants() {
        let mut data = node.data.borrow_mut();
        let comrak::nodes::NodeValue::Image(link) = &data.value else {
            continue;
        };
        let inline = images.filter(|i| i.names.iter().any(|name| *name == *link.url));
        if let Some(images) = inline {
            let mut image = link.clone();
            image.url = format!(
                "{}/artifacts/{}/raw",
                crate::layout::item_path(images.task_key),
                link.url
            );
            data.value = comrak::nodes::NodeValue::Image(image);
        } else {
            data.value = comrak::nodes::NodeValue::Link(link.clone());
        }
    }
    let mut plugins = comrak::options::Plugins::default();
    plugins.render.codefence_syntax_highlighter = Some(&*HIGHLIGHTER);
    plugins
        .render
        .codefence_renderers
        .insert(MERMAID.to_owned(), &MermaidFence);
    let mut html = String::new();
    comrak::format_html_with_plugins(root, options, &mut html, &plugins)
        .expect("formatting into a String cannot fail");
    PreEscaped(
        html.replace("<a href=", "<a rel=\"noopener noreferrer nofollow\" href=")
            .replace("<img src=", "<img loading=\"lazy\" src="),
    )
}

/// Plain text as a code block, highlighted by the file extension (`rs`, `md`, ...) if syntect
/// knows it and the text is at most 64 KiB; otherwise escaped as it is.
pub fn highlight_by_extension(extension: &str, text: &str) -> Markup {
    let highlighted = HIGHLIGHTER.highlight_with(extension, text, true);
    html! {
        pre class="hl-code" { code {
            @if let Some(highlighted) = highlighted { (PreEscaped(highlighted)) } @else { (text) }
        } }
    }
}

/// The lines of `text` highlighted by the file extension, each as a closed HTML fragment without
/// its line end: spans open at a line end are closed there and opened again at the start of the
/// next line, so a line keeps the colour of a comment or string that began above it and can be
/// shown out of order. The ranges of `emphasis` go into `<span class="{class}">`; the scope spans
/// are closed and reopened around them. `None` for an unknown extension, a text above 64 KiB or
/// a range that is not on character boundaries of its line.
pub(crate) fn highlight_lines(
    extension: &str,
    text: &str,
    emphasis: Option<&Emphasis>,
) -> Option<Vec<Markup>> {
    HIGHLIGHTER.highlight_lines(extension, text, emphasis)
}

/// Plain text as a code block in the theme's colors, escaped as it is.
pub fn plain_code(text: &str) -> Markup {
    html! { pre class="hl-code" { code { (text) } } }
}

/// A configured code theme is not one of syntect's bundled themes.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error("unknown code theme {name:?} in {option}; valid themes: {valid}")]
    Unknown {
        option: &'static str,
        name: String,
        valid: String,
    },
    #[error("cannot generate the stylesheet of code theme {name:?}")]
    Css {
        name: String,
        source: syntect::Error,
    },
}

/// The stylesheet of the highlight classes: the `dark` theme inside `prefers-color-scheme: dark`
/// and the `light` theme inside its negation (also for a browser without a preference). Each
/// theme sits in its own media block, because the themes select different scopes: a light rule
/// outside the block would stay active in dark mode where the dark theme has no rule of its own
/// (and could win by specificity). Fenced blocks (`pre.hl-code`) take their theme's colors and
/// background from it. Names are those of syntect's bundled themes; an unknown name is an error
/// that names the config option.
fn theme_css(light: &str, dark: &str) -> Result<String, ThemeError> {
    let themes = ThemeSet::load_defaults();
    let css = |option, name: &str| {
        let theme = themes.themes.get(name).ok_or_else(|| ThemeError::Unknown {
            option,
            name: name.to_owned(),
            valid: themes.themes.keys().cloned().collect::<Vec<_>>().join(", "),
        })?;
        css_for_theme_with_class_style(
            theme,
            ClassStyle::SpacedPrefixed {
                prefix: CLASS_PREFIX,
            },
        )
        .map_err(|source| ThemeError::Css {
            name: name.to_owned(),
            source,
        })
    };
    let (light, dark) = (
        css("web.codeTheme.light", light)?,
        css("web.codeTheme.dark", dark)?,
    );
    Ok(format!(
        "@media not all and (prefers-color-scheme: dark) {{\n{light}}}\n@media (prefers-color-scheme: dark) {{\n{dark}}}\n"
    ))
}

/// The generated code theme stylesheet with its content-hashed URL. Built once at startup from
/// `web.codeTheme`.
#[derive(Debug, Clone)]
pub struct CodeTheme {
    css: Arc<str>,
    url: String,
}

impl CodeTheme {
    /// Generates the stylesheet; fails for a name outside the bundled themes.
    pub fn new(light: &str, dark: &str) -> Result<Self, ThemeError> {
        let css = theme_css(light, dark)?;
        let hash: String = hex::encode(Sha256::digest(css.as_bytes()))
            .chars()
            .take(8)
            .collect();
        Ok(Self {
            css: css.into(),
            url: format!("{CODE_THEME_PATH}?v={hash}"),
        })
    }

    /// URL for the `<link>` in pages, including the content hash.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Route `GET /assets/code-theme.css`, cached like the embedded assets.
    pub fn routes(&self) -> Router {
        let css = self.css.clone();
        Router::new().route(
            CODE_THEME_PATH,
            get(move || async move {
                (
                    [
                        (
                            header::CONTENT_TYPE,
                            HeaderValue::from_static("text/css; charset=utf-8"),
                        ),
                        (
                            header::CACHE_CONTROL,
                            HeaderValue::from_static(crate::assets::CACHE_CONTROL),
                        ),
                    ],
                    css.to_string(),
                )
                    .into_response()
            }),
        )
    }
}

#[cfg(test)]
impl Default for CodeTheme {
    /// The default themes (`InspiredGitHub`, `base16-ocean.dark`).
    fn default() -> Self {
        let defaults = df_core::config::CodeThemes::default();
        Self::new(&defaults.light, &defaults.dark).expect("default themes are bundled")
    }
}

/// Highlights fenced code by its language token. Only the language decides: no fallback to the
/// first line or the content.
struct Highlighter {
    syntaxes: SyntaxSet,
}

impl Highlighter {
    fn highlight(&self, lang: &str, code: &str) -> Option<String> {
        self.highlight_with(lang, code, false)
    }

    /// `by_extension`: `token` is a file extension, else a fence language.
    fn highlight_with(&self, token: &str, code: &str, by_extension: bool) -> Option<String> {
        let lang = token;
        if lang.is_empty() || code.len() > MAX_HIGHLIGHT_BYTES {
            return None;
        }
        let syntax = if by_extension {
            self.syntaxes.find_syntax_by_extension(lang)?
        } else {
            self.syntaxes.find_syntax_by_token(lang)?
        };
        // One DEBUG span per call, with the name of the syntect syntax (not the extension or
        // fence language, which come from the agent) and the input size, so that
        // `RUST_LOG=info,df_web=debug` shows which language is slow.
        let span = tracing::debug_span!(
            "syntax.highlight",
            syntax.name = %syntax.name,
            input.bytes = code.len() as u64,
        );
        let _entered = span.enter();
        let _phase = timing::track(timing::Phase::Highlight);
        let mut generator = ClassedHTMLGenerator::new_with_class_style(
            syntax,
            &self.syntaxes,
            ClassStyle::SpacedPrefixed {
                prefix: CLASS_PREFIX,
            },
        );
        for line in LinesWithEndings::from(code) {
            // A parse error deliberately falls back to plain escaped text: the block is shown
            // unhighlighted rather than failing the message.
            generator
                .parse_html_for_line_which_includes_newline(line)
                .ok()?;
        }
        Some(generator.finalize())
    }
}

/// The opening tags of the spans a line inherits from the lines above: one per scope on `stack`,
/// with the classes `line_tokens_to_classed_spans` gives that scope.
fn open_spans(stack: &ScopeStack) -> String {
    stack
        .as_slice()
        .iter()
        .fold(String::new(), |mut html, scope| {
            let classes = scope
                .build_string()
                .split('.')
                .map(|atom| format!("{CLASS_PREFIX}{atom}"))
                .collect::<Vec<_>>()
                .join(" ");
            write!(html, r#"<span class="{classes}">"#).expect("writing to a String cannot fail");
            html
        })
}

impl Highlighter {
    fn highlight_lines(
        &self,
        extension: &str,
        text: &str,
        emphasis: Option<&Emphasis>,
    ) -> Option<Vec<Markup>> {
        if extension.is_empty() || text.len() > MAX_HIGHLIGHT_BYTES {
            return None;
        }
        let style = ClassStyle::SpacedPrefixed {
            prefix: CLASS_PREFIX,
        };
        let syntax = self.syntaxes.find_syntax_by_extension(extension)?;
        let span = tracing::debug_span!(
            "syntax.highlight",
            syntax.name = %syntax.name,
            input.bytes = text.len() as u64,
        );
        let _entered = span.enter();
        let _phase = timing::track(timing::Phase::Highlight);
        let mut parser = ParseState::new(syntax);
        // One open span per scope on the stack.
        let mut stack = ScopeStack::new();
        let mut lines = Vec::new();
        let mut produced = 0;
        for (index, line) in LinesWithEndings::from(text).enumerate() {
            let ops = parser.parse_line(line, &self.syntaxes).ok()?;
            let mut html = String::new();
            let mut rest = ops.as_slice();
            let segments = emphasis.map_or_else(
                || vec![(0..line.len(), false)],
                |emphasis| emphasis.segments(index, line.len()),
            );
            for (segment, emphasised) in segments {
                // A range outside the line or inside a character is a caller's mistake.
                let segment_text = line.get(segment.clone())?;
                // The ops of the segment, shifted to its start: those before its end and the
                // pops at its end, so a scope that ends with the segment closes in it. Each
                // segment is a closed fragment that reopens the scopes of the stack, like a line.
                let last = segment.end == line.len();
                let count = rest
                    .iter()
                    .take_while(|(i, _)| *i < segment.end || last)
                    .count();
                let (own, tail) = rest.split_at(count);
                let pops = tail
                    .iter()
                    .take_while(|(i, op)| *i == segment.end && matches!(op, ScopeStackOp::Pop(_)))
                    .count();
                let (pops, tail) = tail.split_at(pops);
                rest = tail;
                let segment_ops: Vec<_> = own
                    .iter()
                    .chain(pops)
                    .map(|(i, op)| Some((i.checked_sub(segment.start)?, op.clone())))
                    .collect::<Option<_>>()?;
                let open = open_spans(&stack);
                let (spans, _) =
                    line_tokens_to_classed_spans(segment_text, &segment_ops, style, &mut stack)
                        .ok()?;
                let fragment = format!("{open}{spans}{}", "</span>".repeat(stack.len()));
                if let (true, Some(Emphasis { class, .. })) = (emphasised, emphasis) {
                    write!(html, r#"<span class="{class}">{fragment}</span>"#)
                        .expect("writing to a String cannot fail");
                } else {
                    html.push_str(&fragment);
                }
            }
            html.retain(|c| c != '\n' && c != '\r');
            produced += html.len();
            if produced > MAX_LINES_HTML_BYTES {
                return None;
            }
            lines.push(PreEscaped(html));
        }
        Some(lines)
    }
}

impl SyntaxHighlighterAdapter for Highlighter {
    fn write_highlighted(
        &self,
        output: &mut dyn fmt::Write,
        meta: &SyntaxHighlightMeta<'_>,
    ) -> fmt::Result {
        match self.highlight(meta.lang, meta.code) {
            Some(highlighted) => output.write_str(&highlighted),
            None => write!(output, "{}", html! { (meta.code) }.into_string()),
        }
    }

    fn write_pre_tag(
        &self,
        output: &mut dyn fmt::Write,
        _meta: &SyntaxHighlightMeta<'_>,
        _attributes: BTreeMap<&str, Cow<'_, str>>,
    ) -> fmt::Result {
        output.write_str(r#"<pre class="hl-code">"#)
    }

    fn write_code_tag(
        &self,
        output: &mut dyn fmt::Write,
        _meta: &SyntaxHighlightMeta<'_>,
        attributes: BTreeMap<&str, Cow<'_, str>>,
    ) -> fmt::Result {
        comrak::html::write_opening_tag(output, "code", attributes)
    }
}

/// A `mermaid` fence stays a plain code block (no JavaScript, or a failed diagram); the
/// `mermaidDiagram` Alpine component (`scripts/markdown.ts`) replaces it by the drawn diagram.
struct MermaidFence;

impl CodefenceRendererAdapter for MermaidFence {
    fn write(&self, output: &mut dyn fmt::Write, meta: &CodefenceMeta<'_>) -> fmt::Result {
        let block = html! {
            pre class="hl-code" x-data="mermaidDiagram" { code { (meta.code) } }
        };
        writeln!(output, "{}", block.into_string())
    }
}

#[cfg(test)]
mod tests;
