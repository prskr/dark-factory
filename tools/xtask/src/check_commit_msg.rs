//! `cargo xtask check-commit-msg <file> | --head | --range <a>..<b>`:
//! the commit message format of `docs/commits.md` (spec `commit-messages`).
//!
//! A message is `<scope>[, <scope>]: <summary>`, a body, and a last paragraph that is a trailer
//! block with exactly one `Type:` and any number of `Breaking:` trailers. The rules are pure
//! functions over the message text; the two modes differ only in how they treat `fixup!` and
//! `squash!` subjects (`Mode`).

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::commit_scopes::{SCOPES, is_scope, scope_of_directory};
use crate::common;

pub(crate) const TYPES: [&str; 11] = [
    "feat", "fix", "security", "perf", "docs", "deps", "refactor", "test", "build", "ci", "chore",
];
/// Subjects of work in progress: `(prefix, name in messages, rejected in a pull request)`. Git
/// writes the first three; `wip(<change>)` is the implementation commit of the `OpenSpec` workflow
/// (skill `implement-change`), squashed by `complete-change`.
const WORK_IN_PROGRESS: [(&str, &str, bool); 4] = [
    ("fixup! ", "fixup!", true),
    ("squash! ", "squash!", true),
    ("amend! ", "amend!", false),
    ("wip(", "wip(...)", true),
];
/// Git's line above the diff of `git commit -v`.
const SCISSORS: &str = "# ------------------------ >8 ------------------------";
const MAX_SUBJECT_CHARS: usize = 72;
const MAX_SCOPES: usize = 3;
const FORM: &str = "<scope>[, <scope>]: <summary>";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    /// One message in the `commit-msg` hook: work-in-progress subjects pass.
    Hook,
    /// Every commit of a pull request: work-in-progress subjects must be gone.
    Range,
}

pub(crate) fn run(root: &Path, args: &[String]) -> Result<()> {
    match args {
        [flag, range] if flag == "--range" => check_range(root, range),
        [flag] if flag == "--head" => check_head(root),
        [file] if !file.starts_with("--") => {
            // Merge commits are not checked (spec `commit-messages`); git runs the hook for them too.
            if merge_in_progress(root) {
                return Ok(());
            }
            let text = std::fs::read_to_string(file).with_context(|| file.clone())?;
            let errors = check_message(&strip_comments(&text), Mode::Hook);
            common::report("check-commit-msg", &errors)
        }
        _ => bail!("usage: cargo xtask check-commit-msg <file> | --head | --range <base>..<head>"),
    }
}

