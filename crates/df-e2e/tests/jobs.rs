//! Jobs that outlive their turn (`run-job-tool`, `just e2e-local`): the agent of a task or chat
//! starts a job with `run_job` and ends its turn; the job's end wakes it with the `job.ended`
//! message. The script is `crates/fake-acp-agent/scripts/chat.yaml`. Needs the environment of
//! `E2eEnv`, so the test is ignored by default.

use anyhow::Result;
use df_core::{RunState, TaskStatus};
use df_e2e::fixture;
use df_e2e::fixture::World;
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};

/// What the script says in the turn the `job.ended` message starts.
const JOB_NOTED: &str = "The job ended.";

/// The transcript shows the `job.ended` message with the author "Job", and the agent got it: the
/// message holds the exit code and the tail of the log. Returns the stored content of the message;
/// its line breaks are escaped.
async fn expect_job_end(world: &World, key: &str) -> Result<String> {
    world
        .session
        .expect_region_text("#transcript", JOB_NOTED, RUN_TIMEOUT)
        .await?;
    for shown in ["Job ·", "ended with exit code 3 after"] {
        world
            .session
            .expect_region_text("#transcript", shown, UI_TIMEOUT)
            .await?;
    }
    let mut messages =
        db::system_messages(&world.pool, key, df_core::system_reason::JOB_ENDED).await?;
    assert_eq!(
        messages.len(),
        1,
        "one message for the one job: {messages:?}"
    );
    let message = messages.remove(0);
    assert!(
        message.contains(r"done\n```"),
        "the tail of the log: {message}"
    );
    Ok(message)
}

/// Spec `run-orchestration`, "Awaiting a job reported" and "Job message wakes the run"; `jobs`,
/// "Job ends while the run waits" and "Message shown in the transcript"; `factory-tools`, "Job call
/// not stored" (the transcript has the harness's call with the command). The instance runs with
/// `runs.keepAliveSeconds: 0`: without the job wait the run would be released with its turn.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_job_that_outlives_its_turn_wakes_the_agent() -> Result<()> {
    fixture::run(
        "a_job_that_outlives_its_turn_wakes_the_agent",
        |world| async move {
            let key = world
                .session
                .create_task(
                    &world.env,
                    data::CHAT_PROJECT_KEY,
                    "[job] Run the tests.",
                    None,
                )
                .await?;

            eventually("the run to wait for its job", RUN_TIMEOUT, || async {
                let runs = db::runs(&world.pool, &key).await?;
                Ok(runs
                    .iter()
                    .any(|run| run.state == RunState::AwaitingJob)
                    .then_some(()))
            })
            .await?;
            assert_eq!(
                db::task_status(&world.pool, &key).await?,
                TaskStatus::Running
            );
            world.session.open_runs().await?;
            world
                .session
                .expect_region_text("#runs", "Waiting for job", UI_TIMEOUT)
                .await?;

            let message = expect_job_end(&world, &key).await?;
            assert!(message.contains(r"```text\ndone\n```"), "{message}");
            let calls = db::transcript_items_containing_both(
                &world.pool,
                &key,
                "mcp__factory__run_job",
                "sleep 20; echo done; exit 3",
            )
            .await?;
            assert_eq!(calls, 1, "the run_job call with its command");
            world.wait_for_status(&key, TaskStatus::Waiting).await?;
            let runs = db::runs(&world.pool, &key).await?;
            assert_eq!(runs.len(), 1, "the job's end woke the same run: {runs:?}");
            Ok(())
        },
    )
    .await
}

/// Spec `chats`, "Job from a chat": the job runs in the chat's read-only checkout (the base branch,
/// detached, no task branch), and the chat timeline shows the `job.ended` message.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_job_from_a_chat_shows_its_end_in_the_chat_timeline() -> Result<()> {
    fixture::run(
        "a_job_from_a_chat_shows_its_end_in_the_chat_timeline",
        |world| async move {
            let chat = world
                .session
                .create_chat(
                    &world.env,
                    data::CHAT_PROJECT_KEY,
                    "[chat-job] Run the tests.",
                )
                .await?;

            let message = expect_job_end(&world, &chat).await?;
            for shown in [r"```text\n/data/repo\nHEAD\n", "origin/main"] {
                assert!(message.contains(shown), "{shown}: {message}");
            }
            world.wait_for_status(&chat, TaskStatus::Waiting).await
        },
    )
    .await
}
