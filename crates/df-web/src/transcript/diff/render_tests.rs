//! The opened details of an edit tool call with diffs.

use crate::components::transcript::{ToolPanel, ToolRow, ToolStatus, tool_row};
use crate::transcript::tool::blocks;
use crate::transcript::{ToolContent, ToolItem};

fn diff(path: &str, old: Option<&str>, new: &str, truncated: bool) -> ToolContent {
    ToolContent::Diff {
        path: path.to_owned(),
        old: old.map(str::to_owned),
        new: new.to_owned(),
        truncated,
    }
}

fn opened(raw_input: &str, content: Vec<ToolContent>) -> String {
    let tool = ToolItem {
        title: "Edit".to_owned(),
        kind: "edit".to_owned(),
        status: ToolStatus::Completed,
        content,
        raw_input: raw_input.to_owned(),
        ..ToolItem::default()
    };
    let blocks = blocks(&tool);
    tool_row(&ToolRow {
        id: "ev-1",
        title: &tool.title,
        kind: &tool.kind,
        status: tool.status,
        panel: ToolPanel::Content {
            locations: &[],
            blocks: &blocks,
            truncated: false,
        },
    })
    .into_string()
}

#[test]
fn a_diff_is_a_block_with_path_new_file_badge_counts_markers_and_tints() {
    let html = opened(
        "",
        vec![
            // Lower-case identifiers stay plain in the TypeScript grammar, so the markers and
            // tints are what this test checks, not a highlight class.
            diff("src/cart/total.ts", Some("a\nb\nc"), "a\nbb\nc", false),
            diff("docs/setup.md", None, "x\ny\nz\n", false),
        ],
    );

    assert!(html.contains("src/cart/total.ts"), "{html}");
    assert!(
        html.contains(r#"aria-label="1 line added, 1 removed""#),
        "{html}"
    );
    assert!(
        html.contains(r#"aria-label="3 lines added, 0 removed""#),
        "{html}"
    );
    assert_eq!(html.matches("New file").count(), 1, "{html}");
    assert!(
        html.contains(r#"<span class="font-bold">-</span> b"#),
        "{html}"
    );
    assert!(
        html.contains(r#"<span class="font-bold">+</span> bb"#),
        "{html}"
    );
    // One removed line, one added line, three added lines of the new file; context lines have none.
    assert_eq!(html.matches("diff-del").count(), 1, "{html}");
    assert_eq!(html.matches("diff-add").count(), 4, "{html}");
    assert!(!html.contains(">Diff<"), "{html}");
}

#[test]
fn a_rust_diff_highlights_keywords() {
    let html = opened(
        "",
        vec![diff("src/money.rs", None, "let total = 0;\n", false)],
    );

    assert!(html.contains("hl-keyword"), "{html}");
}

#[test]
fn removed_and_added_lines_inside_a_block_comment_are_comments() {
    let html = opened(
        "",
        vec![diff(
            "src/lib.rs",
            Some("/* one\n   two\n   three */\n"),
            "/* one\n   TWO\n   three */\n",
            false,
        )],
    );

    for text in ["two", "TWO"] {
        let line = &html[html.find(&format!("hl-comment\">   {text}")).expect(text)..];
        assert!(line.starts_with("hl-comment"), "{text}");
    }
}

#[test]
fn a_changed_word_is_wrapped_and_keeps_its_syntax_class() {
    let html = opened(
        "",
        vec![diff(
            "src/money.rs",
            Some("let total = 0;\n"),
            "let total = 1;\n",
            false,
        )],
    );

    assert!(html.contains("diff-del-word"), "{html}");
    assert!(html.contains("diff-add-word"), "{html}");
    assert!(
        html.contains(r#"<span class="diff-add-word"><span class="hl-number">1</span></span>"#),
        "{html}"
    );
    assert!(html.contains(r#"hl-keyword">let</span>"#), "{html}");
}

#[test]
fn a_changed_word_of_an_unknown_extension_is_wrapped_and_escaped() {
    let html = opened(
        "",
        vec![diff(
            "data/notes.unknownext",
            Some("a <b> c\n"),
            "a <i> c\n",
            false,
        )],
    );

    assert!(
        html.contains(r#"<span class="diff-del-word">b</span>"#)
            && html.contains(r#"<span class="diff-add-word">i</span>"#),
        "{html}"
    );
    assert!(html.contains("&lt;<span"), "{html}");
}

#[test]
fn a_text_whose_lines_reopen_many_scopes_still_shows_bounded_rows() {
    let old = "/*\n".repeat(100) + &"\n".repeat(60_000);
    let html = opened(
        "",
        vec![diff(
            "src/nested.rs",
            Some(&old),
            &(old.clone() + "x\n"),
            false,
        )],
    );

    // The parts are flat (D4): every line is one closed fragment, however many comment scopes it
    // reopens, so the rows are highlighted and the HTML stays bounded.
    assert!(
        html.contains("diff-add") && html.contains("hl-comment"),
        "{html}"
    );
    assert!(html.len() < 4 * 1024 * 1024, "{} bytes", html.len());
}

#[test]
fn a_changed_number_in_a_plain_line_is_emphasised() {
    let html = opened(
        "",
        vec![diff(
            "data/notes.unknownext",
            Some("count 3\n"),
            "count 4\n",
            false,
        )],
    );

    assert!(
        html.contains(r#"count <span class="diff-del-word">3</span>"#)
            && html.contains(r#"count <span class="diff-add-word">4</span>"#),
        "{html}"
    );
}

#[test]
fn a_rewritten_line_has_no_word_emphasis_in_the_html() {
    let html = opened(
        "",
        vec![diff(
            "src/money.rs",
            Some("let total = 0;\n"),
            "return sum(items.map(round));\n",
            false,
        )],
    );

    assert!(
        html.contains("diff-del") && html.contains("diff-add") && !html.contains("-word"),
        "{html}"
    );
}

#[test]
fn a_line_without_a_partner_has_no_word_emphasis() {
    let html = opened(
        "",
        vec![diff(
            "data/notes.unknownext",
            Some("a\n"),
            "a\nb c\n",
            false,
        )],
    );

    assert!(!html.contains("-word"), "{html}");
}

#[test]
fn an_unknown_extension_shows_lines_without_highlight_spans() {
    let html = opened(
        "",
        vec![diff("data/notes.unknownext", None, "let x = 1;\n", false)],
    );

    assert!(
        html.contains("diff-add") && html.contains("let x = 1;"),
        "{html}"
    );
    assert!(!html.contains("<span class=\"hl-"), "{html}");
}

#[test]
fn a_script_in_a_diff_is_shown_literally_as_an_added_line() {
    let html = opened(
        "",
        vec![diff(
            "a.txt",
            Some("a"),
            "a\n<script>alert(1)</script>\n",
            false,
        )],
    );

    assert!(!html.contains("<script>"), "{html}");
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
    assert!(html.contains("diff-add"), "{html}");
}

#[test]
fn a_shortened_diff_and_a_too_large_diff_carry_their_notes() {
    let html = opened(
        "",
        vec![
            diff("src/cart/cart.ts", Some("a\nb"), "a\nB", true),
            diff("src/generated/schema.ts", Some(""), "", true),
        ],
    );

    assert!(
        html.contains("Shortened: parts of the file are not shown"),
        "{html}"
    );
    assert!(html.contains("This change is too large to show"), "{html}");
    assert!(html.contains("src/generated/schema.ts"), "{html}");
}

#[test]
fn consecutive_diffs_of_a_path_where_one_is_too_large_show_that_in_the_block() {
    let html = opened(
        "",
        vec![
            diff("src/money.rs", Some("a\nb"), "a\nB", false),
            diff("src/money.rs", Some(""), "", true),
        ],
    );

    assert_eq!(html.matches(r#"role="group""#).count(), 1, "{html}");
    assert!(
        html.contains("Part of this change is too large to show"),
        "{html}"
    );
}

#[test]
fn an_edit_without_a_diff_shows_input_and_output_and_no_diff_block() {
    let html = opened(
        r#"{"path":"src/money.rs"}"#,
        vec![ToolContent::Text("derive(Deserialize) added".to_owned())],
    );

    assert!(html.contains("Input") && html.contains("Output"), "{html}");
    assert!(html.contains("derive(Deserialize) added"), "{html}");
    assert!(
        !html.contains("diff-") && !html.contains("unchanged"),
        "{html}"
    );
}
