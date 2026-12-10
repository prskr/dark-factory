//! The path rules of skill delivery (`iter4-skills` design D5), shared by a `df-core` test (which
//! checks every harness profile) and the runtime (which checks every `Assign` again before it
//! removes or writes anything): every skill path is relative with normal components, and the
//! directories below `HOME` neither overlap each other nor a harness file.

use thiserror::Error;

/// Why the skill paths of a harness are invalid.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SkillPathError {
    #[error("skill path `{0}` is not a relative path of normal components")]
    Invalid(String),
    #[error("other global skill directories need a skill directory")]
    OtherDirsWithoutSkillsDir,
    #[error("skill directory `{skill_dir}` overlaps `{other}`")]
    Overlap { skill_dir: String, other: String },
}

/// Whether `path` is relative and has one or more normal components: none empty, `.` or `..`, no
/// NUL byte.
pub fn is_normal_relative_path(path: &str) -> bool {
    !path.contains('\0')
        && !path.is_empty()
        && path
            .split('/')
            .all(|component| !matches!(component, "" | "." | ".."))
}

/// Whether two relative paths are equal or one is an ancestor of the other, compared by
/// components.
pub fn paths_overlap(first: &str, second: &str) -> bool {
    first
        .split('/')
        .zip(second.split('/'))
        .all(|(left, right)| left == right)
}

/// Checks the skill paths of a harness: every entry is relative with normal components, a harness
/// without `skills_dir` has no `other_home_skill_dirs`, and `skills_dir` and the other directories
/// below `HOME` neither overlap each other nor one of the `harness_files` (relative to `HOME`).
pub fn check_skill_paths(
    skills_dir: Option<&str>,
    other_home_skill_dirs: &[&str],
    repository_skill_dirs: &[&str],
    harness_files: &[&str],
) -> Result<(), SkillPathError> {
    let home_dirs: Vec<&str> = skills_dir
        .into_iter()
        .chain(other_home_skill_dirs.iter().copied())
        .collect();
    let all = home_dirs.iter().chain(repository_skill_dirs);
    if let Some(bad) = all.into_iter().find(|path| !is_normal_relative_path(path)) {
        return Err(SkillPathError::Invalid((*bad).to_string()));
    }
    if skills_dir.is_none() && !other_home_skill_dirs.is_empty() {
        return Err(SkillPathError::OtherDirsWithoutSkillsDir);
    }
    for (index, dir) in home_dirs.iter().enumerate() {
        let later = home_dirs.iter().skip(index + 1);
        let clash = later
            .chain(harness_files)
            .find(|other| paths_overlap(dir, other));
        if let Some(other) = clash {
            return Err(SkillPathError::Overlap {
                skill_dir: (*dir).to_string(),
                other: (*other).to_string(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_have_only_normal_components() {
        for ok in [".claude/skills", "a", ".config/opencode/skills"] {
            assert!(is_normal_relative_path(ok), "{ok}");
        }
        for bad in ["", ".", "..", "/a", "a/", "a//b", "a/./b", "a/../b", "a\0b"] {
            assert!(!is_normal_relative_path(bad), "{bad:?}");
        }
    }

    #[test]
    fn paths_overlap_when_equal_or_one_is_an_ancestor() {
        assert!(paths_overlap(".claude", ".claude/CLAUDE.md"));
        assert!(paths_overlap(".claude/CLAUDE.md", ".claude"));
        assert!(paths_overlap(".claude", ".claude"));
        assert!(!paths_overlap(".claude/skills", ".claude/CLAUDE.md"));
        assert!(!paths_overlap(".claude", ".claudeX"));
    }

    #[test]
    fn a_skill_directory_that_contains_a_harness_file_is_an_overlap() {
        let result = check_skill_paths(Some(".claude"), &[], &[], &[".claude/CLAUDE.md"]);
        assert!(matches!(result, Err(SkillPathError::Overlap { .. })));
    }

    #[test]
    fn skill_directories_that_overlap_each_other_are_an_overlap() {
        let result = check_skill_paths(Some(".claude/skills"), &[".claude/skills/x"], &[], &[]);
        assert!(matches!(result, Err(SkillPathError::Overlap { .. })));
    }

    #[test]
    fn other_directories_need_a_skill_directory() {
        assert_eq!(
            check_skill_paths(None, &[".agents/skills"], &[], &[]),
            Err(SkillPathError::OtherDirsWithoutSkillsDir)
        );
        assert_eq!(check_skill_paths(None, &[], &[], &[]), Ok(()));
    }

    #[test]
    fn a_repository_directory_must_be_a_normal_relative_path() {
        let result = check_skill_paths(Some(".claude/skills"), &[], &["../x"], &[]);
        assert_eq!(result, Err(SkillPathError::Invalid("../x".into())));
    }
}
