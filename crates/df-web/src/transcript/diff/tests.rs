use std::fmt::Write as _;
use std::time::Duration;

use super::{Part, diff_block, diff_block_with_limit};
use crate::components::transcript::{DiffBlock, DiffLine, DiffNote, DiffRow, LineKind};

fn part<'a>(path: &'a str, old: Option<&'a str>, new: &'a str) -> Part<'a> {
    Part {
        path,
        old,
        new,
        truncated: false,
    }
}

/// The rows as text: `+ x`, `- x`, `  x` and `⋯ n` / `⋯` for gaps.
fn rows(block: &DiffBlock) -> Vec<String> {
    block
        .rows
        .iter()
        .map(|row| match row {
            DiffRow::Line(line) => {
                let marker = match line.kind {
                    LineKind::Added => '+',
                    LineKind::Removed => '-',
                    LineKind::Context => ' ',
                };
                format!("{marker} {}", line.text)
            }
            DiffRow::Gap(Some(n)) => format!("\u{22EF} {n}"),
            DiffRow::Gap(None) => "\u{22EF}".to_owned(),
        })
        .collect()
}

fn numbered(count: usize) -> String {
    (1..=count).fold(String::new(), |mut text, i| {
        writeln!(text, "l{i}").expect("writing to a String cannot fail");
        text
    })
}

#[test]
fn a_change_shows_three_unchanged_lines_around_it() {
    let block = diff_block(&[part(
        "src/cart/total.ts",
        Some("a\nb\nc\nd\ne\nf\ng\nh\ni"),
        "a\nb\nc\nd\nE\nf\ng\nh\ni",
    )]);

    assert_eq!(
        rows(&block),
        ["  b", "  c", "  d", "- e", "+ E", "  f", "  g", "  h"]
    );
    assert_eq!((block.added, block.removed), (1, 1));
    assert!(!block.new_file && block.note.is_none());
}

#[test]
fn two_changes_far_apart_have_a_gap_row_with_the_count() {
    let old = numbered(25);
    let new = old.replace("l2\n", "X2\n").replace("l20\n", "X20\n");

    let block = diff_block(&[part("a.unknownext", Some(&old), &new)]);

    let gaps: Vec<_> = rows(&block)
        .into_iter()
        .filter(|r| r.starts_with('\u{22EF}'))
        .collect();
    assert_eq!(gaps, ["\u{22EF} 11"]);
    assert_eq!((block.added, block.removed), (2, 2));
}

#[test]
fn changes_with_up_to_six_lines_between_them_form_one_hunk() {
    let old = numbered(20);
    let new = old.replace("l5\n", "X5\n").replace("l12\n", "X12\n");

    let block = diff_block(&[part("a.unknownext", Some(&old), &new)]);

    assert!(
        rows(&block).iter().all(|r| !r.starts_with('\u{22EF}')),
        "{:?}",
        rows(&block)
    );
}

#[test]
fn a_file_without_old_text_is_a_new_file_of_added_lines() {
    let block = diff_block(&[part("docs/setup.md", None, "one\ntwo\nthree\n")]);

    assert!(block.new_file);
    assert_eq!(rows(&block), ["+ one", "+ two", "+ three"]);
    assert_eq!((block.added, block.removed), (3, 0));
}

#[test]
fn two_diffs_of_one_path_share_a_block_with_a_gap_row_without_count() {
    let block = diff_block(&[
        part("src/money.rs", Some("a\nb\nc"), "a\nB\nc"),
        part("src/money.rs", Some("x\ny\nz"), "x\nY\nz"),
    ]);

    assert_eq!(
        rows(&block),
        [
            "  a", "- b", "+ B", "  c", "\u{22EF}", "  x", "- y", "+ Y", "  z"
        ]
    );
    assert_eq!((block.added, block.removed), (2, 2));
}

#[test]
fn a_shortened_diff_keeps_its_hunk_and_says_so() {
    let block = diff_block(&[Part {
        truncated: true,
        ..part("big.txt", Some("a\nb\nc"), "a\nB\nc")
    }]);

    assert_eq!(rows(&block), ["  a", "- b", "+ B", "  c"]);
    assert_eq!(block.note, Some(DiffNote::Shortened));
}

#[test]
fn a_diff_without_text_is_too_large_and_has_no_lines_or_counts() {
    let block = diff_block(&[Part {
        truncated: true,
        ..part("src/generated/schema.ts", Some(""), "")
    }]);

    assert!(block.rows.is_empty());
    assert_eq!((block.added, block.removed), (0, 0));
    assert_eq!(block.note, Some(DiffNote::TooLarge));
    assert!(!block.new_file);
}

#[test]
fn a_merged_block_with_a_part_without_text_says_that_part_is_too_large() {
    let block = diff_block(&[
        part("src/money.rs", Some("a\nb\nc"), "a\nB\nc"),
        Part {
            truncated: true,
            ..part("src/money.rs", Some(""), "")
        },
    ]);

    assert_eq!(rows(&block), ["  a", "- b", "+ B", "  c"]);
    assert_eq!(block.note, Some(DiffNote::PartTooLarge));
}