/// Stdout of `git -C <root> <args>`; `None` when git fails (not a repository).
fn git_output(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A `git merge` that stops for a commit message leaves `MERGE_HEAD`.
fn merge_in_progress(root: &Path) -> bool {
    git_output(root, &["rev-parse", "--git-path", "MERGE_HEAD"])
        .is_some_and(|path| root.join(path.trim()).exists())
}

fn head_is_merge(root: &Path) -> bool {
    git_output(root, &["rev-list", "--parents", "-n", "1", "HEAD"])
        .is_some_and(|line| line.split_whitespace().count() > 2)
}

/// The message of `HEAD`, for the agent hook that runs after `git commit` (`.claude/settings.json`).
fn check_head(root: &Path) -> Result<()> {
    if head_is_merge(root) {
        return Ok(());
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "-1", "--format=%B"])
        .output()
        .context("git log")?;
    if !out.status.success() {
        bail!("git log failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    let errors = check_message(&String::from_utf8_lossy(&out.stdout), Mode::Hook);
    common::report("check-commit-msg", &errors)
}

fn check_range(root: &Path, range: &str) -> Result<()> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "--no-merges", "--format=%H%x00%B%x00", range])
        .output()
        .context("git log")?;
    if !out.status.success() {
        bail!(
            "git log {range} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let log = String::from_utf8_lossy(&out.stdout);
    let mut violations = Vec::new();
    for (hash, message) in parse_log(&log) {
        let subject = message.lines().next().unwrap_or_default();
        for error in check_message(message, Mode::Range) {
            violations.push(format!(
                "{} {subject}: {error}",
                hash.get(..8).unwrap_or(hash)
            ));
        }
    }
    common::report("check-commit-msg", &violations)
}

/// `(hash, message)` pairs of `git log --format=%H%x00%B%x00`.
fn parse_log(log: &str) -> Vec<(&str, &str)> {
    let mut fields = log.split('\0');
    let mut commits = Vec::new();
    while let (Some(hash), Some(message)) = (fields.next(), fields.next()) {
        commits.push((hash.trim(), message.trim()));
    }
    commits
}

/// Git leaves the `#` lines of the editor template, and below the scissors line the diff of
/// `git commit -v`, in the file it hands to `commit-msg`.
fn strip_comments(text: &str) -> String {
    text.lines()
        .take_while(|l| l.trim_end() != SCISSORS)
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every broken rule of `message`; empty when it passes.
pub(crate) fn check_message(message: &str, mode: Mode) -> Vec<String> {
    let message = message.trim();
    let subject = message.lines().next().unwrap_or_default();
    if subject.starts_with("Revert \"") {
        return Vec::new();
    }
    if let Some((_, label, rejected_in_range)) = WORK_IN_PROGRESS
        .iter()
        .find(|(prefix, _, _)| subject.starts_with(prefix))
    {
        return if mode == Mode::Range && *rejected_in_range {
            vec![format!(
                "`{label}` commits must be squashed before the pull request is merged"
            )]
        } else {
            Vec::new()
        };
    }
    let mut errors = check_subject(subject);
    errors.extend(check_trailers(message));
    errors
}

fn check_subject(subject: &str) -> Vec<String> {
    let Some((prefix, summary)) = subject.split_once(": ") else {
        return vec![format!("subject `{subject}` does not match `{FORM}`")];
    };
    let mut errors = Vec::new();
    let scopes: Vec<&str> = prefix.split(", ").collect();
    if scopes.len() > MAX_SCOPES {
        errors.push(format!(
            "at most {MAX_SCOPES} scopes, found {}",
            scopes.len()
        ));
    }
    for scope in scopes {
        errors.extend(check_scope(scope));
    }
    if summary.trim().is_empty() {
        errors.push("the summary after `: ` is empty".to_owned());
    }
    if summary.ends_with('.') {
        errors.push("the summary must not end with a period".to_owned());
    }
    // Renovate writes `deps:` subjects and bot commits are not reworded.
    let bot_scope = prefix
        .split(", ")
        .any(|s| s.split('/').next() == Some("deps"));
    let length = subject.chars().count();
    if length > MAX_SUBJECT_CHARS && !bot_scope {
        errors.push(format!(
            "subject has {length} characters, at most {MAX_SUBJECT_CHARS}"
        ));
    }
    errors
}

fn check_scope(scope: &str) -> Option<String> {
    let (base, sub) = match scope.split_once('/') {
        Some((base, sub)) => (base, Some(sub)),
        None => (scope, None),
    };
    let word = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if base.is_empty() || !base.chars().all(word) {
        return Some(format!(
            "`{scope}` is not a scope, the subject must match `{FORM}` (no type, no parentheses)"
        ));
    }
    if !is_scope(base) {
        return Some(match scope_of_directory(base) {
            Some(covering) => {
                format!("`{base}` is a crate name, use the scope `{covering}` that covers it")
            }
            None => format!(
                "unknown scope `{base}` (subject form `{FORM}`), allowed: {}",
                SCOPES.iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
            ),
        });
    }
    let sub_char = |c: char| word(c) || matches!(c, '.' | '_' | '/');
    match sub {
        Some(sub) if sub.is_empty() || !sub.chars().all(sub_char) => Some(format!(
            "sub-scope of `{scope}` must be lowercase letters, digits, `-`, `.`, `_` and `/`"
        )),
        _ => None,
    }
}

/// Trailers of the last paragraph, as `(key, text)` with continuation lines joined; `None` when
/// that paragraph is not a trailer block (or is the subject).
fn trailer_block(message: &str) -> Option<Vec<(String, String)>> {
    let (head, last) = message.rsplit_once("\n\n")?;
    if head.trim().is_empty() {
        return None;
    }
    let mut trailers: Vec<(String, String)> = Vec::new();
    for line in last.lines() {
        if line.starts_with([' ', '\t']) {
            let (_, text) = trailers.last_mut()?;
            text.push(' ');
            text.push_str(line.trim());
        } else {
            let (key, value) = line.split_once(':')?;
            let token = |c: char| c.is_ascii_alphanumeric() || c == '-';
            if key != "BREAKING CHANGE" && (key.is_empty() || !key.chars().all(token)) {
                return None;
            }
            trailers.push((key.to_owned(), value.trim_end().to_owned()));
        }
    }
    Some(trailers)
}

/// `value` is what follows `Type:`. Exactly one space, because the parsers of `cliff.toml` match
/// `^Type: <type>`: another spelling would pass here and vanish from the release notes.
fn check_type(value: &str, allowed: &str) -> Option<String> {
    match value.strip_prefix(' ') {
        Some(ty) if TYPES.contains(&ty) => None,
        _ if TYPES.contains(&value.trim()) => Some(format!(
            "write the trailer as `Type: <type>` with exactly one space after the colon (found `Type:{value}`)"
        )),
        _ => Some(format!(
            "type `{}` is unknown (types: {allowed})",
            value.trim()
        )),
    }
}

fn check_trailers(message: &str) -> Vec<String> {
    let allowed = TYPES.join(", ");
    let Some(trailers) = trailer_block(message) else {
        return vec![format!(
            "the last paragraph must be a trailer block with `Type: <type>` (types: {allowed})"
        )];
    };
    let mut errors = Vec::new();
    let types: Vec<&str> = trailers
        .iter()
        .filter(|(k, _)| k == "Type")
        .map(|(_, v)| v.as_str())
        .collect();
    match types.as_slice() {
        [] => errors.push(format!(
            "trailer `Type: <type>` is missing (types: {allowed})"
        )),
        [one] => errors.extend(check_type(one, &allowed)),
        many => errors.push(format!("exactly one `Type:` trailer, found {}", many.len())),
    }
    if trailers
        .iter()
        .any(|(k, v)| k == "Breaking" && v.trim().is_empty())
    {
        errors.push("`Breaking:` needs a text: what breaks and what to do".to_owned());
    }
    if trailers
        .iter()
        .any(|(k, _)| ["BREAKING CHANGE", "BREAKING-CHANGE", "BREAKING"].contains(&k.as_str()))
    {
        errors.push("use the trailer `Breaking: <text>`".to_owned());
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(subject: &str) -> String {
        format!("{subject}\n\nBody.\n\nType: feat\n")
    }

    fn errors(message: &str) -> Vec<String> {
        check_message(message, Mode::Hook)
    }

    fn assert_fails_with(message: &str, needle: &str) {
        let e = errors(message);
        assert!(
            e.iter().any(|x| x.contains(needle)),
            "{needle} not in {e:?}"
        );
    }

    #[test]
    fn long_subject_fails() {
        let subject = format!("web: {}", "x".repeat(73 - 5));
        assert_eq!(subject.chars().count(), 73);
        assert_fails_with(&msg(&subject), "73 characters");
        let ok = format!("web: {}", "x".repeat(72 - 5));
        assert!(errors(&msg(&ok)).is_empty());
    }

    #[test]
    fn component_scopes_pass() {
        let m = msg("control-plane, helm: health and readiness probes only on a private port");
        assert!(errors(&m).is_empty(), "{:?}", errors(&m));
    }

    #[test]
    fn sub_scope_passes() {
        let m = msg("openspec/read-only-subtasks: propose read-only subtasks");
        assert!(errors(&m).is_empty());
        assert_fails_with(&msg("web/Bad Scope: x"), "sub-scope");
    }

    #[test]
    fn conventional_commit_subject_fails_with_the_expected_form() {
        assert_fails_with(
            &msg("feat(web): add a filter"),
            "<scope>[, <scope>]: <summary>",
        );
    }

    #[test]
    fn crate_name_as_scope_names_the_covering_scope() {
        assert_fails_with(&msg("df-web: fix the chevron"), "use the scope `web`");
    }

    #[test]
    fn unknown_scope_lists_the_allowed_scopes() {
        assert_fails_with(
            &msg("frontend: fix the chevron"),
            "allowed: web, control-plane",
        );
    }

    #[test]
    fn more_than_three_scopes_fail() {
        assert_fails_with(&msg("web, helm, ci, docs: x"), "at most 3 scopes");
    }

    #[test]
    fn summary_must_not_end_with_a_period() {
        assert_fails_with(&msg("web: fix it."), "period");
    }

    #[test]
    fn subject_without_a_colon_fails() {
        assert_fails_with(&msg("Update README.md"), "does not match");
    }

    #[test]
    fn type_with_attribution_passes() {
        let m = "web: add a filter\n\nType: feat\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n";
        assert!(errors(m).is_empty(), "{:?}", errors(m));
    }

    #[test]
    fn missing_type_lists_the_allowed_types() {
        assert_fails_with("web: add a filter\n\nBody.\n", "types: feat, fix");
        assert_fails_with("web: add a filter", "types: feat, fix");
    }

    #[test]
    fn unknown_type_fails() {
        assert_fails_with("web: x\n\nType: feature\n", "`feature` is unknown");
    }

    #[test]
    fn two_types_fail() {
        assert_fails_with("web: x\n\nType: feat\nType: fix\n", "exactly one");
    }

    #[test]
    fn type_outside_the_trailer_block_fails() {
        assert_fails_with("web: x\n\nType: fix\n\nMore text.\n", "trailer block");
    }

    #[test]
    fn breaking_trailer_with_continuation_passes() {
        let m = "helm: move probes\n\nType: feat\nBreaking: The probes moved to port 8081. Update custom\n  probes and network policies.\n";
        assert!(errors(m).is_empty(), "{:?}", errors(m));
    }

    #[test]
    fn empty_breaking_text_fails() {
        assert_fails_with(
            "web: x\n\nType: feat\nBreaking:\n",
            "`Breaking:` needs a text",
        );
    }

    #[test]
    fn old_breaking_footer_fails() {
        assert_fails_with(
            "web: x\n\nType: feat\nBREAKING CHANGE: it breaks\n",
            "Breaking: <text>",
        );
    }

    #[test]
    fn fixup_passes_the_hook_and_fails_the_range() {
        let m = "fixup! web: add a filter";
        assert!(check_message(m, Mode::Hook).is_empty());
        assert!(check_message("squash! web: x", Mode::Hook).is_empty());
        assert!(check_message("amend! web: x\n\nweb: y", Mode::Hook).is_empty());
        let e = check_message(m, Mode::Range);
        assert!(e[0].contains("squashed"), "{e:?}");
        assert!(!check_message("squash! web: x", Mode::Range).is_empty());
    }

    #[test]
    fn revert_needs_no_type_in_both_modes() {
        let m = "Revert \"web: add a filter\"\n\nThis reverts commit abc.\n";
        assert!(check_message(m, Mode::Hook).is_empty());
        assert!(check_message(m, Mode::Range).is_empty());
    }

    #[test]
    fn editor_comments_are_not_part_of_the_message() {
        let text = "web: x\n\nType: fix\n# Please enter the commit message\n";
        assert!(errors(&strip_comments(text)).is_empty());
    }

    #[test]
    fn wip_commits_pass_the_hook_and_fail_the_range() {
        let m = "wip(scope-prefixed-commits): iteration 1";
        assert!(check_message(m, Mode::Hook).is_empty());
        let e = check_message(m, Mode::Range);
        assert!(e[0].contains("`wip(...)`"), "{e:?}");
        assert!(e[0].contains("squashed"), "{e:?}");
    }

    #[test]
    fn deps_subjects_may_exceed_the_length_limit() {
        let long = format!("deps: update dependency {} to v1", "x".repeat(60));
        assert!(long.chars().count() > MAX_SUBJECT_CHARS);
        let m = format!("{long}\n\nType: deps\n");
        assert!(errors(&m).is_empty(), "{:?}", errors(&m));
        let sub = format!("deps/renovate: {}", "x".repeat(70));
        assert!(errors(&format!("{sub}\n\nType: deps")).is_empty());
        let other = format!("web: {}", "x".repeat(70));
        assert_fails_with(&format!("{other}\n\nType: feat"), "characters");
    }

    #[test]
    fn type_must_be_written_with_one_space() {
        assert_fails_with("web: x\n\nType:feat\n", "`Type: <type>`");
        assert_fails_with("web: x\n\nType:  fix\n", "`Type: <type>`");
        assert!(errors("web: x\n\nType: fix  \n").is_empty());
    }

    #[test]
    fn old_breaking_spellings_fail() {
        for key in ["BREAKING CHANGE", "BREAKING-CHANGE", "BREAKING"] {
            assert_fails_with(
                &format!("web: x\n\nType: feat\n{key}: it breaks\n"),
                "Breaking: <text>",
            );
        }
    }

    #[test]
    fn text_below_the_scissors_line_is_not_part_of_the_message() {
        let text = "web: verbose\n\nType: feat\n# ------------------------ >8 ------------------------\n# Do not modify or remove the line above.\ndiff --git a/x b/x\n+Type: refactor\n";
        assert_eq!(strip_comments(text), "web: verbose\n\nType: feat");
        assert!(errors(&strip_comments(text)).is_empty());
    }

    mod range {
        use std::path::Path;
        use std::process::Command;

        use super::super::*;

        fn git(dir: &Path, args: &[&str]) -> String {
            let out = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        }

        fn commit(dir: &Path, message: &str) {
            git(dir, &["commit", "--allow-empty", "-m", message]);
        }

        #[test]
        fn range_names_the_hash_and_subject_of_a_broken_commit() {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path();
            git(p, &["init", "-q", "-b", "main"]);
            commit(p, "web: base\n\nType: chore");
            git(p, &["switch", "-q", "-c", "topic"]);
            commit(p, "web: good\n\nType: feat");
            commit(p, "Update README.md");
            commit(p, "fixup! web: good");
            let head = git(p, &["rev-parse", "--short=8", "HEAD~1"]);

            let err = check_range(p, "main..topic").unwrap_err().to_string();
            assert!(err.contains(head.trim()), "{err}");
            assert!(err.contains("Update README.md"), "{err}");
            assert!(err.contains("fixup! web: good"), "{err}");
            assert!(check_range(p, "main..main").is_ok());
        }

        #[test]
        fn range_skips_merge_commits() {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path();
            git(p, &["init", "-q", "-b", "main"]);
            commit(p, "web: base\n\nType: chore");
            git(p, &["switch", "-q", "-c", "topic"]);
            commit(p, "web: topic\n\nType: feat");
            git(p, &["switch", "-q", "main"]);
            commit(p, "web: main\n\nType: feat");
            git(
                p,
                &["merge", "--no-ff", "-m", "Merge branch topic", "topic"],
            );
            assert!(check_range(p, "HEAD~1..HEAD").is_ok());
        }

        #[test]
        fn head_mode_checks_the_last_commit_and_lets_fixups_pass() {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path();
            git(p, &["init", "-q", "-b", "main"]);
            commit(p, "Update README.md");
            let args = ["--head".to_string()];
            let err = run(p, &args).unwrap_err().to_string();
            assert!(err.contains("Update README.md"), "{err}");
            commit(p, "fixup! web: good");
            assert!(run(p, &args).is_ok());
            commit(p, "web: good\n\nType: feat");
            assert!(run(p, &args).is_ok());
        }

        #[test]
        fn file_mode_passes_while_a_merge_is_in_progress() {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path();
            git(p, &["init", "-q", "-b", "main"]);
            commit(p, "web: base\n\nType: chore");
            git(p, &["switch", "-q", "-c", "topic"]);
            commit(p, "web: topic\n\nType: feat");
            git(p, &["switch", "-q", "main"]);
            commit(p, "web: main\n\nType: feat");
            let file = p.join("MSG");
            std::fs::write(&file, "Merge branch 'topic'\n").unwrap();
            let args = [file.to_string_lossy().into_owned()];
            assert!(run(p, &args).is_err());
            git(p, &["merge", "--no-ff", "--no-commit", "topic"]);
            assert!(run(p, &args).is_ok());
        }

        #[test]
        fn head_mode_passes_for_a_merge_commit() {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path();
            git(p, &["init", "-q", "-b", "main"]);
            commit(p, "web: base\n\nType: chore");
            git(p, &["switch", "-q", "-c", "topic"]);
            commit(p, "web: topic\n\nType: feat");
            git(p, &["switch", "-q", "main"]);
            commit(p, "web: main\n\nType: feat");
            git(
                p,
                &["merge", "--no-ff", "-m", "Merge branch 'topic'", "topic"],
            );
            assert!(run(p, &["--head".to_string()]).is_ok());
        }

        #[test]
        fn file_mode_reads_the_message_file() {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("MSG");
            std::fs::write(&file, "feat(web): x\n").unwrap();
            let arg = file.to_string_lossy().into_owned();
            assert!(run(dir.path(), std::slice::from_ref(&arg)).is_err());
            std::fs::write(&file, "web: x\n\nType: feat\n# comment\n").unwrap();
            assert!(run(dir.path(), &[arg]).is_ok());
        }
    }
}
