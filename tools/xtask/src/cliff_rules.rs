//! Tests that the commit rules of `cliff.toml` (release notes) and `check-commit-msg` agree.
//!
//! The checker is the gate and the parsers of `cliff.toml` sort the commits into sections, so a
//! message that passes the first must reach the section its `Type:` names, and a message the
//! first refuses must not reach a section by accident. The rules are applied with the `regex`
//! crate, the engine of git-cliff. The Tera template is not covered here.

use std::path::Path;

use regex::Regex;

use crate::check_commit_msg::{Mode, TYPES, check_message};

struct Rules {
    preprocessors: Vec<(Regex, String)>,
    parsers: Vec<(Regex, String)>,
}

fn strings(table: &toml::Table, key: &str) -> (Regex, String) {
    let text = |k: &str| {
        table
            .get(k)
            .and_then(toml::Value::as_str)
            .unwrap()
            .to_owned()
    };
    (
        Regex::new(&text(key)).unwrap(),
        text(if key == "pattern" { "replace" } else { "group" }),
    )
}

fn rules() -> Rules {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cliff.toml");
    let cliff = crate::common::read_toml(&path).unwrap();
    let git = cliff.get("git").and_then(toml::Value::as_table).unwrap();
    let list = |key: &str, field: &str| -> Vec<(Regex, String)> {
        git[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| strings(v.as_table().unwrap(), field))
            .collect()
    };
    Rules {
        preprocessors: list("commit_preprocessors", "pattern"),
        parsers: list("commit_parsers", "message"),
    }
}

impl Rules {
    fn preprocess(&self, message: &str) -> String {
        self.preprocessors
            .iter()
            .fold(message.trim().to_owned(), |text, (re, replace)| {
                re.replace_all(&text, replace.as_str()).into_owned()
            })
    }

    /// The section of the release notes (`Internal`: none).
    fn section(&self, message: &str) -> String {
        let text = self.preprocess(message);
        let group = self
            .parsers
            .iter()
            .find(|(re, _)| re.is_match(&text))
            .map(|(_, group)| group.as_str())
            .unwrap();
        group.split("-->").last().unwrap().to_owned()
    }
}

fn section_of_type(ty: &str) -> &'static str {
    match ty {
        "feat" => "Features",
        "fix" => "Fixes",
        "security" => "Security",
        "perf" => "Performance",
        "docs" => "Documentation",
        "deps" => "Dependencies",
        _ => "Internal",
    }
}

fn passes(message: &str) -> bool {
    check_message(message, Mode::Range).is_empty()
}

#[test]
fn every_type_the_check_accepts_reaches_its_section() {
    let rules = rules();
    for ty in TYPES {
        let message = format!("web: x\n\nBody.\n\nType: {ty}\nCo-Authored-By: A <a@b.c>\n");
        assert!(passes(&message), "{ty}");
        assert_eq!(rules.section(&message), section_of_type(ty), "{ty}");
    }
}

#[test]
fn type_spellings_the_check_refuses_are_not_listed() {
    let rules = rules();
    for message in [
        "web: x\n\nType:feat\n",
        "web: x\n\nType:  fix\n",
        "web: x\n\nType: feat extra\n",
    ] {
        assert!(!passes(message), "{message:?}");
        assert_eq!(rules.section(message), "Internal", "{message:?}");
    }
}

#[test]
fn type_in_the_body_does_not_beat_the_trailer() {
    let message = "web: x\n\nType: feat\n\nType: refactor\n";
    assert!(passes(message));
    assert_eq!(rules().section(message), "Internal");
}

#[test]
fn new_format_subjects_that_look_like_old_ones_stay_unchanged() {
    let rules = rules();
    for ty in ["docs", "ci", "build", "deps"] {
        let message = format!("{ty}: x\n\nType: {ty}\n");
        assert!(
            rules.preprocess(&message).starts_with(&format!("{ty}: x")),
            "{ty}"
        );
    }
    assert_eq!(rules.section("docs: x\n\nType: docs\n"), "Documentation");
}

#[test]
fn old_scoped_subjects_are_listed_with_their_type() {
    let rules = rules();
    let text = rules.preprocess("feat(df-web): add a filter\n\nBody.\n\nCo-Authored-By: A <a@b.c>");
    assert!(text.starts_with("df-web: add a filter\n"), "{text}");
    assert_eq!(rules.section("feat(df-web): add a filter"), "Features");
    assert_eq!(rules.section("docs(openspec): archive x"), "Documentation");
    assert_eq!(rules.section("chore(deps): update x"), "Internal");
}

#[test]
fn old_unscoped_subjects_are_listed_with_their_type() {
    let rules = rules();
    let text = rules.preprocess("feat: health probes\n\nBody.");
    assert!(text.starts_with("health probes\n"), "{text}");
    assert_eq!(rules.section("feat: health probes\n\nBody."), "Features");
    assert_eq!(rules.section("fix: a bug"), "Fixes");
}

#[test]
fn old_breaking_marker_in_the_subject_becomes_a_breaking_text() {
    let rules = rules();
    for message in ["fix(db)!: rename a column", "fix!: rename a column"] {
        let text = rules.preprocess(message);
        assert!(text.lines().any(|l| l.starts_with("Breaking: ")), "{text}");
        assert_eq!(rules.section(message), "Fixes");
    }
    let plain = rules.preprocess("fix(db): rename a column");
    assert!(!plain.contains("Breaking"), "{plain}");
}

#[test]
fn every_old_breaking_footer_spelling_becomes_a_breaking_text() {
    let rules = rules();
    for key in ["BREAKING CHANGE", "BREAKING-CHANGE", "BREAKING"] {
        let text = rules.preprocess(&format!("feat: x\n\n{key}: it breaks\nand continues\n"));
        assert!(
            text.lines().any(|l| l == "Breaking: it breaks"),
            "{key}: {text}"
        );
    }
}
