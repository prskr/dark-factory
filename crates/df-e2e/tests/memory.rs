//! Agent memory (`agent-memory`, `acp-harness`, `factory-tools`; `just e2e-local`): a run of
//! project `ME` gets the memory block of the seeded memories in its first prompt, saves a memory
//! with `remember`, the memory shows on the Memory tab with a link to the run, and "Undo memory
//! changes of this run" removes it. Needs the environment of `E2eEnv`, so the test is ignored by
//! default.

use anyhow::{Context, Result};
use df_core::TaskStatus;
use df_e2e::browser::button;
use df_e2e::wait::{UI_TIMEOUT, eventually};
use df_e2e::{data, db, fixture};
use playwright_rs::{expect, expect_page};

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_run_gets_the_memory_block_saves_a_memory_and_a_board_member_undoes_it() -> Result<()> {
    fixture::run(
        "a_run_gets_the_memory_block_saves_a_memory_and_a_board_member_undoes_it",
        |world| async move {
            let page = &world.session.page;
            let summary = world.unique("memory");

            // The run: its first prompt holds the block, the agent saves the memory and waits.
            let key = world
                .session
                .create_task(
                    &world.env,
                    data::MEMORY_PROJECT_KEY,
                    &format!(
                        "{} [summary={summary}] Save the memory.",
                        data::MEMORY_MARKER
                    ),
                    None,
                )
                .await?;
            world.wait_for_status(&key, TaskStatus::Waiting).await?;
            anyhow::ensure!(
                db::transcript_events_containing(&world.pool, &key, data::MEMORY_BLOCK_SEEN)
                    .await?
                    >= 1,
                "the agent says its first prompt held the memory block"
            );
            anyhow::ensure!(
                db::transcript_events_containing(&world.pool, &key, "memoryLoaded").await? == 1,
                "the transcript has one memory-loaded event"
            );
            anyhow::ensure!(
                db::transcript_events_containing(&world.pool, &key, data::MEMORY_BLOCK_HEADING)
                    .await?
                    == 0,
                "the block text is not in the transcript"
            );

            // The Memory tab: the memory, found by search, links to the run's task.
            let base = &world.env.base_url;
            page.goto(
                &format!("{base}/projects/{}?tab=memory", data::MEMORY_PROJECT_KEY),
                None,
            )
            .await
            .context("open the Memory tab")?;
            page.get_by_label("Search summary and content", false)
                .fill(&summary, None)
                .await?;
            let panel = page.locator("#memory-panel");
            expect(panel.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text(&summary)
                .await
                .context("the saved memory is listed")?;
            expect(panel.locator(format!("a[href='/tasks/{key}']")))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the author line links the task of the run")?;

            // Undo from the run filter.
            let run = db::latest_run_id(&world.pool, &key).await?;
            page.goto(
                &format!(
                    "{base}/projects/{}?tab=memory&run={run}",
                    data::MEMORY_PROJECT_KEY
                ),
                None,
            )
            .await
            .context("open the Memory tab filtered by the run")?;
            button(page, "Undo memory changes of this run")
                .click(None)
                .await?;
            button(page, "Undo 1 change").click(None).await?;
            expect(page.locator("#memory-panel"))
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("1 of 1 memory changes undone, 0 skipped")
                .await
                .context("the undo result")?;
            eventually("the memory to be gone", UI_TIMEOUT, || async {
                let summaries = db::memory_summaries(&world.pool, data::MEMORY_PROJECT_KEY).await?;
                Ok((!summaries.contains(&summary)).then_some(()))
            })
            .await?;
            let kept = db::memory_summaries(&world.pool, data::MEMORY_PROJECT_KEY).await?;
            anyhow::ensure!(
                kept.contains(&data::MEMORY_PINNED_SUMMARY.to_owned()),
                "the seeded memories stay: {kept:?}"
            );
            Ok(())
        },
    )
    .await
}

/// Scenario "Enter in the search" (`agent-memory`, "Memory tab"): Enter in the search refreshes
/// the list in place; the page stays on the Memory tab. The box is filled and Enter pressed at
/// once, so the keypress, not the typing pause, is what filters.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn pressing_enter_in_the_memory_search_filters_the_list_and_stays_on_the_memory_tab()
-> Result<()> {
    fixture::run(
        "pressing_enter_in_the_memory_search_filters_the_list_and_stays_on_the_memory_tab",
        |world| async move {
            let page = &world.session.page;
            page.goto(
                &format!(
                    "{}/projects/{}?tab=memory",
                    world.env.base_url,
                    data::MEMORY_PROJECT_KEY
                ),
                None,
            )
            .await
            .context("open the Memory tab")?;
            let panel = page.locator("#memory-panel");
            expect(panel.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text(data::MEMORY_PROJECT_SUMMARY)
                .await
                .context("the unfiltered list has the project memory")?;

            let search = page.get_by_label("Search summary and content", false);
            search.fill("Forgejo", None).await?;
            search.press("Enter", None).await?;

            expect(page.locator("#panel-general"))
                .with_timeout(UI_TIMEOUT)
                .to_be_hidden()
                .await
                .context("Enter did not open the General tab")?;
            expect(page.locator("#panel-memory"))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the Memory tab stays open")?;
            expect(panel.clone())
                .with_timeout(UI_TIMEOUT)
                .not()
                .to_contain_text(data::MEMORY_PROJECT_SUMMARY)
                .await
                .context("the list is filtered by the search")?;
            expect(panel)
                .with_timeout(UI_TIMEOUT)
                .to_contain_text(data::MEMORY_PINNED_SUMMARY)
                .await
                .context("the matching memory stays")?;
            expect_page(page)
                .with_timeout(UI_TIMEOUT)
                .to_have_url_regex("tab=memory")
                .await
                .context("Enter did not leave the Memory tab")?;
            Ok(())
        },
    )
    .await
}
