//! Credential references in a real browser (`configuration-management`, `just e2e-local`): a
//! board member enters the rest of a secret reference after the fixed prefix `k8s://`, and the
//! list row shows the whole reference. Needs the environment of `E2eEnv`, so the test is ignored
//! by default.

use anyhow::{Context, Result};
use df_e2e::browser::button;
use df_e2e::fixture;
use playwright_rs::expect;
use playwright_rs::protocol::SelectOption;

/// The kind "GitHub App" of the credential form (`configuration-management`, "GitHub App
/// fields"): choosing it shows the App ID, installation ID and API URL, choosing "Token" hides
/// them, and a saved GitHub App reference is listed with its IDs. The instance serves github.com
/// with the GitHub plugin, so its API URL is offered.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn github_app_kind_shows_its_fields_and_lists_the_ids() -> Result<()> {
    fixture::run(
        "github_app_kind_shows_its_fields_and_lists_the_ids",
        |world| async move {
            let page = &world.session.page;
            page.goto(&format!("{}/credentials", world.env.base_url), None)
                .await?;
            button(page, "New credential reference")
                .click(None)
                .await
                .context("open the New credential reference dialog")?;
            let kind = page.locator("#composer-slot select[name=kind]");
            let app_id = page.locator("#composer-slot input[name=app_id]");
            let installation_id = page.locator("#composer-slot input[name=installation_id]");
            let api_url = page.locator("#composer-slot select[name=api_url]");

            expect(app_id.clone())
                .to_be_hidden()
                .await
                .context("the GitHub App fields are hidden for a token")?;
            kind.select_option(SelectOption::Label("GitHub App".into()), None)
                .await?;
            for field in [&app_id, &installation_id, &api_url] {
                expect(field.clone())
                    .to_be_visible()
                    .await
                    .context("the GitHub App fields show for the kind GitHub App")?;
            }
            kind.select_option(SelectOption::Label("Token".into()), None)
                .await?;
            expect(app_id.clone())
                .to_be_hidden()
                .await
                .context("choosing Token hides the GitHub App fields again")?;

            kind.select_option(SelectOption::Label("GitHub App".into()), None)
                .await?;
            let name = world.unique("gh-app");
            page.locator("#composer-slot input[name=name]")
                .fill(&name, None)
                .await?;
            app_id.fill("12345", None).await?;
            installation_id.fill("678", None).await?;
            page.locator("#composer-slot input[name=secret_ref_rest]")
                .fill("e2e-secret/private-key", None)
                .await?;
            button(page, "Create credential reference")
                .click(None)
                .await
                .context("save the GitHub App reference")?;
            let row = page.locator(format!(
                "tr:has(button[aria-label='Edit credential reference {name}'])"
            ));
            expect(row)
                .to_contain_text("k8s://e2e-secret/private-key · App 12345 / 678")
                .await
                .context("the list row shows the secret reference and the IDs")
        },
    )
    .await
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn credential_reference_shows_secret_reference() -> Result<()> {
    fixture::run(
        "credential_reference_shows_secret_reference",
        |world| async move {
            let page = &world.session.page;
            page.goto(&format!("{}/credentials", world.env.base_url), None)
                .await?;
            button(page, "New credential reference")
                .click(None)
                .await
                .context("open the New credential reference dialog")?;
            let name = world.unique("cred");
            page.locator("#composer-slot input[name=name]")
                .fill(&name, None)
                .await?;
            page.locator("#composer-slot input[name=secret_ref_rest]")
                .fill("e2e-secret/token", None)
                .await?;
            button(page, "Create credential reference")
                .click(None)
                .await
                .context("save the credential reference")?;
            let row = page.locator(format!(
                "tr:has(button[aria-label='Edit credential reference {name}'])"
            ));
            expect(row)
                .to_contain_text("k8s://e2e-secret/token")
                .await
                .context("the list row shows the secret reference")
        },
    )
    .await
}
