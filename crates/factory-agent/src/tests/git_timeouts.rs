//! The two time limits of Git commands: network commands (clone, fetch, push, and a checkout
//! of a blobless clone that fetches blobs) run under their own, longer limit; local commands keep
//! the short one. The Git program is a script that never ends, and the clock is paused: it
//! advances at once to the limit that expires, so no test waits. (A paused clock can't show that a
//! command *within* its limit runs to its end, as it would advance past that limit too; each test
//! names the limit that expired instead, and the two limits differ.)

use std::path::Path;
use std::time::Duration;

use crate::git::Git;

const LOCAL: Duration = Duration::from_secs(5);
const NETWORK: Duration = Duration::from_secs(7);

/// A Git wrapper whose program sleeps for an hour.
fn hanging_git(dir: &Path) -> Git {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join("hanging-git");
    std::fs::write(&program, "#!/bin/sh\nexec sleep 3600\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    Git::new(&repo)
        .with_program(program)
        .with_hooks_empty_dir(dir)
        .with_global_gitconfig(dir.join("gitconfig"))
        .with_retry_delays(Vec::new())
        .with_timeouts(LOCAL, NETWORK)
}

#[tokio::test(start_paused = true)]
async fn a_local_command_runs_under_the_local_limit() {
    let temp = tempfile::tempdir().unwrap();

    let error = hanging_git(temp.path())
        .run_cmd(&["rev-parse", "--git-dir"])
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("timed out after 5s"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_network_command_runs_under_the_network_limit() {
    let temp = tempfile::tempdir().unwrap();

    let error = hanging_git(temp.path())
        .run_network_cmd(&["fetch", "origin"])
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("timed out after 7s"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_checkout_that_fetches_blobs_counts_as_a_network_command() {
    let temp = tempfile::tempdir().unwrap();

    let error = hanging_git(temp.path())
        .network_output(&["checkout", "--detach", "origin/main"])
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("timed out after 7s"), "{error}");
}
