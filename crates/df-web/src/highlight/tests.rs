//! Tests of the highlight module (tasks 2.1 to 2.3 of the change `arborium-highlighting`).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{Budget, LANGUAGES, Part, find, language_names, parts, preload, to_html};

/// The parts of one text with the default budget (D4); every call is one text.
fn highlighted(token: &str, text: &str) -> Option<Vec<Part>> {
    parts(token, text, &Budget::default())
}

#[test]
fn every_language_of_the_table_loads() {
    for entry in LANGUAGES {
        assert!(
            entry.grammar.as_ref().is_some(),
            "{} does not load",
            entry.name
        );
    }
}

#[test]
fn names_and_aliases_are_unique() {
    // Lookup is case insensitive, so uniqueness is too.
    let mut seen = HashSet::new();
    for entry in LANGUAGES {
        assert!(
            seen.insert(entry.name.to_ascii_lowercase()),
            "double name {}",
            entry.name
        );
        for alias in entry.aliases {
            assert!(
                seen.insert(alias.to_ascii_lowercase()),
                "double alias {alias}"
            );
        }
    }
}

#[test]
fn every_name_and_alias_finds_its_entry() {
    for entry in LANGUAGES {
        assert!(std::ptr::eq(
            find(entry.name).expect("name resolves"),
            entry
        ));
        for alias in entry.aliases {
            assert!(
                std::ptr::eq(find(alias).expect("alias resolves"), entry),
                "{alias} does not resolve to {}",
                entry.name
            );
        }
    }
}

#[test]
fn an_unknown_preload_name_fails_naming_the_option_and_the_valid_names() {
    // "Typo in a language name" (D5): an unknown name is an error that names the option, the
    // name and the valid names.
    let err = preload(&["pyton".to_string()]).unwrap_err().to_string();
    assert!(err.contains("web.preloadCodeLanguages"), "{err}");
    assert!(err.contains("pyton"), "{err}");
    assert!(err.contains("rust"), "{err}");
}

#[test]
fn preload_accepts_the_default_set_an_operator_set_and_every_listed_name() {
    // The default set, an operator's own set ("Language of the operator's domain"), an empty
    // list and every listed name are accepted. That an alias and any case resolve like a fence
    // tag and load their language is asserted by the test binary of its own,
    // `tests/preload_aliases.rs`, which observes what loads.
    preload(&["bash".to_string(), "python".to_string()]).unwrap();
    preload(&["rust".to_string(), "sql".to_string()]).unwrap();
    preload(&[]).unwrap();
    let names: Vec<String> = language_names()
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    preload(&names).unwrap();
}

#[test]
fn an_alias_and_any_case_resolve_to_the_same_entry() {
    // "Extension as language": a fence tagged `rs` is highlighted like one tagged `rust`.
    let rust = find("rust").expect("rust is a name");
    assert!(std::ptr::eq(find("rs").expect("rs is an alias"), rust));
    assert!(std::ptr::eq(find("RS").expect("lookup ignores case"), rust));
}

#[test]
fn the_ts_alias_and_the_toml_name_resolve_and_load() {
    // "TypeScript and TOML": a fence tagged `ts` and one tagged `toml` both find their language.
    let ts = find("ts").expect("ts is an alias");
    let toml = find("toml").expect("toml is a name");
    assert_eq!(ts.name, "typescript");
    assert_eq!(toml.name, "toml");
    assert!(ts.grammar.as_ref().is_some(), "typescript loads");
    assert!(toml.grammar.as_ref().is_some(), "toml loads");
}

#[test]
fn an_unknown_name_resolves_to_no_entry() {
    // "Unknown language" and "Language without support": no entry, no error.
    assert!(find("no-such-language").is_none());
    assert!(find("lua").is_none());
    assert!(find("").is_none());
}

#[test]
fn only_php_is_parsed_with_an_opening_tag_in_front() {
    // D3: PHP text without `<?php` is parsed with the tag in front; no other language has one.
    let php = find("php").expect("php is in the table");
    assert_eq!(php.opening_tag(), Some("<?php "));
    for entry in LANGUAGES {
        if !std::ptr::eq(entry, php) {
            assert_eq!(
                entry.opening_tag(),
                None,
                "{} has an opening tag",
                entry.name
            );
        }
    }
}

