use std::fs;
use std::process::Command;

use super::*;

fn entry(paths: &str) -> String {
    format!(
        "+++\ntitle = \"A title\"\nseverity = \"low\"\narea = \"area\"\npaths = {paths}\norigin = \"review, 2026-11-01\"\n+++\n\nBody.\n\n**Fix:** Do it.\n"
    )
}

fn write(dir: &tempfile::TempDir, name: &str, content: &str) {
    let path = dir.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A repo with `crates/x/src/lib.rs`, `plugins/p/src/lib.rs` and an empty register (`NEXT_ID` 10).
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(&dir, "crates/x/src/lib.rs", "");
    write(&dir, "plugins/p/src/lib.rs", "");
    write(&dir, "docs/tech-debt/NEXT_ID", "10\n");
    dir
}

fn add(dir: &tempfile::TempDir, id: u32, paths: &str) {
    write(dir, &format!("docs/tech-debt/TD-{id}.md"), &entry(paths));
}

fn violations(dir: &tempfile::TempDir) -> String {
    check(dir.path()).unwrap().join("\n")
}

fn hits(dir: &tempfile::TempDir, given: &[&str]) -> String {
    let (entries, _) = load(dir.path()).unwrap();
    let given: Vec<String> = given.iter().map(|g| (*g).to_owned()).collect();
    render_hits(&find(&entries, &given))
}

#[test]
fn valid_entries_with_a_file_and_a_directory_pass() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/lib.rs\"]");
    add(&dir, 2, "[\"crates/x/\"]");
    write(&dir, "docs/tech-debt/README.md", "x");
    write(&dir, "docs/tech-debt/accepted.md", "x");
    assert_eq!(violations(&dir), "");
}

#[test]
fn unknown_field_fails_with_the_file_name() {
    let dir = repo();
    write(
        &dir,
        "docs/tech-debt/TD-1.md",
        &entry("[\"crates/x/\"]").replace("area = ", "colour = \"red\"\narea = "),
    );
    let v = violations(&dir);
    assert!(v.contains("TD-1.md") && v.contains("colour"), "{v}");
}

#[test]
fn unknown_severity_fails() {
    let dir = repo();
    write(
        &dir,
        "docs/tech-debt/TD-1.md",
        &entry("[\"crates/x/\"]").replace("\"low\"", "\"urgent\""),
    );
    assert!(violations(&dir).contains("TD-1.md"));
}

#[test]
fn empty_paths_and_locations_fail() {
    let dir = repo();
    add(&dir, 1, "[]");
    assert!(violations(&dir).contains("TD-1.md: `paths` and `locations` are both empty"));
}

#[test]
fn locations_alone_pass() {
    let dir = repo();
    write(
        &dir,
        "docs/tech-debt/TD-1.md",
        &entry("[]").replace("origin", "locations = [\"a PenPot board\"]\norigin"),
    );
    assert_eq!(violations(&dir), "");
}

#[test]
fn missing_path_names_the_entry() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/gone.rs\"]");
    let v = violations(&dir);
    assert!(v.contains("TD-1.md") && v.contains("gone.rs"), "{v}");
}

#[test]
fn renamed_file_of_an_entry_fails() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/lib.rs\"]");
    fs::rename(
        dir.path().join("crates/x/src/lib.rs"),
        dir.path().join("crates/x/src/main.rs"),
    )
    .unwrap();
    assert!(violations(&dir).contains("TD-1.md"));
}

#[test]
fn directory_path_without_slash_fails() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src\"]");
    assert!(violations(&dir).contains("end it with `/`"));
}

#[test]
fn body_without_fix_marker_fails() {
    let dir = repo();
    write(
        &dir,
        "docs/tech-debt/TD-1.md",
        &entry("[\"crates/x/\"]").replace("**Fix:**", "Fix:"),
    );
    assert!(violations(&dir).contains("TD-1.md: the body has no `**Fix:**`"));
}

#[test]
fn stray_file_fails() {
    let dir = repo();
    write(&dir, "docs/tech-debt/notes.md", "x");
    assert!(violations(&dir).contains("notes.md"));
}

#[test]
fn leading_zero_in_the_file_name_fails() {
    let dir = repo();
    add(&dir, 5, "[\"crates/x/\"]");
    fs::rename(
        dir.path().join("docs/tech-debt/TD-5.md"),
        dir.path().join("docs/tech-debt/TD-05.md"),
    )
    .unwrap();
    assert!(violations(&dir).contains("TD-05.md: the ID has a leading zero"));
}