#[test]
fn a_part_too_large_replaces_the_shortened_note_of_a_merged_block() {
    let block = diff_block(&[
        Part {
            truncated: true,
            ..part("src/money.rs", Some("a\nb\nc"), "a\nB\nc")
        },
        Part {
            truncated: true,
            ..part("src/money.rs", Some(""), "")
        },
    ]);

    assert_eq!(block.note, Some(DiffNote::PartTooLarge));
}

#[test]
fn an_added_function_is_one_block_from_signature_to_closing_brace() {
    let old = "fn a() {\n    1\n}\n\nfn c() {\n    3\n}\n";
    let new = "fn a() {\n    1\n}\n\nfn b() {\n    2\n}\n\nfn c() {\n    3\n}\n";

    let block = diff_block(&[part("src/lib.rs", Some(old), new)]);

    let rows = rows(&block);
    let first = rows.iter().position(|r| r.starts_with('+')).expect("added");
    assert_eq!(
        &rows[first..first + 3],
        ["+ fn b() {", "+     2", "+ }"],
        "{rows:?}"
    );
    assert_eq!(block.added, 4);
}

#[test]
fn lines_are_highlighted_in_the_context_of_their_text() {
    let old = "/* one\n   two\n   three */\n";
    let new = "/* one\n   TWO\n   three */\nlet x = 1;\n";

    let block = diff_block(&[part("src/lib.rs", Some(old), new)]);

    let html = |kind, text: &str| {
        block
            .rows
            .iter()
            .find_map(|row| match row {
                DiffRow::Line(l) if l.kind == kind && l.text.trim() == text => {
                    Some(l.html.0.clone())
                }
                _ => None,
            })
            .expect("row")
    };
    assert!(html(LineKind::Removed, "two").contains("hl-comment"));
    assert!(html(LineKind::Added, "TWO").contains("hl-comment"));
    assert!(html(LineKind::Added, "let x = 1;").contains("hl-keyword"));
}

#[test]
fn a_markdown_diff_highlights_the_heading_text_and_leaves_the_marker_plain() {
    // "Markdown file": `PLAIN_EXTENSIONS` is gone (D6), a Markdown diff is highlighted like any
    // other language. The heading text takes the function colour; the `##` marker is punctuation
    // and stays in the text colour (D7).
    let block = diff_block(&[part(
        "docs/setup.md",
        None,
        "## Install\n\nSome <b>markup</b>.\n",
    )]);

    let rows: Vec<&DiffLine> = block
        .rows
        .iter()
        .filter_map(|row| match row {
            DiffRow::Line(line) => Some(line),
            DiffRow::Gap(_) => None,
        })
        .collect();
    assert_eq!(rows.len(), 3);
    let heading = rows[0].html.0.as_str();
    assert!(heading.starts_with("## "), "{heading}");
    assert!(
        heading.contains(r#"<span class="hl-function">Install</span>"#),
        "{heading}"
    );
    // Markup in the code is still shown escaped, never as a tag.
    assert!(!rows[2].html.0.contains("<b>"), "{}", rows[2].html.0);
    assert!(rows[2].html.0.contains("&lt;b&gt;"), "{}", rows[2].html.0);
}

#[test]
fn a_part_of_a_file_is_highlighted_on_its_own() {
    // "Part of a file": the stored texts hold only three lines from the middle of a function,
    // with a closing brace that has no opening brace (D6). The parser continues after the error:
    // every line is shown complete and its keywords and strings are coloured.
    let old = "    let name = \"total\";\n    debug!(name);\n}\n";
    let new = "    let name = \"sum\";\n    debug!(name);\n}\n";

    let block = diff_block(&[part("src/lib.rs", Some(old), new)]);

    let rows: Vec<&DiffLine> = block
        .rows
        .iter()
        .filter_map(|row| match row {
            DiffRow::Line(line) => Some(line),
            DiffRow::Gap(_) => None,
        })
        .collect();
    let texts: Vec<&str> = rows.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "    let name = \"total\";",
            "    let name = \"sum\";",
            "    debug!(name);",
            "}"
        ]
    );
    for line in &rows[..2] {
        assert!(line.html.0.contains("hl-keyword"), "{}", line.html.0);
        assert!(line.html.0.contains("hl-string"), "{}", line.html.0);
    }
}

