//! Markdown to HTML for text that agents write: the transcript now, artifacts later.
//!
//! Fenced code blocks with a known language are highlighted by the tree-sitter grammars of
//! `arborium` ([`crate::highlight`]) with the nine CSS classes of design D7. The colors are the
//! `--hl-*` variables of `styles/input.css` — the `Dark Factory` theme, the default of
//! `web.codeTheme` — which the theme stylesheet ([`CodeTheme`]) overrides for a configured theme
//! of `arborium`, so the HTML does not depend on the configured themes.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use arborium_theme::{Theme, ThemeSlot, builtin, slot_to_highlight_index};
use axum::Router;
use axum::http::{HeaderValue, header};
use axum::response::IntoResponse;
use axum::routing::get;

use comrak::adapters::{
    CodefenceMeta, CodefenceRendererAdapter, SyntaxHighlightMeta, SyntaxHighlighterAdapter,
};
use maud::{Markup, PreEscaped, html};
use sha2::{Digest, Sha256};

use crate::emphasis::Emphasis;
use crate::highlight;
use crate::render_timing as timing;

/// Info string of fences that the browser draws as diagrams.
const MERMAID: &str = "mermaid";
/// Path of the code theme stylesheet; the URL in pages adds `?v=<hash>`.
const CODE_THEME_PATH: &str = "/assets/code-theme.css";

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
    render_with_limit(source, images, options, highlight::TIME_LIMIT)
}

/// Like [`render_with`] with the time limit of the highlighting set by the caller (D4: one
/// budget for the whole Markdown text, all its fences); a test sets a small limit to exercise
/// the stop.
fn render_with_limit(
    source: &str,
    images: Option<&ImageArtifacts<'_>>,
    options: &comrak::Options<'_>,
    limit: Duration,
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
    // One time budget for the whole Markdown text (D4): a fence that uses it up leaves the
    // fences after it plain.
    let budget = highlight::Budget::new(limit);
    let highlighter = FenceHighlighter { budget: &budget };
    let mut plugins = comrak::options::Plugins::default();
    plugins.render.codefence_syntax_highlighter = Some(&highlighter);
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

/// Plain text as a code block, highlighted by the file extension (`rs`, `md`, ...) if the
/// language table knows it and the text is at most 64 KiB; otherwise escaped as it is.
pub fn highlight_by_extension(extension: &str, text: &str) -> Markup {
    let highlighted = highlight::parts(extension, text, &highlight::Budget::default())
        .map(|parts| highlight::to_html(text, &parts));
    html! {
        pre class="hl-code" { code {
            @if let Some(highlighted) = highlighted { (PreEscaped(highlighted)) } @else { (text) }
        } }
    }
}

/// The lines of `text` highlighted by the file extension, each as a closed HTML fragment without
/// its line end: a part that crosses a line end is closed there and opened again at the start of
/// the next line, so a line keeps the colour of a comment or string that began above it and can
/// be shown out of order. The ranges of `emphasis` go into `<span class="{class}">`; the parts
/// are clipped around them. Highlighting draws down `budget` (D4: both sides of one diff share
/// one). `None` for an unknown extension, a text above 64 KiB, a budget that is used up, or a
/// range that is not on character boundaries of its line.
pub(crate) fn highlight_lines(
    extension: &str,
    text: &str,
    emphasis: Option<&Emphasis>,
    budget: &highlight::Budget,
) -> Option<Vec<Markup>> {
    let parts = highlight::parts(extension, text, budget)?;
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, line) in imara_diff::sources::lines(text).enumerate() {
        // The emphasis ranges count the line without its end.
        let content = line.trim_end_matches(['\n', '\r']);
        let mut html = String::new();
        let segments = emphasis.map_or_else(
            || vec![(0..content.len(), false)],
            |emphasis| emphasis.segments(index, content.len()),
        );
        for (segment, emphasised) in segments {
            // A range outside the line or inside a character is a caller's mistake.
            content.get(segment.clone())?;
            let fragment =
                highlight::to_html_range(text, &parts, start + segment.start, start + segment.end);
            if let (true, Some(Emphasis { class, .. })) = (emphasised, emphasis) {
                write!(html, r#"<span class="{class}">{fragment}</span>"#)
                    .expect("writing to a String cannot fail");
            } else {
                html.push_str(&fragment);
            }
        }
        lines.push(PreEscaped(html));
        start += line.len();
    }
    Some(lines)
}

/// Plain text as a code block in the theme's colors, escaped as it is.
pub fn plain_code(text: &str) -> Markup {
    html! { pre class="hl-code" { code { (text) } } }
}

/// A configured code theme is not one of the themes bundled with `arborium`.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error("unknown code theme {name:?} in {option}; valid themes: {valid}")]
    Unknown {
        option: &'static str,
        name: String,
        valid: String,
    },
}

/// The themes bundled with `arborium`, by display name.
static THEMES: LazyLock<Vec<Theme>> = LazyLock::new(builtin::all);

/// The valid theme names, sorted, for the error of an unknown name: `Dark Factory` (D7) and the
/// display names of the themes bundled with `arborium`.
fn valid_theme_names() -> String {
    let mut names: Vec<&str> = std::iter::once(df_core::config::DARK_FACTORY_CODE_THEME)
        .chain(THEMES.iter().map(|theme| theme.name.as_str()))
        .collect();
    names.sort_unstable();
    names.join(", ")
}