#[test]
fn counter_not_above_every_id_fails() {
    let dir = repo();
    add(&dir, 10, "[\"crates/x/\"]");
    assert!(violations(&dir).contains("NEXT_ID: 10 is not above the highest ID TD-10"));
}

#[test]
fn list_is_sorted_by_id() {
    let dir = repo();
    for id in [12, 3, 7] {
        add(&dir, id, "[\"crates/x/\"]");
    }
    let (entries, _) = load(dir.path()).unwrap();
    let ids: Vec<u32> = entries.iter().map(|e| e.id).collect();
    assert_eq!(ids, [3, 7, 12]);
}

#[test]
fn for_matches_file_and_directory_entries_but_not_a_name_prefix() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/\"]");
    add(&dir, 2, "[\"crates/x/src/runs/tests.rs\"]");
    add(&dir, 3, "[\"crates/x/src/run\"]");
    write(&dir, "crates/x/src/runs/tests.rs", "");
    write(&dir, "crates/x/src/run", "");
    let out = hits(&dir, &["crates/x/src/runs/tests.rs"]);
    assert!(
        out.contains("TD-1 |") && out.contains("TD-2 |") && !out.contains("TD-3"),
        "{out}"
    );
}

#[test]
fn for_without_a_hit_prints_nothing_and_succeeds() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/lib.rs\"]");
    let out = execute(dir.path(), &["for", "plugins/p/src/lib.rs"]).unwrap();
    assert_eq!(out, "");
}

#[test]
fn for_prints_id_title_and_path_of_a_hit() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/lib.rs\"]");
    let out = execute(dir.path(), &["for", "crates/x/src/lib.rs"]).unwrap();
    assert_eq!(out, "TD-1 | A title | crates/x/src/lib.rs");
}

#[test]
fn for_reports_a_malformed_entry() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/lib.rs\"]");
    write(&dir, "docs/tech-debt/TD-2.md", "no front matter");
    let err = execute(dir.path(), &["for", "crates/x/src/lib.rs"]).unwrap_err();
    assert!(format!("{err:#}").contains("TD-2.md"), "{err:#}");
}

#[test]
fn list_prints_a_row_with_id_severity_area_title_and_issue() {
    let dir = repo();
    write(
        &dir,
        "docs/tech-debt/TD-1.md",
        &entry("[\"crates/x/\"]").replace("origin", "issue = \"#122\"\norigin"),
    );
    add(&dir, 2, "[\"crates/x/\"]");
    let out = execute(dir.path(), &["list"]).unwrap();
    assert_eq!(
        out,
        "TD-1 | low | area | A title (#122)\nTD-2 | low | area | A title"
    );
}

#[test]
fn next_id_prints_the_counter_and_advances_it() {
    let dir = repo();
    fs::write(dir.path().join("docs/tech-debt/NEXT_ID"), "7\n").unwrap();
    assert_eq!(next_id(dir.path()).unwrap(), 7);
    assert_eq!(read_next_id(dir.path()).unwrap(), 8);
}

#[test]
fn for_since_prints_the_entry_of_a_file_changed_since_the_revision() {
    let dir = repo();
    add(&dir, 1, "[\"crates/x/src/\"]");
    write(&dir, "crates/x/src/runs/tests.rs", "");
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "base"]);
    write(&dir, "crates/x/src/runs/tests.rs", "changed");
    git(&["commit", "-qam", "change"]);
    let out = execute(dir.path(), &["for", "--since", "HEAD~1"]).unwrap();
    assert_eq!(out, "TD-1 | A title | crates/x/src/runs/tests.rs");
}

#[test]
fn change_ignores_bare_top_level_directories() {
    let dir = change_repo("`crates/` and `plugins/`");
    assert_eq!(for_change(&dir).unwrap(), "");
}

#[test]
fn change_matches_a_crate_name_directory_like_the_full_form() {
    let (_dir, out) = change("`x/`");
    assert!(out.contains("TD-1 |") && out.contains("TD-3 |"), "{out}");
}

#[test]
fn change_matches_a_root_file_before_a_crate_directory_of_the_same_name() {
    let dir = change_repo("`scripts/build`");
    write(&dir, "scripts/build", "");
    write(&dir, "crates/scripts/build/run.sh", "");
    add(&dir, 4, "[\"scripts/build\"]");

    let out = for_change(&dir).unwrap_or_else(|e| format!("{e:#}"));

    assert!(out.contains("TD-4 |"), "{out}");
}

/// The output of `for --change` on `change_repo(text)`, or the text of the error.
fn change(text: &str) -> (tempfile::TempDir, String) {
    let dir = change_repo(text);
    let out = match for_change(&dir) {
        Ok(out) => out,
        Err(e) => format!("{e:#}"),
    };
    (dir, out)
}

