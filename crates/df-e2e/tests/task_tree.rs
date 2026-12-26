//! The task tree (`iter3-task-tree`, demo steps 1 and 4, `just e2e-local`): a reviewer that builds on
//! the implementation's branch, a feature agent that merges the pull requests of its iterations
//! into its own branch while the next iteration starts on the merge, and the "Mark done"
//! confirmation of a parent with an open subtask (`subtask-closing-and-deadlocks` 4.3). The
//! children are found through the coordinator the test created, by the marker of the prompt they
//! were created with, never by a predicted key. Needs the environment of `E2eEnv`, so the tests are
//! ignored by default.

use anyhow::{Context, Result};
use df_core::TaskStatus;
use df_e2e::browser::{STATUS_BUTTON, button_in, expect_text_in};
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, Locator};

/// The prompt markers of the coordinators in `crates/fake-acp-agent/scripts/task-tree.yaml`.
const REVIEW_COORDINATOR: &str = "[tt-coord-review]";
const FEATURE_COORDINATOR: &str = "[tt-coord-feature]";

/// Demo step 1 (`task-tree` "Effective base branch"): the reviewer is created with the
/// implementation as `base_task`, so its workspace contains the implementation's commit.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_reviewer_based_on_the_implementation_finds_its_commit_in_its_workspace() -> Result<()> {
    fixture::run(
        "a_reviewer_based_on_the_implementation_finds_its_commit_in_its_workspace",
        |world| async move {
            let coordinator = world
                .session
                .create_task(
                    &world.env,
                    data::TASK_TREE_PROJECT_KEY,
                    &format!("{REVIEW_COORDINATOR} Get the implementation reviewed."),
                    None,
                )
                .await?;

            let implementation = world
                .child_of(&coordinator, data::TASK_TREE_IMPLEMENTATION)
                .await?;
            let review = world.child_of(&coordinator, data::TASK_TREE_REVIEW).await?;
            // The review commits nothing, so no run pushed its task branch: a subtask without a
            // pull request, Done at once instead of `in_review`.
            world
                .wait_for_runs(&review, 1, TaskStatus::Completed)
                .await?;

            assert_eq!(
                db::base_task_of(&world.pool, &review).await?.as_deref(),
                Some(implementation.as_str())
            );
            // The reviewer's script lists its `git log`: the implementation's commit is in it.
            assert!(
                db::transcript_items_containing(&world.pool, &review, data::TASK_TREE_COMMIT)
                    .await?
                    > 0,
                "the reviewer's workspace has the commit of {implementation}"
            );
            world.session.open_task(&world.env, &review).await?;
            world.session.expect_text("Base task", UI_TIMEOUT).await?;
            world.session.expect_text(&implementation, UI_TIMEOUT).await
        },
    )
    .await
}

