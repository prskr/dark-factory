//! Read-only subtasks (`read-only-subtasks`, `just e2e-local`): a coordinator creates an
//! implementation and a read-only subtask based on it. The subtask comments on the implementation's
//! pull request, tries to push and completes, which makes it Done; a second completion of the
//! implementation and a message start a second run of the subtask on the new head. Another test
//! has an agent create a read-only review with its own key as `base_task`: the review waits for
//! the agent's turn and sees the commit of it, and its second round sees the fix. The children are
//! found through the coordinator the test created, by the marker of the prompt they were created
//! with, never by a predicted key. Needs the environment of `E2eEnv`, so the tests are ignored by
//! default.

use anyhow::{Context, Result};
use df_core::TaskStatus;
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};

/// The tasks of one run of `read-only.yaml`.
struct Flow {
    coordinator: String,
    implementation: String,
    subtask: String,
}

/// Starts the coordinator and finds the two tasks it creates.
async fn start(world: &World) -> Result<Flow> {
    let coordinator = world
        .session
        .create_task(
            &world.env,
            data::READ_ONLY_PROJECT_KEY,
            &format!(
                "{} Get the implementation looked at.",
                data::READ_ONLY_COORDINATOR
            ),
            None,
        )
        .await?;
    let implementation = world
        .child_of(&coordinator, data::READ_ONLY_IMPLEMENTATION)
        .await?;
    let subtask = world
        .child_of(&coordinator, data::READ_ONLY_SUBTASK)
        .await?;
    Ok(Flow {
        coordinator,
        implementation,
        subtask,
    })
}

/// Waits until the subtask has ended `runs` runs and is Done.
async fn wait_for_done_runs(world: &World, subtask: &str, runs: i64) -> Result<()> {
    eventually(
        &format!("read-only subtask {subtask} to have {runs} finished run(s) and be done"),
        RUN_TIMEOUT,
        || async {
            let ended = db::completed_runs(&world.pool, subtask).await?;
            let status = db::task_status(&world.pool, subtask).await?;
            Ok((ended >= runs && status == TaskStatus::Completed).then_some(()))
        },
    )
    .await
}

/// The pull request of the implementation's branch into the default branch.
async fn implementation_pull(world: &World, implementation: &str) -> Result<serde_json::Value> {
    let branch = format!("factory/task/{implementation}");
    eventually(
        &format!("the pull request of {branch}"),
        RUN_TIMEOUT,
        || async { world.forgejo.pull_of(data::BASE_BRANCH, &branch).await },
    )
    .await
}

/// `task-branches` "Branches after two runs": a read-only subtask commits and tries to push in two
/// runs (a message after its first completion starts the second); both pushes are rejected with
/// `df:read-only`, and Forgejo has neither of its branches nor the ones it tried to push.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn read_only_subtask_holds_no_branch() -> Result<()> {
    fixture::run("read_only_subtask_holds_no_branch", |world| async move {
        let flow = start(&world).await?;
        wait_for_done_runs(&world, &flow.subtask, 2).await?;

        let pushes = db::pushes(&world.pool, &flow.subtask).await?;
        assert_eq!(pushes.len(), 2, "{pushes:?}");
        for push in &pushes {
            assert_eq!(push.verdict, "rejected", "{push:?}");
            assert!(!push.refs.is_empty(), "{push:?}");
            assert!(
                push.refs.iter().all(|r| r.reason.contains("df:read-only")),
                "{push:?}"
            );
        }
        for branch in [
            format!("factory/task/{}", flow.subtask),
            format!("factory/wip/{}", flow.subtask),
            "ro-must-not-push-first".to_owned(),
            "ro-must-not-push-second".to_owned(),
        ] {
            assert!(
                !world.forgejo.branch_exists(&branch).await?,
                "Forgejo has {branch}"
            );
        }
        Ok(())
    })
    .await
}

/// `factory-tools` "Comment on the base task's PR": the subtask's `comment_on_pull_request` lands
/// on the pull request of its base task, and the subtask has no pull request of its own.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn read_only_subtask_comments_on_base_task_pr() -> Result<()> {
    fixture::run(
        "read_only_subtask_comments_on_base_task_pr",
        |world| async move {
            let flow = start(&world).await?;
            wait_for_done_runs(&world, &flow.subtask, 1).await?;

            let pull = implementation_pull(&world, &flow.implementation).await?;
            let number = pull["number"].as_u64().context("number")?;
            let comments = world.forgejo.comments(number).await?;
            let posted = comments
                .iter()
                .filter(|c| c["body"].as_str() == Some(data::READ_ONLY_COMMENT))
                .count();
            assert_eq!(posted, 1, "{comments:?}");
            assert_eq!(
                db::task_pull_request(&world.pool, &flow.subtask).await?,
                None
            );
            Ok(())
        },
    )
    .await
}

