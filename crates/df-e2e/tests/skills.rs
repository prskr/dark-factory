//! Skills (`skills`, `acp-harness`; `just e2e-local`): a skill created in the UI and given to a
//! persona reaches a run of that persona, and the `skills.delivered` notice in the transcript lists
//! it next to `dark-factory-basics`. Needs the environment of `E2eEnv`, so the test is ignored by
//! default.

use anyhow::{Context, Result};
use df_core::TaskStatus;
use df_e2e::browser::button;
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db, fixture};
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, GetByRoleOptions};

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_skill_given_to_a_persona_is_delivered_next_to_the_basics() -> Result<()> {
    fixture::run(
        "a_skill_given_to_a_persona_is_delivered_next_to_the_basics",
        |world| async move {
            let page = &world.session.page;
            let skill = world.unique("skill");
            let handle = world.unique("skilled");
            let display_name = format!("Skilled Bot {}", world.suffix);
            let email = format!("{handle}@example.org");

            // Create the skill in the "New skill" modal; its page opens.
            page.goto(&format!("{}/skills", world.env.base_url), None)
                .await
                .context("open the skills")?;
            button(page, "New skill").click(None).await?;
            page.locator("#name").fill(&skill, None).await?;
            page.locator("dialog #description")
                .fill("Write release notes from merged pull requests.", None)
                .await?;
            button(page, "Create").click(None).await?;
            expect(page.locator("#skill-heading"))
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("Version 1")
                .await
                .context("the page of the new skill opens")?;

            // A persona with the skill on its Skills tab.
            world
                .session
                .create_persona(&world.env, &display_name, &handle, &email)
                .await?;
            page.get_by_role(
                AriaRole::Tab,
                Some(GetByRoleOptions::default().name("Skills").exact(true)),
            )
            .click(None)
            .await?;
            page.get_by_label(&skill, false).check(None).await?;
            world.session.save_persona().await?;

            // A task of the persona: the notice of its run lists both skills.
            let key = world
                .session
                .create_task_for_persona(
                    &world.env,
                    data::PROJECT_KEY,
                    "Greet the user",
                    None,
                    &display_name,
                )
                .await?;
            eventually("the skills.delivered notice", RUN_TIMEOUT, || async {
                let events = db::transcript_events_containing_both(
                    &world.pool,
                    &key,
                    "skills.delivered",
                    &format!("{skill}@1"),
                )
                .await?;
                Ok((events >= 1).then_some(()))
            })
            .await?;
            let with_basics = db::transcript_events_containing_both(
                &world.pool,
                &key,
                "skills.delivered",
                "dark-factory-basics@",
            )
            .await?;
            anyhow::ensure!(with_basics >= 1, "the notice lists dark-factory-basics");
            world.wait_for_status(&key, TaskStatus::Waiting).await
        },
    )
    .await
}