/// Demo step 4 (`task-tree` "Merging subtask PRs", "Merge outcome", "Open subtasks"): the feature
/// agent creates two iterations on its own branch, the second after the first is done. It merges
/// each pull request itself, so the second iteration starts on the merge, and its own draft pull
/// request into the default branch appears.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_feature_agent_merges_its_iterations_and_the_next_one_starts_on_the_merge() -> Result<()>
{
    fixture::run(
        "a_feature_agent_merges_its_iterations_and_the_next_one_starts_on_the_merge",
        |world| async move {
            let feature = world
                .session
                .create_task(
                    &world.env,
                    data::TASK_TREE_PROJECT_KEY,
                    &format!("{FEATURE_COORDINATOR} Build the feature in two iterations."),
                    None,
                )
                .await?;
            let one = world
                .child_of(&feature, data::TASK_TREE_ITERATION_ONE)
                .await?;
            let two = world
                .child_of(&feature, data::TASK_TREE_ITERATION_TWO)
                .await?;

            // Both iterations end done through the feature agent's merges, then the feature agent
            // completes: it could not while an iteration's pull request was open.
            for key in [&one, &two] {
                world.wait_for_status(key, TaskStatus::Completed).await?;
                assert!(
                    db::pull_request_merged(&world.pool, key).await?,
                    "the merge of {key} is recorded"
                );
                assert_eq!(
                    db::base_task_of(&world.pool, key).await?.as_deref(),
                    Some(feature.as_str())
                );
            }
            // The feature agent's run ended `completed`. Its status is not checked: the merge of the
            // second iteration wakes it once more (the iteration is done), and that turn ends
            // without completing.
            eventually(
                &format!("the feature agent {feature} to complete a run"),
                RUN_TIMEOUT,
                || async {
                    Ok((db::completed_runs(&world.pool, &feature).await? >= 1).then_some(()))
                },
            )
            .await?;

            // The second iteration's workspace contained the first one's commit.
            assert!(
                db::transcript_items_containing(&world.pool, &two, "Add iteration one file")
                    .await?
                    > 0
            );
            // The feature branch has both iterations, and its pull request targets the default branch.
            let branch = format!("factory/task/{feature}");
            // A `pr.sync` job opens it, asynchronously.
            let pull = eventually(
                &format!("the pull request of {branch} into {}", data::BASE_BRANCH),
                RUN_TIMEOUT,
                || async { world.forgejo.pull_of(data::BASE_BRANCH, &branch).await },
            )
            .await?;
            assert_eq!(pull["base"]["ref"], data::BASE_BRANCH);

            world.session.open_task(&world.env, &feature).await?;
            world.session.open_subtasks_tab().await?;
            world
                .session
                .expect_region_text("#panel-subtasks", "2 of 2 done", UI_TIMEOUT)
                .await
        },
    )
    .await
}

/// Starts the coordinator of the "Mark done" confirmation scenarios (`task-ui` "Mark done asks
/// before it cancels subtasks"): it creates one subtask and ends its turn without completing, so
/// the coordinator waits with the subtask open; the subtask ends its turn without completing too
/// and waits as well. Returns the coordinator and the subtask.
async fn start_mark_done_flow(world: &World) -> Result<(String, String)> {
    let coordinator = world
        .session
        .create_task(
            &world.env,
            data::TASK_TREE_PROJECT_KEY,
            &format!(
                "{} Mark a task done with an open subtask.",
                data::TASK_TREE_MARK_DONE_COORDINATOR
            ),
            None,
        )
        .await?;
    let subtask = world
        .child_of(&coordinator, data::TASK_TREE_MARK_DONE_SUBTASK)
        .await?;
    world
        .wait_for_status(&coordinator, TaskStatus::Waiting)
        .await?;
    world.wait_for_status(&subtask, TaskStatus::Waiting).await?;
    Ok((coordinator, subtask))
}

/// Presses "Mark done" in the status select of the open task page and waits for the confirmation
/// dialog of `task-ui` "Mark done asks before it cancels subtasks", which names the subtask it
/// would cancel. Returns the dialog.
async fn press_mark_done(world: &World, coordinator: &str, subtask: &str) -> Result<Locator> {
    let page = &world.session.page;
    world.session.open_task(&world.env, coordinator).await?;
    page.locator(STATUS_BUTTON)
        .click(None)
        .await
        .context("open the status menu")?;
    button_in(&page.locator("#task-details"), "Mark done")
        .click(None)
        .await
        .context("press Mark done")?;
    let dialog = page.get_by_role(AriaRole::Dialog, None);
    expect(dialog.clone())
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("the confirmation dialog")?;
    expect_text_in(&dialog, &format!("Mark {coordinator} done?"), UI_TIMEOUT).await?;
    expect_text_in(
        &dialog,
        &format!("Cancels {subtask} (unfinished). Runs stop and queued messages are discarded."),
        UI_TIMEOUT,
    )
    .await?;
    Ok(dialog)
}