/// `task-delegation` "Read-only child done": after `complete_task` the subtask is Done and carries
/// the "Read-only" marker in the UI, and the parent has exactly one child-ended message for that
/// completion.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn read_only_subtask_is_done_on_completion() -> Result<()> {
    fixture::run(
        "read_only_subtask_is_done_on_completion",
        |world| async move {
            let flow = start(&world).await?;
            world
                .wait_for_status(&flow.subtask, TaskStatus::Completed)
                .await?;

            let wakeups = db::system_messages(
                &world.pool,
                &flow.coordinator,
                df_core::system_reason::CHILD_ENDED,
            )
            .await?;
            let for_the_first_completion = wakeups
                .iter()
                .filter(|m| m.contains(data::READ_ONLY_FIRST_SUMMARY))
                .count();
            assert_eq!(for_the_first_completion, 1, "{wakeups:?}");

            world.session.open_task(&world.env, &flow.subtask).await?;
            // The details show the subtask as done (`completed`, the plain status without a menu);
            // the page marks it read-only.
            world
                .session
                .expect_region_text("#task-details", "completed", UI_TIMEOUT)
                .await?;
            world
                .session
                .expect_region_text("#task-details", "Read-only", UI_TIMEOUT)
                .await
        },
    )
    .await
}

/// `workspace-lifecycle` "New run after new commits" and "Notice per run": the base task pushes a
/// new commit, the parent sends a message, and the notice of the subtask's new run names the new
/// head.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn read_only_subtask_sees_new_head_after_message() -> Result<()> {
    fixture::run(
        "read_only_subtask_sees_new_head_after_message",
        |world| async move {
            let flow = start(&world).await?;
            wait_for_done_runs(&world, &flow.subtask, 2).await?;

            let pull = implementation_pull(&world, &flow.implementation).await?;
            let head = pull["head"]["sha"].as_str().context("head sha")?;
            let notice = "workspace.read_only_checkout";
            assert_eq!(
                db::transcript_items_containing(&world.pool, &flow.subtask, notice).await?,
                2,
                "one notice per run"
            );
            assert_eq!(
                db::transcript_items_containing_both(&world.pool, &flow.subtask, notice, head)
                    .await?,
                1,
                "only the second run checked out {head}"
            );
            world.session.open_task(&world.env, &flow.subtask).await?;
            world.session.expect_text(head, UI_TIMEOUT).await
        },
    )
    .await
}

/// `run-orchestration` "Review of the agent's own work" and "Second round without an open run":
/// the agent of a task creates a read-only review with `base_task` set to its own key, commits
/// after that in the same turn and ends the turn. The review waits for the turn, so the `git log`
/// of its first round shows that commit; woken by the review's end, the agent commits a fix and
/// asks for the next round in the same turn, and the `git log` of the second round shows the fix.
/// Each round logs only its head commit, so every text appears in exactly one round's output.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_agent_gets_its_own_work_reviewed_after_its_turn() -> Result<()> {
    fixture::run(
        "an_agent_gets_its_own_work_reviewed_after_its_turn",
        |world| async move {
            let owner = world
                .session
                .create_task(
                    &world.env,
                    data::READ_ONLY_PROJECT_KEY,
                    &format!(
                        "{} Do some work and hand it over for a review.",
                        data::READ_ONLY_OWNER
                    ),
                    None,
                )
                .await?;
            let review = world.child_of(&owner, data::READ_ONLY_OWN_REVIEW).await?;

            // The review is based on the owner's own branch, so it waits for the owner's turn.
            assert_eq!(
                db::base_task_of(&world.pool, &review).await?.as_deref(),
                Some(owner.as_str())
            );

            // Both rounds of the review: the first `git log` shows the commit made after creating
            // the review, the second shows the fix.
            wait_for_done_runs(&world, &review, 2).await?;
            assert_eq!(
                db::transcript_items_containing(&world.pool, &review, data::READ_ONLY_OWN_COMMIT)
                    .await?,
                1,
                "only the first round's git log shows the commit"
            );
            assert_eq!(
                db::transcript_items_containing(&world.pool, &review, data::READ_ONLY_OWN_FIX)
                    .await?,
                1,
                "only the second round's git log shows the fix"
            );
            Ok(())
        },
    )
    .await
}
