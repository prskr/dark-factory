//! Delegation without a forge webhook (`iter3-task-dependencies`, `just e2e-local`): a coordinator
//! creates an implementation and a review that depends on its completion; the review starts when
//! the implementation completes, the coordinator is woken by each child and relays the review to
//! the implementation for a second round. The children are found through the coordinator the test
//! created, by the marker of the prompt they were created with, never by a predicted key. Needs
//! the environment of `E2eEnv`, so the tests are ignored by default.

use anyhow::Result;
use df_core::TaskStatus;
use df_e2e::fixture;
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};

/// The prompt markers of `crates/fake-acp-agent/scripts/delegation.yaml` and `research.yaml`.
const IMPLEMENTATION: &str = "[impl]";
const REVIEW: &str = "[review]";
/// The markers of the stall scenario of `delegation.yaml`.
const STALL_COORDINATOR: &str = "[stall-coord]";
const STALL_CHILD: &str = "[stall-child]";

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn coordinator_delegates_implementation_and_review_and_relays_the_next_round() -> Result<()> {
    fixture::run(
        "coordinator_delegates_implementation_and_review_and_relays_the_next_round",
        |world| async move {
            let coordinator = world
                .session
                .create_task(
                    &world.env,
                    data::DELEGATION_PROJECT_KEY,
                    "[coordinator] Get the greeting written and reviewed.",
                    None,
                )
                .await?;

            // The implementation completes, which releases the review; both wake the coordinator,
            // whose relay of the review reopens the implementation for a second completion.
            // Neither child commits, so no run pushed its task branch: subtasks without a pull
            // request, Done at once instead of `in_review`.
            let implementation = world.child_of(&coordinator, IMPLEMENTATION).await?;
            let review = world.child_of(&coordinator, REVIEW).await?;
            world
                .wait_for_runs(&implementation, 2, TaskStatus::Completed)
                .await?;
            world
                .wait_for_runs(&review, 1, TaskStatus::Completed)
                .await?;
            for key in [&implementation, &review] {
                let status = db::task_status(&world.pool, key).await?;
                assert_eq!(status, TaskStatus::Completed, "{key}");
            }
            let wakeups = db::system_messages(
                &world.pool,
                &coordinator,
                df_core::system_reason::CHILD_ENDED,
            )
            .await?;
            assert_eq!(wakeups.len(), 3, "{wakeups:?}");
            assert!(
                wakeups
                    .iter()
                    .any(|m| m.contains("Review done, two findings."))
            );
            assert_eq!(db::agent_messages(&world.pool, &implementation).await?, 1);
            assert_eq!(
                db::children(&world.pool, &coordinator).await?,
                [implementation.clone(), review.clone()],
                "the coordinator created exactly these two, in this order"
            );

            world.session.open_task(&world.env, &review).await?;
            world.session.open_dependencies().await?;
            world.session.expect_text("Waits for", UI_TIMEOUT).await?;
            world.session.expect_text("satisfied", UI_TIMEOUT).await
        },
    )
    .await
}

