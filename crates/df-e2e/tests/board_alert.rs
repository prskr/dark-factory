//! The board alert on a phone (`web-ui-shell`, "Banner on a phone", `just e2e-local`). Needs the
//! environment of `E2eEnv`, so the test is ignored by default.

use std::sync::Arc;

use anyhow::{Context, Result};
use df_e2e::browser::Session;
use df_e2e::db;
use df_e2e::fixture::{self, World};
use df_e2e::wait::UI_TIMEOUT;
use playwright_rs::expect;
use playwright_rs::protocol::AriaRole;

const PHONE_WIDTH: u32 = 390;
const PHONE_HEIGHT: u32 = 844;
/// The smallest touch target (`web-ui-shell`).
const MIN_TARGET_PX: f64 = 44.0;

/// A credential that needs authorization gives a board alert above the task list at 390 px:
/// inside the viewport, its link at least 44 px high, and no horizontal scrolling.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn board_alert_fits_a_phone() -> Result<()> {
    fixture::run("board_alert_fits_a_phone", |world: Arc<World>| async move {
        let id =
            db::oauth_credential_needing_authorization(&world.pool, &world.unique("lost-grant"))
                .await?;
        let checked = check_board_alert(&world).await;
        // The alert shows on every page of every test until the credential is gone.
        db::delete_credential(&world.pool, id).await?;
        checked
    })
    .await
}

async fn check_board_alert(world: &World) -> Result<()> {
    let phone = Session::start_logged_in_tablet(&world.env, PHONE_WIDTH, PHONE_HEIGHT).await?;
    let result = async {
        let page = &phone.page;
        page.goto(&format!("{}/tasks", world.env.base_url), None)
            .await?;
        let alert = page.get_by_role(AriaRole::Alert, None);
        expect(alert.clone())
            .with_timeout(UI_TIMEOUT)
            .to_contain_text("needs authorization")
            .await
            .context("the board alert names what needs a person")?;
        let box_ = alert
            .bounding_box()
            .await?
            .context("box of the board alert")?;
        anyhow::ensure!(
            box_.x >= 0.0 && box_.x + box_.width <= f64::from(PHONE_WIDTH),
            "the board alert [{}, {}] leaves the viewport of {PHONE_WIDTH} px",
            box_.x,
            box_.x + box_.width
        );
        let link = alert
            .get_by_role(AriaRole::Link, None)
            .bounding_box()
            .await?
            .context("box of the link")?;
        anyhow::ensure!(
            link.height >= MIN_TARGET_PX,
            "the link is {} px high, less than {MIN_TARGET_PX}",
            link.height
        );
        let scrolls = phone
            .evaluate(
                "horizontal scroll",
                "String(document.documentElement.scrollWidth > document.documentElement.clientWidth)",
            )
            .await?;
        anyhow::ensure!(scrolls == "false", "the page scrolls horizontally");
        Ok(())
    }
    .await;
    phone.close_page().await;
    result
}
