//! Wide Markdown tables (`markdown-rendering`, "Table layout", scenario "Wide table",
//! `just e2e-local`): at 390 px the table scrolls inside its own box and the page does not scroll
//! sideways, in an agent message of the timeline and on the page of a Markdown artifact. The
//! researcher of `research.yaml` writes a table with a URL that has no spaces. Needs the
//! environment of `E2eEnv`, so the test is ignored by default.

use anyhow::Result;
use df_e2e::browser::{Session, assert_no_sideways_scroll};
use df_e2e::data;
use df_e2e::fixture::{self, World};
use playwright_rs::Viewport;

const PHONE: Viewport = Viewport {
    width: 390,
    height: 800,
};

/// The first table of the page is wider inside its scroll box than the box (`scrollWidth` against
/// `clientWidth`), so it scrolls there.
const TABLE_SCROLLS_IN_ITS_BOX: &str = "(() => { const t = document.querySelector('.md-body table'); return t ? String(t.scrollWidth > t.clientWidth) : 'no table'; })()";

async fn check_page(world: &World, session: &Session, path: &str, ready: &str) -> Result<()> {
    session.open_path(&world.env, path, ready).await?;
    assert_no_sideways_scroll(&session.page, &format!("{path} at 390 px")).await?;
    assert_eq!(
        session
            .evaluate("measure the table", TABLE_SCROLLS_IN_ITS_BOX)
            .await?,
        "true",
        "{path}: the table scrolls inside its own box"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_wide_table_scrolls_in_its_own_box_and_the_page_does_not_on_a_phone() -> Result<()> {
    fixture::run(
        "a_wide_table_scrolls_in_its_own_box_and_the_page_does_not_on_a_phone",
        |world| async move {
            let researcher = world.start_research().await?.researcher;
            world.session.page.set_viewport_size(PHONE).await?;

            check_page(
                &world,
                &world.session,
                &format!("/tasks/{researcher}"),
                "Writing down what I found.",
            )
            .await?;
            check_page(
                &world,
                &world.session,
                &format!("/tasks/{researcher}/artifacts/{}", data::RESEARCH_ARTIFACT),
                data::RESEARCH_FINDING,
            )
            .await
        },
    )
    .await
}
