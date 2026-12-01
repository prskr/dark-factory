//! The toast of a failed action inside a modal dialog (`web-ui-shell`, "Failed actions show an
//! error toast", `just e2e-local`): the dialog stays open, the toast region sits inside it, and
//! the toast is on top of the dialog instead of hidden below it. Needs the environment of
//! `E2eEnv`, so the test is ignored by default.

use anyhow::{Context, Result};
use df_e2e::browser::{button, button_in};
use df_e2e::fixture;
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, ContinueOptions, GetByRoleOptions};

/// Whether the topmost element at the centre of the toast is the toast or one of its children.
const TOAST_IS_ON_TOP: &str = r"(() => {
  const toast = document.querySelector('#toasts > *');
  if (!toast) return 'no toast';
  const box = toast.getBoundingClientRect();
  const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
  return String(hit !== null && toast.contains(hit));
})()";

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_error_toast_of_a_dialog_action_shows_above_the_open_dialog() -> Result<()> {
    fixture::run(
        "an_error_toast_of_a_dialog_action_shows_above_the_open_dialog",
        |world| async move {
            let page = &world.session.page;
            let handle = world.unique("toast");
            let display_name = format!("Toast Bot {}", world.suffix);
            let email = format!("{handle}@example.org");
            world
                .session
                .create_persona(&world.env, &display_name, &handle, &email)
                .await?;
            // Saving the persona creates its signing key, which the rotation needs.
            world.session.write_system_prompt("Be brief.").await?;
            world.session.save_persona().await?;
            page.get_by_role(
                AriaRole::Tab,
                Some(GetByRoleOptions::default().name("Commits").exact(true)),
            )
            .click(None)
            .await
            .context("open the Commits tab, which has the signing key")?;
            button(page, "Rotate key")
                .click(None)
                .await
                .context("open the confirmation of the rotation")?;
            let dialog = page.locator("dialog[open]");
            expect(dialog.clone())
                .to_be_visible()
                .await
                .context("the confirmation is a modal dialog")?;

            // The confirmation posts to a persona that does not exist: the server's 404.
            let missing = format!(
                "{}/personas/00000000-0000-0000-0000-000000000000/rotate-key",
                world.env.base_url
            );
            page.route("**/personas/*/rotate-key", move |route| {
                let missing = missing.clone();
                async move {
                    route
                        .continue_(Some(ContinueOptions::builder().url(missing).build()))
                        .await
                }
            })
            .await?;
            dialog
                .get_by_role(
                    AriaRole::Button,
                    Some(GetByRoleOptions::default().name("Rotate key").exact(true)),
                )
                .click(None)
                .await
                .context("confirm the rotation")?;

            expect(page.locator("dialog[open] #toasts"))
                .to_contain_text("404 Not found")
                .await
                .context("the toast region moved into the open dialog and shows the error")?;
            assert_eq!(
                world
                    .session
                    .evaluate("hit-test the toast", TOAST_IS_ON_TOP)
                    .await?,
                "true",
                "the toast is on top of the dialog"
            );
            expect(dialog.clone())
                .to_be_visible()
                .await
                .context("the dialog stays open after the failed action")?;
            // The toast can be dismissed, and the moved region is still the one live region.
            expect(button_in(&page.locator("dialog[open] #toasts"), "Dismiss"))
                .to_be_visible()
                .await
                .context("the toast inside the dialog has its Dismiss button")?;
            let region = page.locator("dialog[open] #toasts");
            for (attribute, value) in [("aria-live", "polite"), ("role", "status")] {
                expect(region.clone())
                    .to_have_attribute(attribute, value)
                    .await
                    .with_context(|| {
                        format!("the toast region keeps {attribute}=\"{value}\" inside the dialog")
                    })?;
            }

            // Closing the dialog gives the region back to the page.
            page.keyboard().press("Escape", None).await?;
            expect(page.locator("dialog #toasts"))
                .to_have_count(0)
                .await
                .context("the toast region leaves the closed dialog")?;
            expect(page.locator("#toasts"))
                .to_have_count(1)
                .await
                .context("there is one toast region")?;
            Ok(())
        },
    )
    .await
}