#[test]
fn first_use_on_several_threads_loads_one_grammar() {
    // "First use on several pages at once": threads that need Go at the same time wait for the
    // one that loads it, and all of them get the same single grammar.
    let entry = find("go").expect("go is in the table");
    let handles: Vec<_> = (0..8)
        .map(|_| std::thread::spawn(move || entry.grammar.as_ref().expect("go loads")))
        .collect();
    let grammars: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().expect("thread joins"))
        .collect();
    let first = grammars[0];
    assert!(
        grammars.iter().all(|grammar| std::ptr::eq(first, *grammar)),
        "go was loaded more than once"
    );
}

/// The nine classes of D7; a part never carries another class.
const CLASSES: [&str; 9] = [
    "hl-keyword",
    "hl-string",
    "hl-number",
    "hl-type",
    "hl-function",
    "hl-property",
    "hl-comment",
    "hl-added",
    "hl-removed",
];

/// The class of the part that covers the first occurrence of `needle` in `text`.
fn class_of<'a>(parts: &'a [Part], text: &str, needle: &str) -> Option<&'a str> {
    let start = text.find(needle)?;
    let end = start + needle.len();
    parts
        .iter()
        .find(|part| part.start <= start && end <= part.end)
        .map(|part| part.class)
}

/// The visible text of the HTML of `to_html`: everything outside the tags. Escaped text never
/// contains a raw `<`, so every `<` opens a tag that ends at the next `>`.
fn visible(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars();
    while let Some(c) = chars.next() {
        if c == '<' {
            for c in chars.by_ref() {
                if c == '>' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The parts are flat, sorted, non-empty and inside the text, carry only the nine classes, and
/// the HTML shows the whole text (escaped), nothing added and nothing lost.
fn assert_whole_text(text: &str, parts: &[Part]) {
    for part in parts {
        assert!(part.start < part.end, "empty part: {part:?}");
        assert!(part.end <= text.len(), "part outside the text: {part:?}");
        assert!(
            CLASSES.contains(&part.class),
            "unexpected class {}",
            part.class
        );
    }
    for pair in parts.windows(2) {
        assert!(pair[0].end <= pair[1].start, "parts overlap: {pair:?}");
    }
    assert_eq!(
        visible(&to_html(text, parts)),
        arborium_highlight::html_escape(text),
        "the HTML lost or added text"
    );
}

#[test]
fn rust_sample_has_keyword_type_property_comment_string_number_and_function_classes() {
    let text = "#[derive(Debug)]\npub struct Session {\n    // a comment\n    cents: u32,\n}\nfn main() {\n    let s = \"x\";\n    let n = 42;\n    debug!(\"{s}\");\n    s.round();\n}\n";
    let parts = highlighted("rust", text).expect("rust is known");
    assert!(!parts.is_empty());
    assert_eq!(class_of(&parts, text, "struct"), Some("hl-keyword"));
    assert_eq!(class_of(&parts, text, "let"), Some("hl-keyword"));
    assert_eq!(class_of(&parts, text, "Session"), Some("hl-type"));
    assert_eq!(class_of(&parts, text, "u32"), Some("hl-type"));
    assert_eq!(class_of(&parts, text, "cents"), Some("hl-property"));
    assert_eq!(
        class_of(&parts, text, "#[derive(Debug)]"),
        Some("hl-property")
    );
    assert_eq!(class_of(&parts, text, "// a comment"), Some("hl-comment"));
    assert_eq!(class_of(&parts, text, "\"x\""), Some("hl-string"));
    assert_eq!(class_of(&parts, text, "42"), Some("hl-number"));
    assert_eq!(class_of(&parts, text, "main"), Some("hl-function"));
    assert_eq!(class_of(&parts, text, "debug"), Some("hl-function"));
    assert_eq!(class_of(&parts, text, "round"), Some("hl-function"));
    assert_whole_text(text, &parts);
}

#[test]
fn json_sample_has_string_and_number_classes() {
    let text = "{\"a\": 1, \"b\": \"x\", \"c\": true}\n";
    let parts = highlighted("json", text).expect("json is known");
    assert_eq!(class_of(&parts, text, "\"a\""), Some("hl-string"));
    assert_eq!(class_of(&parts, text, "1"), Some("hl-number"));
    assert_eq!(class_of(&parts, text, "\"x\""), Some("hl-string"));
    assert_eq!(class_of(&parts, text, "true"), Some("hl-number"));
    assert_whole_text(text, &parts);
}

#[test]
fn bash_sample_has_comment_function_and_string_classes() {
    let text = "#!/bin/sh\necho \"hello\" # comment\nls -la /tmp\n";
    let parts = highlighted("bash", text).expect("bash is known");
    assert_eq!(class_of(&parts, text, "#!/bin/sh"), Some("hl-comment"));
    assert_eq!(class_of(&parts, text, "echo"), Some("hl-function"));
    assert_eq!(class_of(&parts, text, "\"hello\""), Some("hl-string"));
    assert_eq!(class_of(&parts, text, "# comment"), Some("hl-comment"));
    assert_whole_text(text, &parts);
}

#[test]
fn markdown_sample_has_function_and_keyword_classes() {
    let text =
        "# Title\n\nSome `code` and a [link](https://example.com).\n\n```rust\nfn main() {}\n```\n";
    let parts = highlighted("markdown", text).expect("markdown is known");
    assert_eq!(class_of(&parts, text, "Title"), Some("hl-function"));
    // The fence content is injected as Rust (D1: injected languages, 3 levels deep).
    assert_eq!(class_of(&parts, text, "fn"), Some("hl-keyword"));
    assert_eq!(class_of(&parts, text, "main"), Some("hl-function"));
    assert_whole_text(text, &parts);
}

#[test]
fn css_and_javascript_inside_html_are_highlighted() {
    // D1: CSS and JavaScript in HTML are injected languages.
    let text = "<html><style>body { color: red; }</style><script>let x = 1;</script></html>\n";
    let parts = highlighted("html", text).expect("html is known");
    assert_eq!(class_of(&parts, text, "html"), Some("hl-keyword"));
    assert_eq!(class_of(&parts, text, "body"), Some("hl-keyword"));
    assert_eq!(class_of(&parts, text, "color"), Some("hl-property"));
    assert_eq!(class_of(&parts, text, "let"), Some("hl-keyword"));
    assert_eq!(class_of(&parts, text, "1"), Some("hl-number"));
    assert_whole_text(text, &parts);
}

#[test]
fn markup_inside_code_is_escaped() {
    // "Markup inside code": a fence tagged `html` with `<script>alert(1)</script>` shows the
    // code as text; no script runs.
    let text = "<script>alert(1)</script>\n";
    let parts = highlighted("html", text).expect("html is known");
    let html = to_html(text, &parts);
    assert!(!html.contains("<script"), "a raw script tag: {html}");
    assert!(html.contains("&lt;"), "the markup is not escaped: {html}");
    assert_eq!(class_of(&parts, text, "script"), Some("hl-keyword"));
    assert_eq!(class_of(&parts, text, "alert"), Some("hl-function"));
    assert_whole_text(text, &parts);
}

#[test]
fn html_of_64_kib_of_brackets_stays_bounded() {
    // D4: colored parts are flat, so 64 KiB cannot grow to 300 MB of HTML as the old per-line
    // rendering did. With the default budget the input times out and stays plain; a text with
    // many parts bounds the HTML the same way. 1 MiB is 16× the input, an eighth of the old
    // 8 MiB limit.
    let text = "[".repeat(64 * 1024);
    let plain = parts("yaml", &text, &Budget::default()).unwrap_or_default();
    let html = to_html(&text, &plain);
    assert!(
        html.len() <= 1024 * 1024,
        "the HTML grew to {} bytes",
        html.len()
    );
    assert_whole_text(&text, &plain);

    // Many small parts: every line colors `let` and `1`, so the tags add up.
    let text = "let x = 1;\n".repeat(5_000);
    let colored = highlighted("rust", &text).expect("rust is known");
    assert!(colored.len() > 5_000, "many parts: {}", colored.len());
    let html = to_html(&text, &colored);
    assert!(
        html.len() <= 1024 * 1024,
        "the HTML grew to {} bytes",
        html.len()
    );
    assert_whole_text(&text, &colored);
}

#[test]
fn php_without_the_opening_tag_shows_the_string_color() {
    // "PHP without the opening tag": `$total = "0";` without `<?php` — `"0"` has the string
    // color and the text shows no added tag (D3).
    let text = "$total = \"0\";\n";
    let parts = highlighted("php", text).expect("php is known");
    assert_eq!(class_of(&parts, text, "\"0\""), Some("hl-string"));
    assert_whole_text(text, &parts);
}

#[test]
fn php_with_the_opening_tag_is_parsed_as_it_is() {
    let text = "<?php $total = \"0\";\n";
    let parts = highlighted("php", text).expect("php is known");
    assert_eq!(class_of(&parts, text, "\"0\""), Some("hl-string"));
    assert_whole_text(text, &parts);
}

#[test]
fn php_without_the_opening_tag_colors_a_string_holding_an_xml_declaration() {
    // Tagless PHP whose string holds `<?xml ... ?>`: the `<?` inside the string is not an
    // opening tag, so the text is parsed with the tag in front and the string is colored (D3).
    let text = "$xml = \"<?xml version='1.0'?>\";\n";
    let parts = highlighted("php", text).expect("php is known");
    assert_eq!(
        class_of(&parts, text, "\"<?xml version='1.0'?>\""),
        Some("hl-string")
    );
    assert_whole_text(text, &parts);
}

#[test]
fn extension_as_language_highlights_the_same() {
    // "Extension as language": a fence tagged `rs` is highlighted like one tagged `rust`.
    let text = "fn main() { let x = 1; }\n";
    assert_eq!(highlighted("rs", text), highlighted("rust", text));
}

#[test]
fn typescript_and_toml_are_highlighted() {
    // "TypeScript and TOML": a fence tagged `ts` and one tagged `toml` are both highlighted.
    let ts = "const x: number = 1;\n";
    let ts_parts = highlighted("ts", ts).expect("ts is known");
    assert!(!ts_parts.is_empty(), "typescript is highlighted");
    assert_eq!(class_of(&ts_parts, ts, "const"), Some("hl-keyword"));
    assert_whole_text(ts, &ts_parts);

    let toml = "[package]\nname = \"df\"\n";
    let toml_parts = highlighted("toml", toml).expect("toml is known");
    assert!(!toml_parts.is_empty(), "toml is highlighted");
    assert_eq!(class_of(&toml_parts, toml, "name"), Some("hl-property"));
    assert_eq!(class_of(&toml_parts, toml, "\"df\""), Some("hl-string"));
    assert_whole_text(toml, &toml_parts);
}

#[test]
fn unknown_language_and_oversized_text_give_no_parts() {
    // "Unknown language", "Language without support" and "Oversized block".
    assert!(highlighted("no-such-language", "fn main() {}").is_none());
    assert!(highlighted("lua", "print(1)").is_none());
    let big = "let x = 1;\n".repeat(7_000);
    assert!(highlighted("rust", &big).is_none());
}

#[test]
fn first_use_on_several_threads_highlights_every_page() {
    // "First use on several pages at once": both pages show the fence highlighted.
    let text = "package main\n\nfunc main() {}\n";
    let handles: Vec<_> = (0..8)
        .map(|_| std::thread::spawn(move || highlighted("go", text)))
        .collect();
    let results: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().expect("thread joins"))
        .collect();
    let first = results[0].as_ref().expect("go is highlighted");
    assert!(!first.is_empty());
    for result in &results {
        assert_eq!(result.as_ref(), Some(first));
    }
}

#[test]
fn deeply_nested_code_stops_at_the_limit() {
    // "Deeply nested code": a yaml fence with 64 KiB of `[` takes seconds without a limit; with
    // the limit the fence stays plain, whole, and fast.
    let text = "[".repeat(64 * 1024);
    let budget = Budget::new(Duration::from_millis(50));
    let start = Instant::now();
    let parts = parts("yaml", &text, &budget);
    let elapsed = start.elapsed();
    assert!(parts.is_none(), "the fence did not finish and stays plain");
    assert!(
        elapsed < Duration::from_secs(5),
        "the limit stopped late: {elapsed:?}"
    );
    assert_eq!(visible(&to_html(&text, &parts.unwrap_or_default())), text);
}

#[test]
fn nesting_that_brackets_do_not_show_stops_at_the_limit() {
    // "Nesting that brackets do not show": an artifact of 64 KiB of `*` in Markdown.
    let text = "*".repeat(64 * 1024);
    let budget = Budget::new(Duration::from_millis(50));
    let start = Instant::now();
    let parts = parts("markdown", &text, &budget);
    let elapsed = start.elapsed();
    assert!(parts.is_none(), "the text did not finish and stays plain");
    assert!(
        elapsed < Duration::from_secs(5),
        "the limit stopped late: {elapsed:?}"
    );
    assert_eq!(visible(&to_html(&text, &parts.unwrap_or_default())), text);
}

#[test]
fn several_difficult_fences_share_one_budget() {
    // "Several difficult fences": ten rust fences of 64 KiB of `(` share one budget (D4: one
    // text is a Markdown text with all its fences). The first runs out of time, the rest see
    // the exhausted budget and stay plain at once.
    let text = "(".repeat(64 * 1024);
    let budget = Budget::new(Duration::from_millis(100));
    let start = Instant::now();
    let results: Vec<_> = (0..10).map(|_| parts("rust", &text, &budget)).collect();
    let elapsed = start.elapsed();
    assert!(
        results.iter().all(Option::is_none),
        "every fence stays plain"
    );
    assert!(budget.exhausted(), "the budget is used up");
    assert!(
        elapsed < Duration::from_secs(5),
        "the fences took too long: {elapsed:?}"
    );
    for result in &results {
        assert_eq!(
            visible(&to_html(&text, &result.clone().unwrap_or_default())),
            text
        );
    }
}

#[test]
fn an_exhausted_budget_gives_no_parts() {
    // A budget that is already used up gives no parts, so everything after a fence that did
    // not finish stays plain (D4).
    let budget = Budget::new(Duration::ZERO);
    assert!(budget.exhausted());
    let text = "fn main() { let x = 1; }\n";
    assert!(parts("rust", text, &budget).is_none());
    assert_eq!(
        visible(&to_html(text, &[])),
        arborium_highlight::html_escape(text)
    );
}

#[test]
fn deep_nesting_in_a_short_text_keeps_the_text() {
    // "Deep nesting in a short text": 255 times `> ` (the input of design D2 that stopped the
    // unpatched grammar) — the text is shown and nothing stops.
    let text = "> ".repeat(255);
    let parts = highlighted("markdown", &text).expect("markdown is known");
    assert_whole_text(&text, &parts);
}

#[test]
fn php_heredoc_keeps_the_text() {
    // "PHP heredoc": a heredoc that is opened and closed (the input of design D2 that stopped
    // the unpatched grammar) — the text is shown and nothing stops.
    let text = "<?php\n$s = <<<EOT\na\nEOT;\n";
    let parts = highlighted("php", text).expect("php is known");
    assert_whole_text(text, &parts);
}

#[test]
fn diff_fence_marks_added_and_removed_lines() {
    // D7: the diff grammar captures an added line as a string and a removed line as a keyword;
    // for the language `diff` only, the table maps these two to hl-added and hl-removed.
    let text = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-let a = 1;\n+let a = 2;\n";
    let parts = highlighted("diff", text).expect("diff is known");
    assert_eq!(class_of(&parts, text, "-let a = 1;"), Some("hl-removed"));
    assert_eq!(class_of(&parts, text, "+let a = 2;"), Some("hl-added"));
    assert_whole_text(text, &parts);
}

/// The language names a document lists on its `- Languages:` line, in backticks.
fn listed_languages(doc: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in doc.lines().filter(|line| line.starts_with("- Languages:")) {
        names.extend(line.split('`').skip(1).step_by(2).map(str::to_owned));
    }
    names
}

#[test]
fn the_schema_lists_every_accepted_name_and_the_documents_the_canonical_ones() {
    // The values schema lists every name `web.preloadCodeLanguages` accepts (the canonical
    // names and their aliases, lower case; the binary also accepts any case), the configuration
    // reference and the chart README list the canonical names, so the lists stay correct when
    // the language table changes.
    const SCHEMA: &str = include_str!("../../../../deploy/helm/dark-factory/values.schema.json");
    const CONFIGURATION: &str =
        include_str!("../../../../crates/df-agent-channel/docs/configuration.md");
    const CHART_README: &str = include_str!("../../../../deploy/helm/dark-factory/README.md");

    let accepted = language_names();

    let schema: serde_json::Value = serde_json::from_str(SCHEMA).unwrap();
    let mut listed: Vec<&str> = schema["$defs"]["codeLanguage"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    listed.sort_unstable();
    assert_eq!(listed, accepted, "values.schema.json");

    let mut canonical: Vec<&str> = LANGUAGES.iter().map(|entry| entry.name).collect();
    canonical.sort_unstable();
    for (name, doc) in [
        ("configuration reference", CONFIGURATION),
        ("chart README", CHART_README),
    ] {
        let mut listed = listed_languages(doc);
        listed.sort_unstable();
        assert_eq!(listed, canonical, "{name}");
    }
}