/// `task-ui` "Mark done asks before it cancels subtasks", scenario "Confirmed": a board member
/// presses "Mark done" on a `waiting` coordinator with a `waiting` subtask and accepts the
/// confirmation; the coordinator shows "completed" without a reload and the subtask is
/// `cancelled`.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn mark_done_confirmation_closes_the_subtasks() -> Result<()> {
    fixture::run(
        "mark_done_confirmation_closes_the_subtasks",
        |world| async move {
            let (coordinator, subtask) = start_mark_done_flow(&world).await?;
            let dialog = press_mark_done(&world, &coordinator, &subtask).await?;

            // Nothing changed while the dialog was open.
            assert_eq!(
                db::task_status(&world.pool, &coordinator).await?,
                TaskStatus::Waiting
            );
            assert_eq!(
                db::task_status(&world.pool, &subtask).await?,
                TaskStatus::Waiting
            );

            // The board member accepts: the details pane shows the task completed without a
            // reload, the dialog closes, and the subtask is cancelled.
            button_in(&dialog, "Mark done")
                .click(None)
                .await
                .context("accept the confirmation")?;
            world
                .session
                .expect_region_text("#task-details", "completed", UI_TIMEOUT)
                .await?;
            expect(dialog)
                .with_timeout(UI_TIMEOUT)
                .to_be_hidden()
                .await
                .context("the dialog closed")?;
            world
                .wait_for_status(&coordinator, TaskStatus::Completed)
                .await?;
            world.wait_for_status(&subtask, TaskStatus::Cancelled).await
        },
    )
    .await
}

/// `task-ui` "Mark done asks before it cancels subtasks", scenario "Live update while the dialog
/// is open": while the confirmation of "Mark done" is open, a live update of the details pane
/// arrives — the subtask completes on a message of the board member and the Subtasks tab of the
/// details column shows it done — and the dialog stays open.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn mark_done_dialog_stays_open_during_a_live_update() -> Result<()> {
    fixture::run(
        "mark_done_dialog_stays_open_during_a_live_update",
        |world| async move {
            let (coordinator, subtask) = start_mark_done_flow(&world).await?;
            let dialog = press_mark_done(&world, &coordinator, &subtask).await?;

            // The live update: the board member's message completes the subtask, and the Subtasks
            // tab of the details column of the coordinator's page shows it done.
            db::queue_message(
                &world.pool,
                &subtask,
                &format!(
                    "{} Complete the subtask.",
                    data::TASK_TREE_MARK_DONE_SUBTASK_DONE
                ),
            )
            .await?;
            world
                .session
                .expect_region_text(
                    "#panel-subtasks",
                    &format!("{subtask} · completed"),
                    RUN_TIMEOUT,
                )
                .await?;
            world
                .wait_for_status(&subtask, TaskStatus::Completed)
                .await?;

            // The dialog stayed open through the updates.
            expect(dialog)
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the dialog stayed open")?;
            Ok(())
        },
    )
    .await
}

/// `task-ui` "Mark done asks before it cancels subtasks": the board member opens the
/// confirmation, dismisses it with "Keep task" and presses "Mark done" again: the dialog appears
/// again, because every answer swaps inside its container instead of replacing it.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn mark_done_dialog_reopens_after_keep_task() -> Result<()> {
    fixture::run(
        "mark_done_dialog_reopens_after_keep_task",
        |world| async move {
            let (coordinator, subtask) = start_mark_done_flow(&world).await?;
            let dialog = press_mark_done(&world, &coordinator, &subtask).await?;

            // Dismiss: the dialog closes and nothing changes.
            button_in(&dialog, "Keep task")
                .click(None)
                .await
                .context("keep the task")?;
            expect(dialog)
                .with_timeout(UI_TIMEOUT)
                .to_be_hidden()
                .await
                .context("the dialog closed")?;
            assert_eq!(
                db::task_status(&world.pool, &coordinator).await?,
                TaskStatus::Waiting
            );

            // Press "Mark done" again: the dialog appears again.
            let dialog = press_mark_done(&world, &coordinator, &subtask).await?;
            expect(dialog)
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the dialog reopened")?;
            Ok(())
        },
    )
    .await
}
