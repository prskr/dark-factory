//! Supporting files of a skill (`skills`, "Files tab"; `just e2e-local`): a file whose path changes
//! between a script and a Markdown file keeps what was typed in either editor. The code editor and
//! the Markdown editor both stay mounted in the row, so a stale one would write its old text back
//! on the next keystroke. Needs the environment of `E2eEnv`, so the test is ignored by default.

use anyhow::{Context, Result};
use df_core::skill::{Skill, SkillFile};
use df_e2e::browser::button;
use df_e2e::wait::{UI_TIMEOUT, eventually};
use df_e2e::{db, fixture};
use playwright_rs::expect;

const ROW: &str = "[data-file-row=\"0\"]";

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_file_renamed_between_script_and_markdown_keeps_the_text_typed_in_both_editors()
-> Result<()> {
    fixture::run(
        "a_file_renamed_between_script_and_markdown_keeps_the_text_typed_in_both_editors",
        |world| async move {
            let page = &world.session.page;
            let name = world.unique("files-skill");
            let skill = Skill {
                name: name.clone(),
                description: "Skill with one script.".to_string(),
                body: "Run the script.\n".to_string(),
                files: vec![SkillFile {
                    path: "scripts/collect.sh".to_string(),
                    content: "echo collect\n".to_string(),
                    executable: false,
                }],
            };
            db::create_skill(&world.pool, &skill).await?;

            world
                .session
                .open_path(
                    &world.env,
                    &format!("/skills/{name}?tab=files"),
                    "scripts/collect.sh",
                )
                .await?;
            let path = page.locator(ROW).get_by_label("Path", true);
            let code = page.locator(format!("{ROW} [data-code-field-box] .cm-content"));
            let markdown = page.locator(format!("{ROW} [data-markdown-field] .cm-content"));

            // Typed into the code editor, then the path becomes Markdown: its editor shows the text.
            code.click(None).await?;
            page.keyboard().press("Control+End", None).await?;
            page.keyboard().type_text("FIRST-EDIT", None).await?;
            path.fill("scripts/collect.md", None).await?;
            expect(markdown.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("FIRST-EDIT")
                .await
                .context("the Markdown editor shows the text typed in the code editor")?;

            // Typed into the Markdown editor, then the path is a script again and the form saves.
            markdown.click(None).await?;
            page.keyboard().press("Control+End", None).await?;
            page.keyboard().type_text("SECOND-EDIT", None).await?;
            path.fill("scripts/collect.sh", None).await?;
            expect(code.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("SECOND-EDIT")
                .await
                .context("the code editor shows the text typed in the Markdown editor")?;
            button(page, "Save").click(None).await?;

            eventually("the saved file with both edits", UI_TIMEOUT, || async {
                let stored = df_db::skills::get_skill_by_name(&world.pool, &name).await?;
                Ok(stored
                    .and_then(|record| record.skill.files.into_iter().next())
                    .filter(|file| {
                        file.content.contains("FIRST-EDIT") && file.content.contains("SECOND-EDIT")
                    }))
            })
            .await?;
            Ok(())
        },
    )
    .await
}
