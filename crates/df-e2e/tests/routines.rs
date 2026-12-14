//! Routines (`iter3-routines`, `just e2e-local`): a board member creates a routine in the UI and
//! presses Run now; the task "<name> <date>" starts with the fake ACP agent and shows
//! "Routine · <name>" as its creator; Run now again while that task runs is skipped. Project `IN`
//! is used because its fake agent keeps the first turn open, so the task stays running. Needs the
//! environment of `E2eEnv`, so the test is ignored by default.

use anyhow::{Context, Result};
use df_core::TaskStatus;
use df_e2e::browser::{DESKTOP, PHONE, UnlandedTask, assert_no_sideways_scroll, button, button_in};
use df_e2e::fixture;
use df_e2e::wait::{UI_TIMEOUT, eventually};
use df_e2e::{data, db};
use playwright_rs::protocol::{Page, SelectOption};

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_routine_created_in_the_ui_runs_now_and_the_second_run_now_is_skipped() -> Result<()> {
    fixture::run(
        "a_routine_created_in_the_ui_runs_now_and_the_second_run_now_is_skipped",
        |world| async move {
            let name = world.unique("Nightly deps");
            // The prompt is the description of the task, unique so that teardown finds the task.
            let prompt = format!("Check the dependencies of {name}.");
            let page = &world.session.page;
            page.goto(&format!("{}/routines", world.env.base_url), None)
                .await
                .context("open the routines")?;
            // Recorded before the routine exists, so teardown also finds a task of a scheduled
            // firing during the test. The database's clock sets the task's `created_at`.
            world.session.record_unlanded(UnlandedTask {
                project: data::INTERRUPT_PROJECT_KEY.to_owned(),
                description: prompt.clone(),
                submitted_at: db::now(&world.pool).await?,
            });
            world.session.record_routine(&name);
            create_routine(page, &name, &prompt).await?;
            world.session.expect_text(&name, UI_TIMEOUT).await?;

            // On a phone the list is cards and the page doesn't scroll sideways.
            page.set_viewport_size(PHONE).await?;
            assert_no_sideways_scroll(page, "on the routines page at 390 px").await?;
            page.set_viewport_size(DESKTOP).await?;

            // Run now creates the task, which starts and stays running until teardown cancels it.
            button(page, &format!("Run {name} now"))
                .click(None)
                .await
                .context("press Run now")?;
            let key = eventually("the routine to create its task", UI_TIMEOUT, || {
                db::routine_last_task(&world.pool, &name)
            })
            .await?;
            let (title, _source) = db::task_title(&world.pool, &key).await?;
            let fired_on = db::routine_fired_on(&world.pool, &name).await?;
            assert_eq!(title, format!("{name} {fired_on}"));
            world.wait_for_status(&key, TaskStatus::Running).await?;
            world
                .session
                .expect_text(&format!("Created {key}"), UI_TIMEOUT)
                .await?;

            // The second Run now finds the task open.
            button(page, &format!("Run {name} now"))
                .click(None)
                .await
                .context("press Run now again")?;
            world
                .session
                .expect_text(&format!("Skipped: {key} is still open"), UI_TIMEOUT)
                .await?;
            assert_eq!(
                db::routine_last_task(&world.pool, &name).await?,
                Some(key.clone())
            );

            // The task names the routine as its creator.
            world.session.open_task(&world.env, &key).await?;
            world
                .session
                .expect_text(&format!("Routine · {name}"), UI_TIMEOUT)
                .await?;
            assert_eq!(
                routine_links(page).await?,
                1,
                "the creator links the routine"
            );

            // Delete removes the routine; the task keeps its creator.
            page.goto(&format!("{}/routines", world.env.base_url), None)
                .await?;
            button(page, &format!("Delete routine {name}"))
                .click(None)
                .await
                .context("open the delete confirmation")?;
            button(page, "Delete")
                .click(None)
                .await
                .context("confirm the deletion")?;
            eventually("the routine to be deleted", UI_TIMEOUT, || async {
                Ok((!db::routine_exists(&world.pool, &name).await?).then_some(()))
            })
            .await?;

            // The task keeps "Routine · <name>" as creator, no longer linked.
            world.session.open_task(&world.env, &key).await?;
            world
                .session
                .expect_text(&format!("Routine · {name}"), UI_TIMEOUT)
                .await?;
            assert_eq!(
                routine_links(page).await?,
                0,
                "the deleted routine is not linked"
            );
            Ok(())
        },
    )
    .await
}

/// Creates the routine `name` in project `IN` (02:00 in Europe/Berlin) through the New routine
/// modal of the routines page.
async fn create_routine(page: &Page, name: &str, prompt: &str) -> Result<()> {
    // The empty state has the button too: take the one of the header.
    button_in(&page.locator("#config-list header"), "New routine")
        .click(None)
        .await
        .context("open the New routine modal")?;
    page.locator("#project_id")
        .select_option(
            SelectOption::Label(format!(
                "{} · {}",
                data::INTERRUPT_PROJECT_KEY,
                data::INTERRUPT_PROJECT_NAME
            )),
            None,
        )
        .await
        .context("choose the project")?;
    page.locator("#persona_id")
        .select_option(SelectOption::Label(data::PERSONA_NAME.to_owned()), None)
        .await
        .context("choose the persona")?;
    page.locator("#name").fill(name, None).await?;
    page.locator("#prompt").fill(prompt, None).await?;
    page.locator("#schedule").fill("0 2 * * *", None).await?;
    page.locator("#timezone")
        .fill("Europe/Berlin", None)
        .await?;
    button(page, "Create routine")
        .click(None)
        .await
        .context("create the routine")?;
    Ok(())
}

/// Links to a project's routine list on `page`; the creator of a routine's task is one while the
/// routine exists (the navigation links `/routines` without a project).
async fn routine_links(page: &Page) -> Result<usize> {
    Ok(page
        .locator("a[href^=\"/routines?project=\"]")
        .count()
        .await?)
}
