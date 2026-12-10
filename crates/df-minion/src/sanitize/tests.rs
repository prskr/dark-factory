use super::*;

#[test]
fn a_title_loses_quotes_and_the_title_prefix_and_becomes_one_line() {
    assert_eq!(title("\"Fix login\"\n").as_deref(), Some("Fix login"));
    assert_eq!(title("Title: Fix login").as_deref(), Some("Fix login"));
    assert_eq!(title("title: \"Fix  login\"").as_deref(), Some("Fix login"));
    assert_eq!(
        title("Fix\nlogin\u{7} now").as_deref(),
        Some("Fix login now")
    );
    assert_eq!(title("“Fix login”").as_deref(), Some("Fix login"));
}

#[test]
fn a_title_is_cut_to_80_characters_and_an_empty_one_is_unusable() {
    assert_eq!(title(&"x".repeat(200)).map(|t| t.chars().count()), Some(80));
    assert_eq!(title("  \n\"\"  "), None);
    assert_eq!(title("Title:"), None);
}

#[test]
fn a_description_is_one_line_of_at_most_500_characters() {
    let long = format!("Reviews patches.\n\n{}", "x".repeat(600));

    let described = description(&long).unwrap();

    assert_eq!(described.chars().count(), 500);
    assert!(described.starts_with("Reviews patches. xxx"));
    assert_eq!(description("\u{0}"), None);
}

#[test]
fn a_skill_description_over_several_lines_becomes_one_line_of_at_most_1024_characters() {
    let two_paragraphs = format!("{}\n\n{}", "a".repeat(750), "b".repeat(750));

    let described = skill_description(&two_paragraphs).unwrap();

    assert_eq!(described.chars().count(), 1024);
    assert!(!described.contains('\n'));
    assert_eq!(skill_description("\u{0}"), None);
}

const SUMMARY: &str =
    "## Requests and intent\nFix it\n## User messages\n- fix it\n## Next step\nTest";

#[test]
fn a_summary_keeps_markdown_and_line_breaks() {
    assert_eq!(summary(SUMMARY).as_deref(), Some(SUMMARY));
}

#[test]
fn a_summary_loses_control_characters_but_not_line_breaks_or_tabs() {
    let dirty = SUMMARY
        .replace('\n', "\r\n")
        .replace("Fix it", "Fix\u{7}\tit");

    assert_eq!(
        summary(&dirty).as_deref(),
        Some(SUMMARY.replace("Fix it", "Fix\tit").as_str())
    );
}

#[test]
fn a_summary_is_cut_to_64_kib_on_a_character_boundary() {
    let long = format!("{SUMMARY}\n{}", "ä".repeat(SUMMARY_MAX_BYTES));

    let cut = summary(&long).unwrap();

    assert!(cut.len() <= SUMMARY_MAX_BYTES);
    assert!(cut.ends_with('ä'));
}

#[test]
fn a_summary_without_the_required_headings_or_text_is_rejected() {
    assert_eq!(summary("## Requests and intent\nonly this"), None);
    assert_eq!(summary(""), None);
    assert_eq!(
        summary("## Requests and intent ## User messages ## Next step"),
        None
    );
}
