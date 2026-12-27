//! The list column of the chats page with many projects (`chat-ui`, "Project and chat list",
//! `just e2e-local`): the seed of the suite creates 35 projects, more than fit the column. The
//! project list scrolls inside a limited height and the chat list below it keeps a usable height,
//! so the entry "Archived chats" stays fully inside the window and opens its modal at a desktop
//! width, also in a low window, and focusing a project far down the list scrolls it into view.
//! The page opens the project `ME` explicitly: no test of the suite creates a chat there, so the
//! position of the archive entry does not depend on chats other tests leave behind (a repeated run
//! without a reset meets them). Needs the environment of `E2eEnv`, so the test is ignored by
//! default.

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use df_e2e::E2eEnv;
use df_e2e::browser::{DESKTOP, Session};
use df_e2e::data;
use df_e2e::fixture::{self, World};
use df_e2e::wait::UI_TIMEOUT;
use playwright_rs::protocol::{AriaRole, GetByRoleOptions, Locator};
use playwright_rs::{Viewport, expect};

/// A low desktop window: the chat list must stay usable here too.
const LOW_DESKTOP: Viewport = Viewport {
    width: 1024,
    height: 600,
};

/// The project list is higher inside than its box (`scrollHeight` against `clientHeight`), so it
/// scrolls inside its limited height instead of pushing the chat list out of the column.
const PROJECT_LIST_SCROLLS: &str = r#"(() => {
  const nav = document.querySelector('nav[aria-label="Projects"]');
  return nav ? String(nav.scrollHeight > nav.clientHeight + 1) : 'no project list';
})()"#;

/// Focusing the last project scrolls it into the visible part of the project list.
const FOCUS_SCROLLS_THE_LAST_PROJECT_INTO_VIEW: &str = r#"(() => {
  const nav = document.querySelector('nav[aria-label="Projects"]');
  const last = nav ? nav.querySelector('li:last-child a') : null;
  if (!last) return 'no project list';
  last.focus();
  const n = nav.getBoundingClientRect();
  const l = last.getBoundingClientRect();
  return String(l.top >= n.top - 1 && l.bottom <= n.bottom + 1);
})()"#;

/// The projects nav of the list column.
fn projects_nav(session: &Session) -> Locator {
    session.page.get_by_role(
        AriaRole::Navigation,
        Some(GetByRoleOptions::default().name("Projects").exact(true)),
    )
}

/// The column at `viewport`: the project list scrolls inside its own height, a focused project
/// far down the list scrolls into view, and the archived chats entry lies fully inside the window
/// and opens its modal.
async fn check_column_at(session: &Session, env: &E2eEnv, viewport: Viewport) -> Result<()> {
    let what = format!("at {}x{}", viewport.width, viewport.height);
    let height = f64::from(viewport.height);
    session.page.set_viewport_size(viewport).await?;
    // A project no test creates chats in: the archive entry lies at a fixed place, also when the
    // run repeats without a reset.
    session
        .page
        .goto(
            &format!(
                "{}/chats?project={}",
                env.base_url,
                data::MEMORY_PROJECT_KEY
            ),
            None,
        )
        .await
        .with_context(|| format!("open the chats page {what}"))?;
    expect(projects_nav(session))
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .with_context(|| format!("the project list is visible {what}"))?;

    ensure!(
        session
            .evaluate("measure the project list", PROJECT_LIST_SCROLLS)
            .await?
            == "true",
        "the project list does not scroll inside its own height {what}"
    );
    ensure!(
        session
            .evaluate(
                "focus the last project",
                FOCUS_SCROLLS_THE_LAST_PROJECT_INTO_VIEW
            )
            .await?
            == "true",
        "focusing the last project does not scroll it into view {what}"
    );

    // The chat list keeps a usable height: the archived entry lies fully inside the window.
    // Not exact: the count of the archived chats is part of the accessible name.
    let archived = session.page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Archived chats")),
    );
    let box_ = archived
        .bounding_box()
        .await?
        .context("box of the archived chats entry")?;
    ensure!(
        box_.y >= 0.0 && box_.y + box_.height <= height && box_.height >= 40.0,
        "the archived chats entry {box_:?} is not fully inside the window {what}"
    );
    archived
        .click(None)
        .await
        .with_context(|| format!("open the archived chats {what}"))?;
    let dialog = session.page.locator("dialog#archive");
    expect(dialog.clone())
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .with_context(|| format!("the archive modal opens {what}"))?;
    expect(dialog)
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Archived chats")
        .await
        .with_context(|| format!("the archive modal is titled {what}"))
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn many_projects_leave_the_chat_list_usable_and_the_archive_reachable() -> Result<()> {
    fixture::run(
        "many_projects_leave_the_chat_list_usable_and_the_archive_reachable",
        |world: Arc<World>| async move {
            for viewport in [DESKTOP, LOW_DESKTOP] {
                check_column_at(&world.session, &world.env, viewport).await?;
            }
            Ok(())
        },
    )
    .await
}
