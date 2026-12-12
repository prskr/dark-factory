//! A chat keeps its harness session without a volume (`read-only-workspace-emptydir`,
//! `just e2e-local`): its run is released with its turn (`runs.chatKeepAliveSeconds: 0`), the next
//! message starts a new pod, which has no `PersistentVolumeClaim`, the session files travel with the
//! control plane and the harness loads the session. No `context_compacted` notice appears. The
//! script is `crates/fake-acp-agent/scripts/chat.yaml` (markers `[chat-hello]` and `[chat-again]`).
//! Needs the environment of `E2eEnv`, so the test is ignored by default.

use std::sync::Arc;

use anyhow::Result;
use df_core::TaskStatus;
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db, kube};

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_chat_loads_its_session_in_a_new_pod_without_a_volume() -> Result<()> {
    fixture::run(
        "a_chat_loads_its_session_in_a_new_pod_without_a_volume",
        |world: Arc<World>| async move {
            let chat = world
                .session
                .create_chat(
                    &world.env,
                    data::CHAT_PROJECT_KEY,
                    "[chat-hello] Say hello.",
                )
                .await?;
            world
                .session
                .expect_text("Hello from the chat.", RUN_TIMEOUT)
                .await?;
            // Run 1 wrote a file outside the session directories: the check of run 2 below only
            // means something if that write worked.
            world
                .session
                .expect_text("notes:written", UI_TIMEOUT)
                .await?;
            world.wait_for_status(&chat, TaskStatus::Waiting).await?;

            // The idle window is 0: run 1 ends with its turn and its pod goes away.
            let first = eventually("run 1 of the chat to end", RUN_TIMEOUT, || async {
                let runs = db::runs(&world.pool, &chat).await?;
                Ok(runs
                    .into_iter()
                    .find(|run| run.number == 1 && run.state.is_terminal()))
            })
            .await?;
            assert!(
                !first.harness_session_id.is_empty(),
                "run 1 reported its session"
            );

            // The next message starts run 2 in a new pod; it loads the session of run 1.
            world
                .session
                .send_message("[chat-again] Are you still there?")
                .await?;
            world
                .session
                .expect_text("Welcome back to the chat.", RUN_TIMEOUT)
                .await?;
            // `/data` of the new pod is empty: the file run 1 wrote to its home is gone, only the
            // session files travelled.
            // The text of the turn is on the page already.
            world.session.expect_text("notes:no", UI_TIMEOUT).await?;
            assert_eq!(
                db::transcript_events_containing(&world.pool, &chat, "notes:yes").await?,
                0,
                "a file outside the session directories reached the next pod"
            );
            // The session id is recorded when the run ends, which the idle window of 0 does at once.
            let second = eventually("run 2 of the chat to end", RUN_TIMEOUT, || async {
                let runs = db::runs(&world.pool, &chat).await?;
                Ok(runs
                    .into_iter()
                    .find(|run| run.number == 2 && run.state.is_terminal()))
            })
            .await?;
            assert_eq!(
                second.harness_session_id, first.harness_session_id,
                "run 2 loaded the session of run 1"
            );
            for notice in ["context_compacted", "harness.session_resume_failed"] {
                assert_eq!(
                    db::transcript_events_containing(&world.pool, &chat, notice).await?,
                    0,
                    "no `{notice}` notice in the transcript"
                );
            }
            assert_eq!(
                kube::volume_claims_of(&world.env, &chat).await?,
                Vec::<String>::new(),
                "a chat has no PersistentVolumeClaim"
            );
            Ok(())
        },
    )
    .await
}
