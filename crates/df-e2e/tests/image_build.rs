//! Image builds (`image-builds`; `just e2e-local`): a project switched to "Build from repository"
//! builds its image from `.dark-factory/Containerfile`, its tasks wait for a successful build and
//! run on the built image by digest. The builder and the pusher of the cluster are the script
//! `deploy/e2e/fake-build.sh`: it prints the Containerfile, fails when it contains `FAIL`, waits
//! while it contains `SLOW`, and "pushes" the preloaded test project image. Each test has a project
//! and a repository of its own (`data::IMAGE_BUILD_PROJECTS`). Needs the environment of
//! `E2eEnv`, so the tests are ignored by default.

use std::sync::Arc;

use anyhow::{Context, Result};
use df_core::{ImageBuildState, TaskStatus};
use df_e2e::browser::{PHONE, assert_no_sideways_scroll, button};
use df_e2e::data::ImageBuildProject;
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};
use playwright_rs::expect;

const GOOD: &str = "FROM docker.io/library/debian:12\nRUN echo building\n";

/// Commits `containerfile` to `main` of the repository of `project`.
async fn write_containerfile(
    world: &World,
    project: &ImageBuildProject,
    containerfile: &str,
) -> Result<()> {
    world
        .forgejo_for(project.repository)?
        .put_file(
            data::BASE_BRANCH,
            data::IMAGE_BUILD_CONTAINERFILE,
            containerfile,
            "Update the Containerfile of the e2e image build",
        )
        .await
}

/// The number of the newest build of `project`; 0 without builds.
async fn newest_build(world: &World, project: &ImageBuildProject) -> Result<i64> {
    Ok(db::latest_build(&world.pool, project.key)
        .await?
        .map_or(0, |(number, _)| number))
}

/// Saves the settings page of `project` with "Build from repository" chosen: build `n + 1`
/// starts. Returns the number of the build that was newest before.
async fn switch_to_build(world: &World, project: &ImageBuildProject) -> Result<i64> {
    let before = newest_build(world, project).await?;
    let page = &world.session.page;
    world
        .session
        .open_path(
            &world.env,
            &format!("/projects/{}", project.key),
            "Project image",
        )
        .await?;
    page.get_by_label("Build from repository", false)
        .check(None)
        .await
        .context("choose Build from repository")?;
    button(page, "Save project")
        .click(None)
        .await
        .context("save the project")?;
    expect(page.locator("#save-status"))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Project saved")
        .await?;
    Ok(before)
}

/// Starts the next build with "Build image" on the settings page. Returns the number of the
/// build that was newest before.
async fn build_again(world: &World, project: &ImageBuildProject) -> Result<i64> {
    let before = newest_build(world, project).await?;
    world
        .session
        .open_path(
            &world.env,
            &format!("/projects/{}", project.key),
            "Project image",
        )
        .await?;
    button(&world.session.page, "Build image")
        .click(None)
        .await
        .context("press Build image")?;
    Ok(before)
}

/// A task of `project` waits for the image: its details say so, and it has no run.
async fn expect_waiting_for_the_image(
    world: &World,
    project: &ImageBuildProject,
    key: &str,
    build: i64,
) -> Result<()> {
    world.session.open_task(&world.env, key).await?;
    world
        .session
        .expect_region_text(
            "#task-details",
            &format!(
                "Waits for a successful image build of {}. Build #{build} failed.",
                project.key
            ),
            UI_TIMEOUT,
        )
        .await?;
    assert_eq!(db::runs(&world.pool, key).await?.len(), 0, "no run starts");
    Ok(())
}

/// Switching a project to "Build from repository" starts a build, its log is on the build page and
/// its tasks run on the built image by digest.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_project_switched_to_build_runs_its_tasks_on_the_built_image_by_digest() -> Result<()> {
    fixture::run(
        "a_project_switched_to_build_runs_its_tasks_on_the_built_image_by_digest",
        |world: Arc<World>| async move {
            let project = data::IMAGE_BUILD_RUN_PROJECT;
            db::reset_image_source(&world.pool, project.key).await?;
            write_containerfile(&world, &project, GOOD).await?;

            let before = switch_to_build(&world, &project).await?;
            let build =
                db::wait_for_build(&world.pool, project.key, before, ImageBuildState::Succeeded)
                    .await?;

            // The build page shows what the fake builder printed and the digest.
            world
                .session
                .open_path(
                    &world.env,
                    &format!("/projects/{}/builds/{build}", project.key),
                    "Succeeded",
                )
                .await?;
            world
                .session
                .expect_region_text("#build-log", "RUN echo building", UI_TIMEOUT)
                .await?;
            world
                .session
                .expect_region_text("#build-details", "sha256:", UI_TIMEOUT)
                .await?;

            // A task of the project runs on the image of the build, by digest.
            let key = world
                .session
                .create_task(&world.env, project.key, "Greet the user", None)
                .await?;
            world.wait_for_status(&key, TaskStatus::Waiting).await?;
            let image = db::run_image(&world.pool, &key)
                .await?
                .context("the run has an image")?;
            assert!(
                image.starts_with(data::IMAGE_BUILD_REGISTRY_PREFIX) && image.contains("@sha256:"),
                "{image}"
            );
            Ok(())
        },
    )
    .await
}

