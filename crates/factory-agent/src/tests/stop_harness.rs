//! Stopping the harness takes its background processes with it (design D4: nothing may run
//! while the session files are packed).

use std::time::Duration;

use crate::runner::stop_harness;

/// Whether the process is gone: not there, or only waiting to be reaped.
fn is_gone(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with('Z'))
    })
}

#[tokio::test]
async fn a_background_process_of_the_harness_is_gone_after_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("background.pid");
    // The harness starts a background process and exits, as a leader of its own process group.
    let mut harness = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(format!("sleep 300 & echo $! > {}", pid_file.display()))
        .process_group(0)
        .spawn()
        .unwrap();
    // Waits for the shell to write the pid of its background process.
    let pid = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse::<u32>()
            {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the shell wrote the pid of its background process within 10 s");
    assert!(!is_gone(pid), "the background process runs");

    stop_harness(&mut harness, Duration::from_secs(5)).await;

    for _ in 0..100 {
        if is_gone(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the background process {pid} survived the stop");
}

#[tokio::test]
async fn a_harness_that_does_not_exit_within_the_grace_is_killed() {
    let mut harness = tokio::process::Command::new("sleep")
        .arg("300")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = harness.id().unwrap();

    stop_harness(&mut harness, Duration::from_millis(100)).await;

    assert!(harness.try_wait().unwrap().is_some());
    assert!(is_gone(pid));
}
