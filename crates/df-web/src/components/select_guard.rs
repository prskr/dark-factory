//! Every `select` of the web UI hides the native arrow and draws the shared chevron
//! (`components::forms::SELECT_CLASS` and `select_chevron`): the browser's own arrow ignores
//! `padding-right` and sits on the edge. The scan reads the sources of this crate, so a select
//! built by hand without the helper's classes fails the build.

use std::path::{Path, PathBuf};

use super::forms::{SELECT_CLASS, select_chevron};

/// The line numbers (1-based) of the `select` elements in maud markup `source` whose opening tag,
/// up to its `{`, does not name [`SELECT_CLASS`]. Text from `#[cfg(test)]` on is not markup of the
/// pages and is skipped.
fn selects_without_the_helper(source: &str) -> Vec<usize> {
    let lines: Vec<&str> = source
        .lines()
        .take_while(|line| line.trim() != "#[cfg(test)]")
        .collect();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let is_select = trimmed.strip_prefix("select ").is_some_and(|rest| {
            rest.starts_with(|c: char| c.is_ascii_lowercase() || c == '"' || c == '(')
        });
        if !is_select || trimmed.starts_with("//") {
            continue;
        }
        let tag: Vec<&str> = lines[index..]
            .iter()
            .scan(false, |ended, line| {
                if *ended {
                    return None;
                }
                *ended = line.trim_end().ends_with('{');
                Some(*line)
            })
            .collect();
        if !tag.join("\n").contains("SELECT_CLASS") {
            found.push(index + 1);
        }
    }
    found
}

/// Whether `path` is a source of the pages: a `.rs` file that is not a test file.
fn is_page_source(path: &Path) -> bool {
    let name = path.file_name().unwrap().to_string_lossy();
    path.extension().is_some_and(|ext| ext == "rs")
        && name != "tests.rs"
        && !name.ends_with("_tests.rs")
        && !path.components().any(|part| part.as_os_str() == "tests")
}

/// The `.rs` files below `dir`.
fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, files);
        } else {
            files.push(path);
        }
    }
}

/// The sources of the pages: the files Bazel lists in `DF_WEB_SOURCES`, or the `src` directory
/// of the crate.
fn page_sources() -> Vec<PathBuf> {
    let all = if let Ok(list) = std::env::var("DF_WEB_SOURCES") {
        list.split_whitespace().map(PathBuf::from).collect()
    } else {
        let mut files = Vec::new();
        walk(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        files
    };
    all.into_iter()
        .filter(|path| is_page_source(path))
        .collect()
}

#[test]
fn the_scan_flags_a_select_built_without_the_shared_classes() {
    let plain = "div {\n    select id=\"x\" name=\"x\" class=(INPUT_CLASS) {\n        option { \"a\" }\n    }\n}";
    let shared = "select id=\"x\" name=\"x\"\n    class={(INPUT_CLASS) \" \" (SELECT_CLASS)} {\n}";

    assert_eq!(selects_without_the_helper(plain), [2]);
    assert!(selects_without_the_helper(shared).is_empty());
}

#[test]
fn every_select_of_the_pages_uses_the_shared_chevron_classes() {
    let files = page_sources();
    assert!(
        files.len() > 50,
        "the scan found only {} sources",
        files.len()
    );

    let offenders: Vec<String> = files
        .iter()
        .flat_map(|file| {
            let source = std::fs::read_to_string(file).unwrap();
            selects_without_the_helper(&source)
                .into_iter()
                .map(|line| format!("{}:{line}", file.display()))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        offenders.is_empty(),
        "a select without `SELECT_CLASS` and `select_chevron()` (components/forms.rs): {offenders:?}"
    );
}

#[test]
fn the_chevron_is_the_lucide_chevron_down_in_muted_12_px_from_the_right_edge() {
    let html = select_chevron().into_string();

    assert!(
        html.contains("right-3") && html.contains("text-muted"),
        "{html}"
    );
    assert!(html.contains("pointer-events-none"), "{html}");
    assert!(
        html.contains("<svg") && html.contains("m6 9 6 6 6-6"),
        "{html}"
    );
    assert!(
        SELECT_CLASS.contains("appearance-none") && SELECT_CLASS.contains("pr-9"),
        "the native arrow is hidden and room is left: {SELECT_CLASS}"
    );
}