/// A register with TD-1 for a file of `crates/x`, TD-2 for a plugin file and TD-3 for a directory,
/// and a change directory `c` whose proposal holds `text`.
fn change_repo(text: &str) -> tempfile::TempDir {
    let dir = repo();
    write(&dir, "crates/x/src/tests/connection.rs", "");
    add(&dir, 1, "[\"crates/x/src/tests/connection.rs\"]");
    add(&dir, 2, "[\"plugins/p/src/lib.rs\"]");
    add(&dir, 3, "[\"crates/x/src/\"]");
    write(&dir, "openspec/changes/c/proposal.md", text);
    dir
}

fn for_change(dir: &tempfile::TempDir) -> Result<String> {
    execute(dir.path(), &["for", "--change", "openspec/changes/c"])
}

#[test]
fn change_gate_lists_an_entry_of_a_named_path_without_its_id() {
    let (_dir, out) = change("Touches `crates/x/src/tests/connection.rs`.");
    assert!(
        out.contains("TD-1 | A title | crates/x/src/tests/connection.rs"),
        "{out}"
    );
}

#[test]
fn change_gate_fails_when_an_entry_is_not_mentioned() {
    let dir = change_repo("`crates/x/src/tests/connection.rs`");
    assert!(for_change(&dir).is_err());
}

#[test]
fn change_gate_succeeds_without_named_paths() {
    let dir = change_repo("nothing to see");
    assert_eq!(for_change(&dir).unwrap(), "");
}

#[test]
fn change_resolves_the_crate_name_form_and_plugins() {
    let (_dir, out) = change("`x/src/tests/connection.rs` and `p/src/lib.rs`");
    assert!(out.contains("TD-1 |") && out.contains("TD-2 |"), "{out}");
}

#[test]
fn change_strips_line_references() {
    let (_dir, out) =
        change("`x/src/tests/connection.rs:786` and `x/src/tests/connection.rs:786-790`");
    assert!(out.contains("TD-1 |"), "{out}");
}

#[test]
fn change_with_the_id_passes() {
    let dir = change_repo("`x/src/tests/connection.rs` fixes TD-1, TD-2 and TD-3.");
    assert_eq!(for_change(&dir).unwrap(), "");
}

#[test]
fn change_longer_id_is_not_a_mention() {
    let (_dir, out) = change("`x/src/tests/connection.rs` TD-10 TD-1x");
    assert!(out.contains("TD-1 |"), "{out}");
}

#[test]
fn change_new_file_in_an_existing_directory_matches_the_directory_entry() {
    let (_dir, out) = change("New `crates/x/src/new.rs`, TD-1");
    assert!(
        out.contains("TD-3 | A title | crates/x/src/new.rs"),
        "{out}"
    );
}

#[test]
fn change_ignores_symbols_commands_and_unknown_directories() {
    let (_dir, out) = change(
        "`Session::create_chat` `cargo xtask tech-debt check` `crates/nope/src/new.rs` `a/b`",
    );
    assert_eq!(out, "");
}

#[test]
fn readme_example_passes_check() {
    let readme = include_str!("../../../../docs/tech-debt/README.md");
    let example = readme
        .split("```markdown\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .unwrap();
    let dir = repo();
    write(&dir, "crates/factory-agent/src/tests/connection.rs", "");
    write(&dir, "docs/tech-debt/TD-1.md", example);
    assert_eq!(violations(&dir), "");
}

#[test]
fn change_directory_token_matches_an_entry_below_it() {
    let (_dir, out) = change("`crates/x/`");
    assert!(out.contains("TD-1 |") && out.contains("TD-3 |"), "{out}");
}

#[test]
fn for_directory_without_slash_matches_entries_below_it() {
    let dir = repo();
    add(&dir, 1, "[\"plugins/p/src/lib.rs\"]");
    let out = execute(dir.path(), &["for", "plugins/p"]).unwrap();
    assert_eq!(out, "TD-1 | A title | plugins/p/");
}

#[test]
fn change_directory_token_without_slash_matches_an_entry_below_it() {
    let (_dir, out) = change("`crates/x` and `p/src`");
    assert!(
        out.contains("TD-1 |") && out.contains("TD-2 |") && out.contains("TD-3 |"),
        "{out}"
    );
}

#[test]
fn change_ignores_a_bare_crate_name_without_slash() {
    let (_dir, out) = change("`x` and `p`");
    assert_eq!(out, "");
}
