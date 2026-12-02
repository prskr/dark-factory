//! Credential references in a real browser (`configuration-management`, `just e2e-local`): a
//! board member enters the rest of a secret reference after the fixed prefix `k8s://`, and the
//! list row shows the whole reference. Needs the environment of `E2eEnv`, so the test is ignored
//! by default.

use anyhow::{Context, Result};
use df_e2e::browser::button;
use df_e2e::fixture;
use playwright_rs::expect;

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
