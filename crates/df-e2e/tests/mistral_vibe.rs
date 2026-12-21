//! Mistral Vibe persona (`mistral-vibe-harness` task 6.2, `just e2e-local`): the seeded
//! mistral-vibe persona shows its harness as "Mistral Vibe" in the persona list. Needs the
//! environment of `E2eEnv`, so the test is ignored by default.

use anyhow::Result;
use df_e2e::data;
use df_e2e::fixture;
use playwright_rs::expect;

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn the_mistral_vibe_persona_shows_its_harness_in_the_persona_list() -> Result<()> {
    fixture::run(
        "the_mistral_vibe_persona_shows_its_harness_in_the_persona_list",
        |world| async move {
            let page = &world.session.page;
            page.goto(&format!("{}/personas", world.env.base_url), None)
                .await?;

            // The card of the seeded persona, found by its unique handle; no other card holds
            // the text `@e2e-vibe`.
            let card = || {
                page.locator(format!(
                    "#config-list li:has-text('@{handle}')",
                    handle = data::MISTRAL_PERSONA_HANDLE
                ))
            };
            expect(card()).to_contain_text("Mistral Vibe").await?;
            expect(card())
                .to_contain_text(data::MISTRAL_PERSONA_MODEL)
                .await?;
            Ok(())
        },
    )
    .await
}
