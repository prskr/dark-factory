//! What the control plane and the runtime agree on for the session state of a read-only
//! workspace (`read-only-workspace-emptydir`): the size limit and the rule for the declared
//! directories.

/// Largest compressed session state the runtime reports and the control plane stores. Below the
/// 16 MiB message limit of the agent channel.
pub const SESSION_STATE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// Why a declared session state directory is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid session state directory {0:?}: use a path below HOME without `.` or `..`")]
pub struct InvalidSessionStateDir(String);

/// Checks a directory of `AcpHarness.session_state_dirs`: relative to `HOME`, no leading `/`, and
/// no component that is empty, `.` or `..`. The check works on the raw string split at `/`
/// (`Path::components()` would silently drop `.` and empty components).
pub fn check_session_state_dir(dir: &str) -> Result<(), InvalidSessionStateDir> {
    let valid = !dir.contains('\0')
        && dir
            .split('/')
            .all(|component| !matches!(component, "" | "." | ".."));
    if valid {
        Ok(())
    } else {
        Err(InvalidSessionStateDir(dir.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_below_home_are_valid() {
        for dir in [".claude/projects", ".local/share/opencode", "a", "a.b/c..d"] {
            assert_eq!(check_session_state_dir(dir), Ok(()), "{dir}");
        }
    }

    #[test]
    fn absolute_empty_dot_and_dot_dot_components_are_invalid() {
        for dir in [
            "", "/", "/abs", "a//b", "a/", "./a", "a/./b", "a/.", "..", "a/../b", "a/..", ".",
            "a\0b",
        ] {
            assert!(check_session_state_dir(dir).is_err(), "{dir:?}");
        }
    }
}