/// The stylesheet that overrides the nine `--hl-*` variables for a scheme whose theme is not
/// `Dark Factory` (D7): each such scheme sits in its own media block, the dark one inside
/// `prefers-color-scheme: dark` and the light one inside its negation (also for a browser
/// without a preference), because the variables select different values per scheme. With the
/// default themes there is nothing to override: `Ok(None)`, no stylesheet. Names are
/// `Dark Factory` or the display names of the themes bundled with `arborium`; any other name is
/// an error that names the config option.
fn theme_css(light: &str, dark: &str) -> Result<Option<String>, ThemeError> {
    let variables = |option: &'static str, name: &str| -> Result<Option<String>, ThemeError> {
        if name == df_core::config::DARK_FACTORY_CODE_THEME {
            return Ok(None);
        }
        let theme = THEMES
            .iter()
            .find(|theme| theme.name == name)
            .ok_or_else(|| ThemeError::Unknown {
                option,
                name: name.to_owned(),
                valid: valid_theme_names(),
            })?;
        Ok(Some(variables_of(theme)))
    };
    let (light, dark) = (
        variables("web.codeTheme.light", light)?,
        variables("web.codeTheme.dark", dark)?,
    );
    let mut css = String::new();
    if let Some(light) = light {
        css.push_str("@media not all and (prefers-color-scheme: dark) {\n");
        css.push_str(&light);
        css.push_str("}\n");
    }
    if let Some(dark) = dark {
        css.push_str("@media (prefers-color-scheme: dark) {\n");
        css.push_str(&dark);
        css.push_str("}\n");
    }
    Ok((!css.is_empty()).then_some(css))
}

/// The nine `--hl-*` variables of one theme of `arborium` (D7): background, text and the color
/// of each of the seven classes. `hl-added` and `hl-removed` keep the diff tints of the page, so
/// they are not set here. A color the theme does not give falls back to its foreground; every
/// bundled theme gives all nine (a test checks it). The bold and italic styles of a theme are
/// not used (D7).
fn variables_of(theme: &Theme) -> String {
    let mut css = String::from(":root {");
    let mut variable = |name: &str, color: Option<String>| {
        if let Some(color) = color {
            write!(css, " --{name}: {color};").expect("writing to a String cannot fail");
        }
    };
    variable(
        "hl-bg",
        theme.background.as_ref().map(arborium_theme::Color::to_hex),
    );
    variable(
        "hl-text",
        theme.foreground.as_ref().map(arborium_theme::Color::to_hex),
    );
    for class in highlight::CLASSES {
        if matches!(class.slot, ThemeSlot::DiffAdd | ThemeSlot::DiffDelete) {
            continue;
        }
        variable(class.name, slot_color(theme, class.slot));
    }
    css.push_str(" }\n");
    css
}

/// The color of a theme slot in `theme`: the foreground the theme gives the slot, or the
/// theme's own foreground; `None` when the theme has neither.
fn slot_color(theme: &Theme, slot: ThemeSlot) -> Option<String> {
    slot_to_highlight_index(slot)
        .and_then(|index| theme.style(index))
        .and_then(|style| style.fg.as_ref())
        .or(theme.foreground.as_ref())
        .map(arborium_theme::Color::to_hex)
}

/// The code theme override stylesheet with its content-hashed URL. Built once at startup from
/// `web.codeTheme` (D7). With the default themes (`Dark Factory` for both schemes) there is
/// nothing to override: no stylesheet, no URL, no route.
#[derive(Debug, Clone)]
pub struct CodeTheme {
    css: Option<Arc<str>>,
    url: Option<String>,
}

impl CodeTheme {
    /// Generates the stylesheet; fails for a name that is neither `Dark Factory` nor a theme
    /// bundled with `arborium`.
    pub fn new(light: &str, dark: &str) -> Result<Self, ThemeError> {
        let css = theme_css(light, dark)?;
        let url = css.as_ref().map(|css| {
            let hash: String = hex::encode(Sha256::digest(css.as_bytes()))
                .chars()
                .take(8)
                .collect();
            format!("{CODE_THEME_PATH}?v={hash}")
        });
        Ok(Self {
            css: css.map(Arc::from),
            url,
        })
    }

    /// URL for the `<link>` in pages, including the content hash; `None` with the default themes.
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    /// Route `GET /assets/code-theme.css`, cached like the embedded assets; no route with the
    /// default themes.
    pub fn routes(&self) -> Router {
        let Some(css) = &self.css else {
            return Router::new();
        };
        let css = css.clone();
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
    /// The default themes (`Dark Factory` for both schemes): no stylesheet.
    fn default() -> Self {
        let defaults = df_core::config::CodeThemes::default();
        Self::new(&defaults.light, &defaults.dark).expect("default themes are valid")
    }
}

/// Highlights fenced code by its language token, within the time budget of the Markdown text
/// (D4). Only the language decides: no fallback to the first line or the content.
struct FenceHighlighter<'a> {
    budget: &'a highlight::Budget,
}

impl SyntaxHighlighterAdapter for FenceHighlighter<'_> {
    fn write_highlighted(
        &self,
        output: &mut dyn fmt::Write,
        meta: &SyntaxHighlightMeta<'_>,
    ) -> fmt::Result {
        match highlight::parts(meta.lang, meta.code, self.budget) {
            Some(parts) => output.write_str(&highlight::to_html(meta.code, &parts)),
            // A text that is not highlighted deliberately falls back to plain escaped text: the
            // block is shown unhighlighted rather than failing the message.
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