#[test]
fn an_emphasised_word_inside_a_colored_part_keeps_its_class() {
    // An emphasised word keeps the colour of its part on top of the word tint (design-boards.md).
    let block = diff_block(&[part(
        "src/lib.rs",
        Some("let s = \"foo\";\n"),
        "let s = \"bar\";\n",
    )]);

    let html = |kind: LineKind| {
        block
            .rows
            .iter()
            .find_map(|row| match row {
                DiffRow::Line(line) if line.kind == kind => Some(line.html.0.as_str()),
                _ => None,
            })
            .expect("row")
    };
    assert!(
        html(LineKind::Removed)
            .contains(r#"<span class="diff-del-word"><span class="hl-string">foo</span></span>"#),
        "{}",
        html(LineKind::Removed)
    );
    assert!(
        html(LineKind::Added)
            .contains(r#"<span class="diff-add-word"><span class="hl-string">bar</span></span>"#),
        "{}",
        html(LineKind::Added)
    );
}

#[test]
fn both_sides_of_a_diff_share_one_time_budget() {
    // D4: both sides of one diff are one text with one time limit. The old side is difficult
    // (64 KiB of `(` in Rust) and uses the shared budget up, so the new side stays plain with
    // it; the whole text of both sides is still shown.
    let old = "(".repeat(64 * 1024);
    let block = diff_block_with_limit(
        &[part("src/lib.rs", Some(&old), "let x = 1;\n")],
        Duration::from_millis(50),
    );

    let rows: Vec<&DiffLine> = block
        .rows
        .iter()
        .filter_map(|row| match row {
            DiffRow::Line(line) => Some(line),
            DiffRow::Gap(_) => None,
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].kind, LineKind::Removed);
    assert_eq!(rows[0].text, old);
    assert!(!rows[0].html.0.contains("hl-"), "{}", rows[0].html.0);
    assert_eq!(rows[1].kind, LineKind::Added);
    assert_eq!(rows[1].text, "let x = 1;");
    // With a budget of its own the added side would show `let` in the keyword colour.
    assert_eq!(rows[1].html.0, "let x = 1;");
}

#[test]
fn an_unknown_extension_shows_plain_escaped_lines() {
    let block = diff_block(&[part("data/notes.unknownext", None, "<b>x</b>\n")]);

    let DiffRow::Line(line) = &block.rows[0] else {
        panic!("line expected");
    };
    assert_eq!(line.html.0, "&lt;b&gt;x&lt;/b&gt;");
}

/// The emphasised parts of the removed and the added lines, in row order, read from the HTML of
/// the line: use a path of an unknown extension, so the parts hold no syntax spans.
fn words(block: &DiffBlock) -> Vec<(LineKind, Vec<String>)> {
    block
        .rows
        .iter()
        .filter_map(|row| match row {
            DiffRow::Line(line) if line.kind != LineKind::Context => Some((
                line.kind,
                line.html
                    .0
                    .split(r#"-word">"#)
                    .skip(1)
                    .filter_map(|rest| rest.split("</span>").next())
                    .map(str::to_owned)
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

fn changed(kind: LineKind, words: &[&str]) -> (LineKind, Vec<String>) {
    (kind, words.iter().map(|w| (*w).to_owned()).collect())
}

#[test]
fn a_changed_word_gets_a_range_on_the_removed_and_the_added_line() {
    let block = diff_block(&[part(
        "a.unknownext",
        Some("let total = 0;\n"),
        "let total = 1;\n",
    )]);

    assert_eq!(
        words(&block),
        [
            changed(LineKind::Removed, &["0"]),
            changed(LineKind::Added, &["1"])
        ]
    );
}

#[test]
fn a_mostly_rewritten_line_gets_no_ranges() {
    let block = diff_block(&[part("a.unknownext", Some("foo(a, b)\n"), "bar(c)\n")]);

    assert_eq!(
        words(&block),
        [
            changed(LineKind::Removed, &[]),
            changed(LineKind::Added, &[])
        ]
    );
}

#[test]
fn a_line_replaced_by_a_different_statement_gets_no_ranges() {
    let block = diff_block(&[part(
        "a.unknownext",
        Some("let total = 0;\n"),
        "return sum(items.map(round));\n",
    )]);

    assert_eq!(
        words(&block),
        [
            changed(LineKind::Removed, &[]),
            changed(LineKind::Added, &[])
        ]
    );
}

#[test]
fn leading_indentation_does_not_count_towards_the_unchanged_half() {
    let block = diff_block(&[part(
        "a.unknownext",
        Some("        abcdef\n"),
        "        uvwxyz\n",
    )]);

    assert_eq!(
        words(&block),
        [
            changed(LineKind::Removed, &[]),
            changed(LineKind::Added, &[])
        ]
    );
}

#[test]
fn only_the_first_removed_line_is_paired_with_the_added_line() {
    let block = diff_block(&[part(
        "a.unknownext",
        Some("let total = 0;\nsecond line\nthird line\n"),
        "let total = 1;\n",
    )]);

    assert_eq!(
        words(&block),
        [
            changed(LineKind::Removed, &["0"]),
            changed(LineKind::Removed, &[]),
            changed(LineKind::Removed, &[]),
            changed(LineKind::Added, &["1"]),
        ]
    );
}

#[test]
fn ranges_next_to_a_multi_byte_character_sit_on_character_boundaries() {
    let block = diff_block(&[part(
        "a.unknownext",
        Some("let x = größe + 1;\n"),
        "let x = größen + 1;\n",
    )]);

    assert_eq!(
        words(&block),
        [
            changed(LineKind::Removed, &["größe"]),
            changed(LineKind::Added, &["größen"])
        ]
    );
}
