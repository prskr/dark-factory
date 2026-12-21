//! Session state in a run (`read-only-workspace-emptydir` design D3, D4, D5): the stored state is
//! restored before the harness starts, the files of a run that ran a turn are packed at its end.

use std::path::PathBuf;

use df_proto::agent::v1::{AgentMessage, RunOutcome, RunReport, agent_message};
use df_proto::transcript::v1::event::Kind as EventKind;

use super::RunScenario;
use super::session_pack::entries_of;
use crate::session_state::{NOTICE_RESTORE_FAILED, pack};

const DIRS: [&str; 1] = [".claude/projects"];
const SCRIPT: &str = r#"
sessions:
  new:
    - - say: "old answer"
      - end: end_turn
  loaded:
    - - say: "new answer"
      - end: end_turn
"#;

/// The archive of a previous run whose session `session_id` the fake agent kept.
fn archive_of_session(session_id: &str) -> Vec<u8> {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude/projects/fake-acp-agent");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(session_id), "").unwrap();
    let packed = pack(home.path(), &DIRS.map(ToString::to_string));
    assert!(!packed.archive.is_empty());
    packed.archive
}

fn run_report(messages: &[AgentMessage]) -> &RunReport {
    messages
        .iter()
        .find_map(|message| match &message.body {
            Some(agent_message::Body::RunReport(report)) => Some(report),
            _ => None,
        })
        .expect("a RunReport")
}

