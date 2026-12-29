use arborium_theme::{ThemeSlot, slot_to_highlight_index};
use maud::Markup;

use crate::emphasis::Emphasis;
use crate::highlight::Budget;

use super::{
    ImageArtifacts, highlight_by_extension, highlight_lines, render, render_with_hard_breaks,
    render_with_images,
};

fn html(source: &str) -> String {
    render(source).into_string()
}

#[test]
fn script_is_shown_literally() {
    let out = html("<script>alert(1)</script>");
    assert!(!out.contains("<script>"), "{out}");
    assert!(
        out.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{out}"
    );
}

#[test]
fn image_becomes_a_link() {
    let out = html("![logo](https://example.com/logo.png)");
    assert!(!out.contains("<img"), "{out}");
    assert!(
        out.contains(r#"href="https://example.com/logo.png""#),
        "{out}"
    );
}

#[test]
fn javascript_link_is_dropped() {
    let out = html("[click](javascript:alert(1))");
    assert!(!out.contains("javascript:"), "{out}");
}

#[test]
fn links_carry_rel() {
    let out = html("[a](https://example.com)");
    assert!(
        out.contains(r#"<a rel="noopener noreferrer nofollow" href="https://example.com""#),
        "{out}"
    );
}

#[test]
fn rust_fence_is_highlighted_with_classes() {
    let out = html("```rust\nfn main() { let s = \"x\"; } // c\n```");
    assert!(out.contains(r#"<span class="hl-"#), "{out}");
    assert!(out.contains("hl-keyword"), "{out}");
    assert!(out.contains("hl-string"), "{out}");
    assert!(out.contains("hl-comment"), "{out}");
    assert!(!out.contains("style="), "{out}");
}

#[test]
fn difficult_fences_render_whole_and_plain_within_about_the_limit() {
    // "Several difficult fences" (D4): ten rust fences of 64 KiB of `(` each share the one
    // budget of the Markdown text. The whole text renders within about the limit — the
    // single-fence render stays under ten times the limit — with every fence plain, and ten
    // fences cost about what one fence alone costs: one budget per fence would take about ten
    // times that and fail the ratio. The ratio does not depend on the speed of the machine and
    // the absolute ceiling is generous, so a loaded or coverage CI does not flake. The renders
    // follow a warm-up render, so loading the grammar (which does not count against the budget,
    // D4) sits in neither measurement. The fence content stays at the 64 KiB of
    // `MAX_HIGHLIGHT_BYTES` with its newline, so every fence is parsed, not skipped as too
    // large (the calibration of `several_difficult_fences_share_one_budget`: 64 KiB of `(`
    // needs more than the 100 ms limit, so no fence finishes and every fence stays plain).
    let fence = format!("```rust\n{}\n```\n", "(".repeat(64 * 1024 - 1));
    let limit = std::time::Duration::from_millis(100);

    // Warm up: loading the rust grammar does not count against the budget (D4) but does cost
    // wall time, so it must not sit in either measurement below.
    let _ = super::render_with_limit("```rust\nfn main() {}\n```", None, &super::options(), limit);

    let start = std::time::Instant::now();
    let one = super::render_with_limit(&fence, None, &super::options(), limit).into_string();
    let one_elapsed = start.elapsed();
    assert_eq!(
        one.matches('(').count(),
        64 * 1024 - 1,
        "the one fence keeps its whole content"
    );
    // "Within about the limit": the single fence stays under ten times the limit.
    assert!(
        one_elapsed < limit * 10,
        "one fence took {one_elapsed:?}, about the limit is {limit:?}"
    );

    let start = std::time::Instant::now();
    let out =
        super::render_with_limit(&fence.repeat(10), None, &super::options(), limit).into_string();
    let elapsed = start.elapsed();

    // The whole text renders: every fence with its whole content.
    assert_eq!(
        out.matches("language-rust").count(),
        10,
        "every fence renders"
    );
    assert_eq!(
        out.matches('(').count(),
        10 * (64 * 1024 - 1),
        "every fence keeps its whole content"
    );
    // Every fence is plain: the budget was spent in the first, so no fence carries a colored
    // span (the `hl-code` class of the block itself marks the block, not a color).
    assert!(
        !out.contains(r#"<span class="hl-"#),
        "every fence stays plain: {elapsed:?}"
    );
    // One shared budget costs about what one fence alone costs; one budget per fence would
    // cost about ten times that and fail this ratio.
    assert!(
        elapsed < one_elapsed * 5,
        "one budget per fence would take about ten times one fence alone: ten fences {elapsed:?}, one fence {one_elapsed:?}"
    );
}

#[test]
fn extension_is_a_language() {
    let rs = html("```rs\nfn main() { let x = 1; }\n```");
    let rust = html("```rust\nfn main() { let x = 1; }\n```");
    assert!(rs.contains("hl-keyword"), "{rs}");
    assert_eq!(
        rs.replace("language-rs", "x"),
        rust.replace("language-rust", "x")
    );
}

#[test]
fn fence_without_language_is_plain() {
    let out = html("```\nfn main() {} <b>\n```");
    assert!(!out.contains("<span"), "{out}");
    assert!(out.contains("fn main() {} &lt;b&gt;"), "{out}");
}

#[test]
fn language_is_not_guessed_from_content() {
    let out = html("```\n#!/bin/sh\necho \"x\"\n```");
    assert!(!out.contains("<span"), "{out}");
}

#[test]
fn unknown_language_is_plain() {
    let out = html("```no-such-language\nfn main() {}\n```");
    assert!(!out.contains("<span"), "{out}");
    assert!(out.contains("fn main() {}"), "{out}");
}

#[test]
fn oversized_block_is_plain() {
    let code = "fn f() {}\n".repeat(7_000);
    assert!(code.len() > crate::highlight::MAX_HIGHLIGHT_BYTES);
    let out = html(&format!("```rust\n{code}```"));
    assert!(!out.contains("<span"), "plain");
}

#[test]
fn markup_inside_a_highlighted_fence_is_escaped() {
    let out = html("```html\n<script>alert(1)</script>\n```");
    assert!(out.contains("<span"), "highlighted: {out}");
    assert!(!out.contains("<script>"), "{out}");
    assert!(out.contains("&lt;"), "{out}");
}

#[test]
fn mermaid_fence_is_an_escaped_plain_block_with_the_component() {
    let out = html("```mermaid\nflowchart LR\nA[\"x\"] --> B<b>\n```");
    assert!(
        out.starts_with(r#"<pre class="hl-code" x-data="mermaidDiagram"><code>flowchart LR"#),
        "{out}"
    );
    assert!(out.contains("A[&quot;x&quot;] --&gt; B&lt;b&gt;"), "{out}");
    assert!(!out.contains("<span") && !out.contains("<b>"), "{out}");
}

#[test]
fn only_mermaid_fences_get_the_component() {
    assert!(!html("```rust\nx\n```").contains("x-data"));
}

#[test]
fn fenced_blocks_carry_the_theme_class() {
    for fence in ["```rust\nx\n```", "```\nx\n```"] {
        assert!(html(fence).contains(r#"<pre class="hl-code""#), "{fence}");
    }
}

#[test]
fn theme_css_sets_the_nine_variables_per_scheme_in_a_media_query() {
    let css = super::theme_css("GitHub Light", "GitHub Dark")
        .unwrap()
        .expect("two configured themes give a stylesheet");
    let dark = css.find("@media (prefers-color-scheme: dark)").unwrap();
    let (light_part, dark_part) = css.split_at(dark);
    assert!(
        light_part.starts_with("@media not all and (prefers-color-scheme: dark)"),
        "{light_part}"
    );
    // GitHub Light is white, GitHub Dark is #0d1117.
    assert!(light_part.contains("--hl-bg: #ffffff"), "{light_part}");
    assert!(dark_part.contains("--hl-bg: #0d1117"), "{dark_part}");
    for part in [light_part, dark_part] {
        for variable in [
            "--hl-bg:",
            "--hl-text:",
            "--hl-keyword:",
            "--hl-string:",
            "--hl-number:",
            "--hl-type:",
            "--hl-function:",
            "--hl-property:",
            "--hl-comment:",
        ] {
            assert!(part.contains(variable), "{variable} missing in {part}");
        }
        // The added and removed lines keep the diff tints of the page, not a theme color (D7).
        assert!(!part.contains("--hl-added"), "{part}");
        assert!(!part.contains("--hl-removed"), "{part}");
    }
    assert!(dark_part.trim_end().ends_with('}'));
}

/// The `--hl-*` declarations of a stylesheet as sorted (name, value) pairs.
fn hl_declarations(css: &str) -> Vec<(String, String)> {
    let mut declarations = Vec::new();
    for part in css.split("--hl-").skip(1) {
        let (name, rest) = part.split_once(':').expect("a declaration has a colon");
        let (value, _) = rest.split_once(';').expect("a declaration ends with ;");
        declarations.push((format!("--hl-{}", name.trim()), value.trim().to_owned()));
    }
    declarations.sort();
    declarations
}

#[test]
fn the_github_light_stylesheet_matches_the_copy_the_e2e_test_serves() {
    // The e2e test of the Markdown editor serves a copy of the stylesheet the control plane
    // generates for `web.codeTheme.light: "GitHub Light"` (dark `Dark Factory`), so the fence
    // test can put it into the page itself; both read `tests/github-light.css`, and this test
    // keeps the generated stylesheet honest against the copy.
    const COPY: &str = include_str!("tests/github-light.css");
    let generated = super::theme_css("GitHub Light", "Dark Factory")
        .unwrap()
        .expect("a configured light theme gives a stylesheet");
    let declarations = hl_declarations(&generated);
    assert_eq!(
        declarations,
        hl_declarations(COPY),
        "the generated declarations match the copy"
    );
    assert!(
        declarations.contains(&("--hl-string".to_owned(), "#0a3069".to_owned())),
        "at least --hl-string: #0a3069: {declarations:?}"
    );
}

#[test]
fn operator_picks_solarized() {
    // "Operator picks Solarized": both schemes get the Solarized themes.
    let css = super::theme_css("Solarized Light", "Solarized Dark")
        .unwrap()
        .expect("stylesheet");
    assert!(
        css.contains("@media not all and (prefers-color-scheme: dark)"),
        "{css}"
    );
    assert!(css.contains("@media (prefers-color-scheme: dark)"), "{css}");
    assert!(css.contains("--hl-bg: #fdf6e3"), "{css}");
    assert!(css.contains("--hl-bg: #002b36"), "{css}");
}

#[test]
fn only_the_configured_scheme_gets_a_media_block() {
    // "Only one theme configured": the other scheme keeps `Dark Factory` from `input.css`, so
    // the stylesheet overrides only the configured scheme (D7).
    let css = super::theme_css("Dark Factory", "Gruvbox Dark")
        .unwrap()
        .expect("stylesheet");
    assert!(!css.contains("not all and"), "{css}");
    assert!(
        css.contains("@media (prefers-color-scheme: dark) {"),
        "{css}"
    );

    let css = super::theme_css("Solarized Light", "Dark Factory")
        .unwrap()
        .expect("stylesheet");
    assert!(
        css.contains("@media not all and (prefers-color-scheme: dark) {"),
        "{css}"
    );
    assert!(
        !css.contains("@media (prefers-color-scheme: dark) {"),
        "{css}"
    );
}

#[test]
fn every_bundled_theme_sets_all_nine_variables() {
    // D7: every theme of `arborium` has a background, a text color and all seven class colors.
    for theme in arborium_theme::builtin::all() {
        assert!(
            theme.background.is_some(),
            "{} has no background",
            theme.name
        );
        assert!(
            theme.foreground.is_some(),
            "{} has no text color",
            theme.name
        );
        for class in crate::highlight::CLASSES {
            if matches!(class.slot, ThemeSlot::DiffAdd | ThemeSlot::DiffDelete) {
                continue;
            }
            let index = slot_to_highlight_index(class.slot).expect("a highlight index");
            let color = theme.style(index).and_then(|style| style.fg.as_ref());
            assert!(
                color.is_some(),
                "{} gives no color for {}",
                theme.name,
                class.name
            );
        }
        let css = super::variables_of(&theme);
        for variable in [
            "hl-bg",
            "hl-text",
            "hl-keyword",
            "hl-string",
            "hl-number",
            "hl-type",
            "hl-function",
            "hl-property",
            "hl-comment",
        ] {
            assert!(
                css.contains(&format!("--{variable}:")),
                "{} sets no --{variable}",
                theme.name
            );
        }
    }
}

#[test]
fn the_light_code_theme_does_not_apply_in_dark_mode() {
    let css = super::theme_css("GitHub Light", "GitHub Dark")
        .unwrap()
        .expect("stylesheet");

    // Every rule sits inside one of the two media blocks: track the brace depth.
    let mut depth = 0;
    let mut outside = String::new();
    for c in css.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ if depth == 0 => outside.push(c),
            _ => {}
        }
    }
    let blocks: Vec<&str> = outside
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        blocks,
        [
            "@media not all and (prefers-color-scheme: dark)",
            "@media (prefers-color-scheme: dark)"
        ],
        "no rule outside the media blocks: {css}"
    );
}

#[tokio::test]
async fn code_theme_route_serves_the_stylesheet_with_immutable_caching() {
    use axum::body::Body;
    use axum::http::{Request, header};
    use tower::ServiceExt;

    let theme = super::CodeTheme::new("GitHub Light", "GitHub Dark").unwrap();
    let url = theme.url().expect("a configured theme has a stylesheet");
    assert_eq!(url.len(), "/assets/code-theme.css?v=".len() + 8);
    let response = theme
        .routes()
        .oneshot(
            Request::get("/assets/code-theme.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/css; charset=utf-8"
    );
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(
        String::from_utf8(body.to_vec())
            .unwrap()
            .contains("--hl-bg")
    );
    // The hash follows the content.
    let other = super::CodeTheme::new("Solarized Light", "Solarized Dark").unwrap();
    assert_ne!(other.url(), theme.url());
}

#[tokio::test]
async fn the_default_themes_have_no_stylesheet_and_no_route() {
    // "no stylesheet and no link with the defaults" (D7): both defaults are `Dark Factory`,
    // whose colors are the `--hl-*` variables of `styles/input.css`.
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    let theme = super::CodeTheme::default();
    assert!(theme.url().is_none());
    let response = theme
        .routes()
        .oneshot(
            Request::get("/assets/code-theme.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
}

#[test]
fn unknown_theme_names_the_option_and_lists_the_valid_themes() {
    // "Typo in a theme name": the error names the option and lists the valid themes, `Dark
    // Factory` among them.
    let err = super::theme_css("GitHub Light", "Monokay")
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("web.codeTheme.dark") && err.contains("Monokay"),
        "{err}"
    );
    assert!(
        err.contains("Dark Factory") && err.contains("Solarized Dark"),
        "{err}"
    );
    let err = super::theme_css("Monokay", "GitHub Dark")
        .unwrap_err()
        .to_string();
    assert!(err.contains("web.codeTheme.light"), "{err}");
    // An old `syntect` name is no longer valid.
    let err = super::theme_css("Dark Factory", "InspiredGitHub")
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("web.codeTheme.dark") && err.contains("InspiredGitHub"),
        "{err}"
    );
}

/// The theme names a document lists on its `- Light:` / `- Dark:` lines, in backticks.
fn listed_themes(doc: &str, marker: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in doc.lines().filter(|line| line.starts_with(marker)) {
        names.extend(line.split('`').skip(1).step_by(2).map(str::to_owned));
    }
    names
}

#[test]
fn the_schema_and_both_documents_list_exactly_the_valid_theme_names() {
    // "Operator looks for a theme" (D7): the values schema, the configuration reference and the
    // chart README list every valid name of `web.codeTheme`, light and dark themes apart, so the
    // lists stay correct when `arborium` adds a theme.
    const SCHEMA: &str = include_str!("../../../../deploy/helm/dark-factory/values.schema.json");
    const CONFIGURATION: &str =
        include_str!("../../../../crates/df-agent-channel/docs/configuration.md");
    const CHART_README: &str = include_str!("../../../../deploy/helm/dark-factory/README.md");

    let themes = arborium_theme::builtin::all();
    let mut valid: Vec<&str> = std::iter::once(df_core::config::DARK_FACTORY_CODE_THEME)
        .chain(themes.iter().map(|theme| theme.name.as_str()))
        .collect();
    valid.sort_unstable();

    let schema: serde_json::Value = serde_json::from_str(SCHEMA).unwrap();
    let mut listed: Vec<&str> = schema["$defs"]["codeTheme"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    listed.sort_unstable();
    assert_eq!(listed, valid, "values.schema.json");

    for (name, doc) in [
        ("configuration reference", CONFIGURATION),
        ("chart README", CHART_README),
    ] {
        // `Dark Factory` has colors for each scheme and stands in both lists.
        let mut light = listed_themes(doc, "- Light:");
        let mut dark = listed_themes(doc, "- Dark:");
        let mut expected_light: Vec<&str> =
            std::iter::once(df_core::config::DARK_FACTORY_CODE_THEME)
                .chain(
                    themes
                        .iter()
                        .filter(|theme| !theme.is_dark)
                        .map(|t| t.name.as_str()),
                )
                .collect();
        let mut expected_dark: Vec<&str> =
            std::iter::once(df_core::config::DARK_FACTORY_CODE_THEME)
                .chain(
                    themes
                        .iter()
                        .filter(|theme| theme.is_dark)
                        .map(|t| t.name.as_str()),
                )
                .collect();
        light.sort_unstable();
        dark.sort_unstable();
        expected_light.sort_unstable();
        expected_dark.sort_unstable();
        assert_eq!(light, expected_light, "{name}: light themes");
        assert_eq!(dark, expected_dark, "{name}: dark themes");
    }
}

fn with_images(source: &str) -> String {
    let names = vec!["login.png".to_string()];
    render_with_images(
        source,
        &ImageArtifacts {
            task_key: "DF-21",
            names: &names,
        },
    )
    .into_string()
}

#[test]
fn an_image_of_the_same_task_is_shown_inline() {
    let out = with_images("![Login](login.png)");
    assert!(
        out.contains(
            r#"<img loading="lazy" src="/tasks/DF-21/artifacts/login.png/raw" alt="Login""#
        ),
        "{out}"
    );
}

#[test]
fn other_images_stay_links_with_artifact_rendering() {
    for source in [
        "![x](../DF-20/shot.png)",
        "![x](https://example.com/x.png)",
        "![x](other.png)",
        "![x](Login.png)",
        "![x](login%2Epng)",
        "![x](/tasks/DF-20/artifacts/login.png/raw)",
    ] {
        let out = with_images(source);
        assert!(!out.contains("<img"), "{source}: {out}");
        assert!(out.contains("<a rel="), "{source}: {out}");
    }
}

#[test]
fn render_still_turns_every_image_into_a_link() {
    let out = html("![Login](login.png)");
    assert!(
        !out.contains("<img") && out.contains(r#"href="login.png""#),
        "{out}"
    );
}

#[test]
fn text_is_highlighted_by_extension_or_escaped() {
    let rust = highlight_by_extension("rs", "fn main() {}").into_string();
    assert!(rust.contains("hl-"), "{rust}");
    let unknown = highlight_by_extension("zzz", "<b>x</b>").into_string();
    assert_eq!(
        unknown,
        r#"<pre class="hl-code"><code>&lt;b&gt;x&lt;/b&gt;</code></pre>"#
    );
    let markdown = highlight_by_extension("md", "# Title\n`code`").into_string();
    assert!(markdown.contains("hl-"), "{markdown}");
}

fn balanced(fragment: &str) -> bool {
    fragment.matches("<span").count() == fragment.matches("</span>").count()
}

#[test]
fn highlighted_lines_are_closed_fragments() {
    let text = "/* one\n   two\n   three */\nlet x = \"a<b\";\n";
    let lines = highlight_lines("rs", text, None, &Budget::default()).expect("rs is known");
    assert_eq!(lines.len(), 4);
    let html: Vec<String> = lines.into_iter().map(Markup::into_string).collect();
    for line in &html {
        assert!(balanced(line), "{line}");
        assert!(!line.contains('\n'), "{line}");
    }
    assert!(html[3].contains("a&lt;b"), "{}", html[3]);
}

#[test]
fn the_middle_line_of_a_block_comment_has_the_comment_class() {
    let lines = highlight_lines(
        "rs",
        "/* one\n   two\n   three */\n",
        None,
        &Budget::default(),
    )
    .expect("rs is known");
    let middle = lines[1].0.as_str();
    assert!(
        middle.contains(r#"class="hl-comment""#) && middle.contains("two"),
        "{middle}"
    );
}

#[test]
fn a_rust_keyword_has_the_keyword_class() {
    let lines =
        highlight_lines("rs", "let total = 0;\n", None, &Budget::default()).expect("rs is known");
    assert!(lines[0].0.contains("hl-keyword"), "{}", lines[0].0);
}

#[test]
fn an_unknown_extension_or_a_large_text_gives_no_lines() {
    assert!(highlight_lines("unknownext", "a\n", None, &Budget::default()).is_none());
    assert!(
        highlight_lines(
            "rs",
            &"let x = 1;\n".repeat(7_000),
            None,
            &Budget::default()
        )
        .is_none()
    );
}

/// Rust block comments nest: every blank line reopens all 100 comment scopes. The parts are
/// flat, so each line is still one closed fragment (D4).
fn nested_comments() -> String {
    "/*\n".repeat(100) + &"\n".repeat(60_000)
}

#[test]
fn a_text_whose_lines_reopen_many_scopes_still_gives_bounded_lines() {
    let text = nested_comments();
    assert!(text.len() <= 64 * 1024);

    let lines = highlight_lines("rs", &text, None, &Budget::default()).expect("rs is known");
    assert_eq!(lines.len(), 60_100);
    let html: usize = lines.iter().map(|line| line.0.len()).sum();
    assert!(html < 1024 * 1024, "{html}");
}

fn words(from: usize, to: usize) -> Emphasis {
    Emphasis {
        class: "w",
        lines: vec![std::iter::once(from..to).collect()],
    }
}

#[test]
fn a_range_outside_the_line_or_inside_a_character_gives_no_lines() {
    assert!(
        highlight_lines(
            "rs",
            "let x = 1;\n",
            Some(&words(4, 40)),
            &Budget::default()
        )
        .is_none()
    );
    assert!(
        highlight_lines("rs", "let ä = 1;\n", Some(&words(4, 5)), &Budget::default()).is_none()
    );
}

fn emphasised(text: &str, from: usize, to: usize) -> String {
    let lines = highlight_lines("rs", text, Some(&words(from, to)), &Budget::default())
        .expect("rs is known");
    let html = lines[0].0.clone();
    assert!(balanced(&html), "{html}");
    html
}

#[test]
fn an_emphasised_keyword_keeps_its_class() {
    let html = emphasised("let x = 1;\n", 0, 3);

    assert!(
        html.starts_with(r#"<span class="w"><span class="hl-keyword">let</span></span>"#),
        "{html}"
    );
}

#[test]
fn a_range_inside_a_string_keeps_the_string_open_around_it() {
    let html = emphasised("let s = \"abc\";\n", 10, 11);

    // The string part is closed before the emphasis, reopened inside it and around the rest.
    assert!(
        html.contains(r#"<span class="w"><span class="hl-string">b</span></span>"#),
        "{html}"
    );
}

#[test]
fn a_range_across_a_scope_boundary_stays_balanced_and_keeps_the_text() {
    let html = emphasised("let s = \"abc\";\n", 8, 12);

    assert_eq!(html.matches(r#"<span class="w">"#).count(), 1, "{html}");
    let text: String = html
        .split('<')
        .map(|part| part.split_once('>').map_or("", |(_, text)| text))
        .collect();
    assert_eq!(text, "let s = &quot;abc&quot;;", "{html}");
}

#[test]
fn a_changed_word_with_markup_characters_is_escaped_inside_the_range() {
    let lines = highlight_lines("rs", "a < b;\n", Some(&words(2, 3)), &Budget::default())
        .expect("rs is known");

    let html = &lines[0].0;
    assert!(balanced(html), "{html}");
    assert!(
        html.contains(r#"<span class="w">"#) && html.contains("&lt;"),
        "{html}"
    );
    assert!(!html.contains("< b"), "{html}");
}

fn typed(source: &str) -> String {
    render_with_hard_breaks(source).into_string()
}

#[test]
fn a_single_newline_becomes_a_line_break_only_with_hard_breaks() {
    let out = typed("first\nsecond");
    assert!(out.contains("first<br />\nsecond"), "{out}");
    assert!(!html("first\nsecond").contains("<br"));
}

#[test]
fn several_blank_lines_are_one_paragraph_break() {
    let out = typed("a\n\n\n\nb");
    assert_eq!(out.matches("<p>").count(), 2, "{out}");
    assert!(!out.contains("<br"), "{out}");
}

#[test]
fn hard_breaks_keep_the_untrusted_input_rules() {
    let out = typed("<b>x</b> [click](javascript:alert(1)) ![logo](https://example.com/l.png)");
    assert!(
        out.contains("&lt;b&gt;x&lt;/b&gt;") && !out.contains("<b>"),
        "{out}"
    );
    assert!(!out.contains("javascript:"), "{out}");
    assert!(
        !out.contains("<img") && out.contains(r#"href="https://example.com/l.png""#),
        "{out}"
    );
    assert!(
        out.contains(r#"<a rel="noopener noreferrer nofollow" href=""#),
        "{out}"
    );
}

#[test]
fn a_table_is_rendered_as_a_table() {
    let out = html("| a | b |\n|---|---|\n| 1 | <b>2</b> |\n");
    assert!(
        out.contains("<table>") && out.contains("<th>a</th>") && out.contains("<td>1</td>"),
        "{out}"
    );
    assert!(
        out.contains("&lt;b&gt;2&lt;/b&gt;") && !out.contains("<b>"),
        "{out}"
    );
}

#[test]
fn strikethrough_is_rendered() {
    assert!(html("~~gone~~").contains("<del>gone</del>"));
}

#[test]
fn a_bare_url_becomes_a_link_with_rel() {
    let out = html("see https://example.com/x now");
    assert!(
        out.contains(r#"<a rel="noopener noreferrer nofollow" href="https://example.com/x""#),
        "{out}"
    );
}

#[test]
fn a_bare_javascript_url_stays_text() {
    let out = html("see javascript:alert(1) now");
    assert!(!out.contains("<a "), "{out}");
}

#[test]
fn the_default_themes_are_dark_factory_with_no_stylesheet() {
    // "Default themes" (D7): both defaults are `Dark Factory`, whose colors are the `--hl-*`
    // variables of `styles/input.css`; there is no code theme stylesheet to override them. The
    // editor's headings carry `hl-function` (`editor/markdown-editor.ts`).
    let theme = super::CodeTheme::default();
    assert!(theme.url().is_none());
    assert!(theme.css.is_none());

    let css = include_str!("../../styles/input.css");
    let dark = css
        .split("@media (prefers-color-scheme: dark)")
        .nth(1)
        .expect("dark theme block in styles/input.css");
    for (variable, light, dark_value) in [
        ("hl-bg", "#ffffff", "#292524"),
        ("hl-text", "#1c1917", "#f5f5f4"),
        ("hl-keyword", "#701a75", "#f0abfc"),
        ("hl-string", "#14532d", "#86efac"),
        ("hl-number", "#7c2d12", "#fdba74"),
        ("hl-type", "#134e4a", "#5eead4"),
        ("hl-function", "#1e3a8a", "#93c5fd"),
        ("hl-property", "#0c4a6e", "#bae6fd"),
        ("hl-comment", "#44403c", "#d6d3d1"),
    ] {
        assert!(
            css.contains(&format!("--{variable}: {light};")),
            "--{variable} light"
        );
        assert!(
            dark.contains(&format!("--{variable}: {dark_value};")),
            "--{variable} dark"
        );
    }
}

#[test]
fn a_task_list_shows_disabled_checkboxes_and_still_escapes_html() {
    let out = html("- [x] done <script>alert(1)</script>\n- [ ] open\n");
    assert!(out.contains(r#"type="checkbox""#), "{out}");
    assert!(out.contains("disabled"), "{out}");
    assert!(!out.contains("<script>"), "{out}");
}