/// A failed build keeps the tasks of its project queued with the reason on their page; a new
/// image build of a fixed Containerfile releases them.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_failed_build_blocks_the_tasks_of_its_project_until_a_new_build_succeeds() -> Result<()> {
    fixture::run(
        "a_failed_build_blocks_the_tasks_of_its_project_until_a_new_build_succeeds",
        |world: Arc<World>| async move {
            let project = data::IMAGE_BUILD_FAILED_PROJECT;
            db::reset_image_source(&world.pool, project.key).await?;
            write_containerfile(
                &world,
                &project,
                &format!("{GOOD}RUN {}\n", data::IMAGE_BUILD_FAIL_WORD),
            )
            .await?;
            let before = switch_to_build(&world, &project).await?;
            let failed =
                db::wait_for_build(&world.pool, project.key, before, ImageBuildState::Failed)
                    .await?;

            let key = world
                .session
                .create_task(&world.env, project.key, "Wait for the image", None)
                .await?;
            expect_waiting_for_the_image(&world, &project, &key, failed).await?;

            // Fix the Containerfile and build again: the task starts.
            write_containerfile(&world, &project, GOOD).await?;
            let before = build_again(&world, &project).await?;
            db::wait_for_build(&world.pool, project.key, before, ImageBuildState::Succeeded)
                .await?;
            eventually("a run of the waiting task", RUN_TIMEOUT, || async {
                Ok((!db::runs(&world.pool, &key).await?.is_empty()).then_some(()))
            })
            .await?;
            Ok(())
        },
    )
    .await
}

/// "Cancel build" ends a running build; the project keeps no usable image.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn cancelling_a_running_build_ends_it_and_keeps_the_tasks_queued() -> Result<()> {
    fixture::run(
        "cancelling_a_running_build_ends_it_and_keeps_the_tasks_queued",
        |world: Arc<World>| async move {
            let project = data::IMAGE_BUILD_CANCEL_PROJECT;
            db::reset_image_source(&world.pool, project.key).await?;
            // The fake builder waits while the Containerfile says `SLOW`.
            write_containerfile(&world, &project, &format!("{GOOD}RUN SLOW\n")).await?;
            let before = switch_to_build(&world, &project).await?;
            let build =
                db::wait_for_build(&world.pool, project.key, before, ImageBuildState::Running)
                    .await?;

            world
                .session
                .open_path(
                    &world.env,
                    &format!("/projects/{}", project.key),
                    "Project image",
                )
                .await?;
            button(&world.session.page, "Cancel build")
                .click(None)
                .await
                .context("press Cancel build")?;

            eventually("the build to be cancelled", UI_TIMEOUT, || async {
                let latest = db::latest_build(&world.pool, project.key).await?;
                Ok((latest == Some((build, ImageBuildState::Cancelled))).then_some(()))
            })
            .await?;
            // A cancelled build is no usable image: a new task waits.
            let key = world
                .session
                .create_task(&world.env, project.key, "Wait for the image", None)
                .await?;
            world.session.open_task(&world.env, &key).await?;
            world
                .session
                .expect_region_text(
                    "#task-details",
                    &format!("Waits for a successful image build of {}.", project.key),
                    UI_TIMEOUT,
                )
                .await?;
            Ok(())
        },
    )
    .await
}

/// `image-builds`, "Build list" and "Build log view": at 390 px the settings page of a project with
/// builds and the page of a succeeded and of a failed build do not scroll sideways; a long log line
/// scrolls inside the log.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn the_project_settings_and_the_build_pages_fit_a_phone() -> Result<()> {
    fixture::run(
        "the_project_settings_and_the_build_pages_fit_a_phone",
        |world: Arc<World>| async move {
            let project = data::IMAGE_BUILD_PHONE_PROJECT;
            db::reset_image_source(&world.pool, project.key).await?;
            let long_line = "x".repeat(240);
            write_containerfile(&world, &project, &format!("{GOOD}RUN echo {long_line}\n")).await?;
            let before = switch_to_build(&world, &project).await?;
            let succeeded =
                db::wait_for_build(&world.pool, project.key, before, ImageBuildState::Succeeded)
                    .await?;
            write_containerfile(
                &world,
                &project,
                &format!("{GOOD}RUN {}\n", data::IMAGE_BUILD_FAIL_WORD),
            )
            .await?;
            let before = build_again(&world, &project).await?;
            let failed =
                db::wait_for_build(&world.pool, project.key, before, ImageBuildState::Failed)
                    .await?;

            let page = &world.session.page;
            page.set_viewport_size(PHONE).await?;
            let result = async {
                world
                    .session
                    .open_path(
                        &world.env,
                        &format!("/projects/{}", project.key),
                        "Project image",
                    )
                    .await?;
                expect(page.locator("#project-builds"))
                    .with_timeout(UI_TIMEOUT)
                    .to_contain_text(&format!("#{failed}"))
                    .await
                    .context("the build list shows the builds")?;
                assert_no_sideways_scroll(page, "on the project settings at 390 px").await?;
                for (number, shown) in [(succeeded, "Succeeded"), (failed, "Failed")] {
                    world
                        .session
                        .open_path(
                            &world.env,
                            &format!("/projects/{}/builds/{number}", project.key),
                            shown,
                        )
                        .await?;
                    world
                        .session
                        .expect_region_text("#build-log", "RUN", UI_TIMEOUT)
                        .await?;
                    assert_no_sideways_scroll(
                        page,
                        &format!("on the page of build {number} at 390 px"),
                    )
                    .await?;
                }
                Ok(())
            }
            .await;
            page.set_viewport_size(df_e2e::browser::DESKTOP).await?;
            result
        },
    )
    .await
}