/// A stalled child is continued by its coordinator (`wake-parent-on-stopped-subtask`, spec
/// scenario "Continue in the open run"): the child ends its turn without `complete_task` and
/// stalls, the stalled-child message wakes the coordinator, and its "continue" starts the next
/// turn, in which the child completes. The e2e instance runs with `runs.keepAliveSeconds: 0` (a
/// run ends with its turn), so that next turn is in a new run that resumes the same harness
/// session; the same-run continuation is covered by the df-db test
/// `the_parent_is_told_of_two_stalls_and_the_third_waits_for_a_person`.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_stalled_child_is_continued_by_its_coordinator() -> Result<()> {
    fixture::run(
        "a_stalled_child_is_continued_by_its_coordinator",
        |world| async move {
            let coordinator = world
                .session
                .create_task(
                    &world.env,
                    data::DELEGATION_PROJECT_KEY,
                    &format!("{STALL_COORDINATOR} Get the greeting written."),
                    None,
                )
                .await?;
            let child = world.child_of(&coordinator, STALL_CHILD).await?;

            // The child ends its turn without `complete_task`: it stalls, and the message wakes
            // the coordinator, which continues the child.
            let stalls = eventually(
                "the stalled-child message on the coordinator",
                RUN_TIMEOUT,
                || async {
                    let messages = db::system_messages(
                        &world.pool,
                        &coordinator,
                        df_core::system_reason::CHILD_STALLED,
                    )
                    .await?;
                    Ok((!messages.is_empty()).then_some(messages))
                },
            )
            .await?;
            assert_eq!(stalls.len(), 1, "{stalls:?}");
            let message = &stalls[0];
            // The content is stored as JSON blocks, which escapes the quotes of the title; the
            // assertions match the text around them.
            assert!(message.contains(&format!("{child} ")), "{message}");
            assert!(message.contains("Stalling greeting"), "{message}");
            assert!(
                message.contains("stopped without calling complete_task"),
                "{message}"
            );
            assert!(message.contains("Stall 1 of 3 in a row"), "{message}");
            assert!(
                message.contains("> Wrote the greeting. Next I would write the tests."),
                "{message}"
            );

            // The coordinator's "continue" reaches the child (one agent message) and the child
            // completes in the turn it starts. With `keepAliveSeconds: 0` the stalled run ended
            // with its turn, so the next turn is in a new run that resumes the same session.
            world
                .wait_for_runs(&child, 1, TaskStatus::Completed)
                .await?;
            assert_eq!(db::agent_messages(&world.pool, &child).await?, 1);
            let runs = db::runs(&world.pool, &child).await?;
            assert_eq!(runs.len(), 2, "{runs:?}");
            assert_eq!(runs[0].outcome, Some(df_core::RunOutcome::EndTurn));
            assert_eq!(runs[1].outcome, Some(df_core::RunOutcome::Completed));
            assert_eq!(
                runs[0].harness_session_id, runs[1].harness_session_id,
                "the new run resumes the same harness session"
            );
            Ok(())
        },
    )
    .await
}

/// Hand-over with an artifact (`iter3-artifacts`, demo step 5): the researcher writes
/// `findings.md`, its completion wakes the coordinator with the artifact in the message, the
/// coordinator reads it, and the artifact shows in the UI.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_researcher_hands_its_findings_to_the_coordinator_as_an_artifact() -> Result<()> {
    fixture::run(
        "a_researcher_hands_its_findings_to_the_coordinator_as_an_artifact",
        |world| async move {
            let tasks = world.start_research().await?;
            let (coordinator, researcher) = (tasks.coordinator, tasks.researcher);
            let artifact = format!("{researcher}/{}", data::RESEARCH_ARTIFACT);
            eventually(
                "the coordinator to read the findings",
                RUN_TIMEOUT,
                || async {
                    let reads =
                        db::artifact_reads(&world.pool, &researcher, data::RESEARCH_ARTIFACT)
                            .await?;
                    Ok((reads > 0).then_some(()))
                },
            )
            .await?;
            let wakeups = db::system_messages(
                &world.pool,
                &coordinator,
                df_core::system_reason::CHILD_ENDED,
            )
            .await?;
            assert!(wakeups.iter().any(|m| m.contains(&artifact)), "{wakeups:?}");

            world.session.open_task(&world.env, &researcher).await?;
            world.session.expect_text("Artifacts", UI_TIMEOUT).await?;
            world
                .session
                .page
                .goto(
                    &format!(
                        "{}/tasks/{researcher}/artifacts/{}",
                        world.env.base_url,
                        data::RESEARCH_ARTIFACT
                    ),
                    None,
                )
                .await?;
            world
                .session
                .expect_text(data::RESEARCH_FINDING, UI_TIMEOUT)
                .await
        },
    )
    .await
}