fn notice_codes(messages: &[AgentMessage]) -> Vec<&str> {
    messages
        .iter()
        .filter_map(|message| match &message.body {
            Some(agent_message::Body::TranscriptEvent(event)) => match &event.kind {
                Some(EventKind::Notice(notice)) => Some(notice.code.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_stored_session_state_is_restored_before_the_harness_starts_and_the_session_loads() {
    let Some(scenario) = RunScenario::new("run-restore", SCRIPT) else {
        return;
    };
    let (_, messages) = scenario
        .empty_prompt()
        .session_state(&DIRS, &archive_of_session("sess-1"))
        .continuation("sess-1", "old")
        .release_up_front()
        .run(|_, _| {})
        .await;

    let codes = notice_codes(&messages);
    assert!(!codes.contains(&NOTICE_RESTORE_FAILED), "{codes:?}");
    assert!(
        !codes.contains(&"harness.session_resume_failed"),
        "{codes:?}"
    );
    // The fake agent fails `session/load` without its session file below `HOME`.
    assert_eq!(run_report(&messages).harness_session_id, "sess-1");
}

#[tokio::test]
async fn a_failed_restore_starts_a_new_session_with_the_summary_and_never_loads() {
    let Some(scenario) = RunScenario::new("run-restore-fails", SCRIPT) else {
        return;
    };
    // Without its files `session/load` of `sess-1` would fail with `harness.session_resume_failed`:
    // the notice's absence shows that no load was tried.
    let (_, messages) = scenario
        .empty_prompt()
        .session_state(&DIRS, b"not a zstd archive")
        .continuation("sess-1", "earlier work")
        .release_up_front()
        .run(|_, _| {})
        .await;

    let codes = notice_codes(&messages);
    assert!(codes.contains(&NOTICE_RESTORE_FAILED), "{codes:?}");
    assert!(codes.contains(&"context_compacted"), "{codes:?}");
    assert!(
        !codes.contains(&"harness.session_resume_failed"),
        "{codes:?}"
    );
    assert_ne!(run_report(&messages).harness_session_id, "sess-1");
}

#[tokio::test]
async fn a_run_that_ran_a_turn_reports_the_packed_session_files() {
    let Some(scenario) = RunScenario::new("run-pack", SCRIPT) else {
        return;
    };

    let (result, messages) = scenario
        .session_state(&DIRS, &[])
        .release_up_front()
        .run(|_, _| {})
        .await;

    assert_eq!(result.outcome, RunOutcome::EndTurn);
    let report = run_report(&messages);
    let archive = report
        .session_state
        .as_ref()
        .expect("the session state is set");
    let session = format!(
        ".claude/projects/fake-acp-agent/{}",
        report.harness_session_id
    );
    let paths: Vec<_> = entries_of(&archive.archive)
        .into_iter()
        .map(|(path, _, _)| path)
        .collect();
    assert!(paths.contains(&session), "{session} in {paths:?}");
}

#[tokio::test]
async fn a_session_that_fails_before_the_first_turn_leaves_the_session_state_unset() {
    let Some(scenario) = RunScenario::new("run-no-turn", SCRIPT) else {
        return;
    };

    let (result, messages) = scenario
        .session_state(&DIRS, &[])
        .harness_bin(PathBuf::from("false"))
        .run(|_, _| {})
        .await;

    assert_eq!(result.outcome, RunOutcome::Failed);
    assert_eq!(run_report(&messages).session_state, None);
}

#[tokio::test]
async fn a_run_without_declared_directories_reports_no_session_state() {
    let Some(scenario) = RunScenario::new("run-no-dirs", SCRIPT) else {
        return;
    };

    let (_, messages) = scenario.release_up_front().run(|_, _| {}).await;

    assert_eq!(run_report(&messages).session_state, None);
}

#[tokio::test]
async fn an_invalid_declared_directory_fails_the_run_before_the_harness_starts() {
    let Some(scenario) = RunScenario::new("run-bad-dir", SCRIPT) else {
        return;
    };
    let (result, messages) = scenario
        .session_state(&["../escape"], &[])
        .release_up_front()
        .run(|_, _| {})
        .await;

    assert_eq!(result.outcome, RunOutcome::Failed);
    assert!(
        result.run_report.detail.contains("../escape"),
        "{}",
        result.run_report.detail
    );
    assert_eq!(run_report(&messages).session_state, None);
    // A started harness opens its session and moves the run to `running`.
    assert!(
        !messages
            .iter()
            .any(|message| matches!(message.body, Some(agent_message::Body::PhaseChanged(_)))),
        "the harness never started"
    );
}

#[tokio::test]
async fn a_mistral_vibe_session_is_packed_at_run_end_and_restored_in_a_new_pod() {
    // Scenario "Resume a read-only workspace in a new pod" of the `mistral-vibe` profile
    // (`mistral-vibe-harness`): its session state directory is `.vibe/logs/session` (design D3).
    // Run 1 packs it at its end; run 2 in a new pod restores it before the harness starts and
    // `session/load` replays the conversation. The fake agent keeps its session files where the
    // profile declares them (`FAKE_ACP_SESSION_DIR`).
    const VIBE_DIRS: [&str; 1] = [".vibe/logs/session"];

    // Run 1: the harness writes its session below `.vibe/logs/session`, and the run packs it.
    let Some(first) = RunScenario::new("run-vibe-session-pack", SCRIPT) else {
        return;
    };
    let (result, messages) = first
        .harness_env("FAKE_ACP_SESSION_DIR", ".vibe/logs/session")
        .session_state(&VIBE_DIRS, &[])
        .release_up_front()
        .run(|_, _| {})
        .await;

    assert_eq!(result.outcome, RunOutcome::EndTurn);
    let report = run_report(&messages);
    let session_id = report.harness_session_id.clone();
    let archive = report
        .session_state
        .as_ref()
        .expect("the session state is packed")
        .archive
        .clone();
    let session_file = format!(".vibe/logs/session/{session_id}");
    let paths: Vec<_> = entries_of(&archive)
        .into_iter()
        .map(|(path, _, _)| path)
        .collect();
    assert!(paths.contains(&session_file), "{session_file} in {paths:?}");

    // Run 2 in a new pod (a fresh `HOME`) with the stored state and the session id of run 1.
    let Some(second) = RunScenario::new("run-vibe-session-restore", SCRIPT) else {
        return;
    };
    let (_, messages) = second
        .harness_env("FAKE_ACP_SESSION_DIR", ".vibe/logs/session")
        .empty_prompt()
        .session_state(&VIBE_DIRS, &archive)
        .continuation(&session_id, "old")
        .release_up_front()
        .run(|_, _| {})
        .await;

    let codes = notice_codes(&messages);
    assert!(!codes.contains(&NOTICE_RESTORE_FAILED), "{codes:?}");
    assert!(
        !codes.contains(&"harness.session_resume_failed"),
        "{codes:?}"
    );
    // The fake agent fails `session/load` without its session file below `HOME`.
    assert_eq!(run_report(&messages).harness_session_id, session_id);
}
