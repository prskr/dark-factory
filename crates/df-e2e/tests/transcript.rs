//! The transcript of a task in a real browser (`just e2e-local`): where it ends when request cards
//! are pending, and tool call groups that stay open while another call arrives. Needs the
//! environment of `E2eEnv`, so the tests are ignored by default.

use std::sync::Arc;

use anyhow::{Context, Result};
use df_e2e::browser::{
    DESKTOP, PHONE, Session, assert_no_sideways_scroll, diff_block, diff_block_selector,
};
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT};
use df_e2e::{data, db};
use df_proto::transcript::v1::Diff;
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, GetByRoleOptions, Locator};

/// What the first turn of the `[blocking-question]` script asks.
const QUESTION: &str = "Which greeting should the file contain?";

/// task-ui, "Transcript follows the latest item", scenarios "Pending question at the end" and
/// "Pending question arrives live": a transcript that ends with a pending question and a pending
/// network access approval leaves no blank area after the card and the page does not scroll, on a
/// desktop and on a phone, when the cards arrive while the page is open and after a reload.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn pending_cards_at_the_end_leave_no_blank_area_and_the_page_does_not_scroll() -> Result<()> {
    fixture::run(
        "pending_cards_at_the_end_leave_no_blank_area_and_the_page_does_not_scroll",
        pending_cards_body,
    )
    .await
}

async fn pending_cards_body(world: Arc<World>) -> Result<()> {
    let session = &world.session;
    let network = format!(
        "network access to {}:{}",
        data::NETWORK_HOST,
        data::NETWORK_PORT
    );
    session.page.set_viewport_size(DESKTOP).await?;
    let key = session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            "[blocking-question] Ask before fetching.",
            None,
        )
        .await?;

    // The cards arrive over the open page's stream.
    session
        .expect_region_text("#transcript", QUESTION, RUN_TIMEOUT)
        .await?;
    session
        .expect_region_text("#transcript", &network, UI_TIMEOUT)
        .await?;
    session.expect_transcript_ends_at_last_item().await?;

    // The same transcript opened from scratch, wide and narrow.
    for viewport in [DESKTOP, PHONE] {
        session.page.set_viewport_size(viewport).await?;
        session.open_task(&world.env, &key).await?;
        session
            .expect_region_text("#transcript", &network, UI_TIMEOUT)
            .await?;
        session.expect_transcript_ends_at_last_item().await?;
    }
    Ok(())
}

/// task-ui, "Expanding a tool call group", scenario "Group grows while open": the group and a
/// nested row are open, a tool call arrives, and the count grows with both still open.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_open_tool_call_group_and_row_stay_open_while_another_call_arrives() -> Result<()> {
    fixture::run(
        "an_open_tool_call_group_and_row_stay_open_while_another_call_arrives",
        group_body,
    )
    .await
}

async fn group_body(world: Arc<World>) -> Result<()> {
    let session = &world.session;
    session.page.set_viewport_size(DESKTOP).await?;
    let key = session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            "Fetch the package index",
            None,
        )
        .await?;
    // The agent's first turn is on its held fetch and writes nothing more, so the streak below
    // is the end of the transcript.
    session.expect_text(data::NETWORK_NEED, RUN_TIMEOUT).await?;

    db::append_tool_call(&world.pool, &key, 1, "streak-1", "Read src/lib.rs").await?;
    db::append_tool_call(&world.pool, &key, 2, "streak-2", "Read src/main.rs").await?;
    let transcript = session.page.locator("#transcript");
    // The head of the group is the button named by its count.
    let head = transcript.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("tool calls")),
    );
    expect(head.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("2 tool calls")
        .await
        .context("the group of the seeded streak")?;
    let first_row = transcript.get_by_text("Read src/lib.rs", true);
    expect(first_row.clone())
        .with_timeout(UI_TIMEOUT)
        .to_be_hidden()
        .await
        .context("a collapsed group shows no rows")?;

    head.click(None).await.context("open the group")?;
    expect(head.clone())
        .with_timeout(UI_TIMEOUT)
        .to_have_attribute("aria-expanded", "true")
        .await?;
    expect(first_row.clone())
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("an open group shows its rows")?;
    // An opened row shows its input; a closed one hides it.
    let input = opened_row_input(&transcript);
    first_row
        .click(None)
        .await
        .context("open the first nested row")?;
    expect(input.clone())
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("an opened row shows its input")?;

    // A third call arrives while both are open.
    db::append_tool_call(&world.pool, &key, 3, "streak-3", "Read src/db.rs").await?;
    expect(head.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("3 tool calls")
        .await
        .context("the count of the grown group")?;
    expect(transcript.get_by_text("Read src/", false))
        .with_timeout(UI_TIMEOUT)
        .to_have_count(3)
        .await
        .context("the new call is the last nested row")?;
    expect(head)
        .with_timeout(UI_TIMEOUT)
        .to_have_attribute("aria-expanded", "true")
        .await
        .context("the group stays open")?;
    expect(input)
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("the nested row stays open")?;
    Ok(())
}

/// The file of the diff the tests below show.
const DIFF_PATH: &str = "src/cart/total.ts";

/// `script` over the lines of the diff block (`pre code > span`, one per row), joined with `|`.
fn rows_script(per_row: &str) -> String {
    let block = diff_block_selector(DIFF_PATH);
    format!(
        "[...document.querySelectorAll('{block} pre code > span')].map(row => {per_row}).join('|')"
    )
}

/// Appends an edit call with `diff` to the held task `key`, opens its row and waits for the block.
async fn show_diff(world: &World, key: &str, diff: Diff) -> Result<()> {
    let path = diff.path.clone();
    let title = format!("Edit {path}");
    db::append_edit_tool_call(&world.pool, key, 1, "edit-1", &title, vec![diff]).await?;
    let session = &world.session;
    let row = session
        .page
        .locator("#transcript")
        .get_by_text(&title, true);
    expect(row.clone())
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("the edit call arrives")?;
    row.click(None).await.context("open the edit call")?;
    expect(diff_block(&session.page, &path))
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("an opened edit call shows its diff block")
}

/// task-ui, "Line diff of a file change", scenario "One line changed": the block shows the path,
/// the counts and the changed line with 3 unchanged lines around it, and the added and the removed
/// line have a tint of their own that unchanged lines lack.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_opened_edit_tool_call_shows_its_change_as_a_line_diff() -> Result<()> {
    fixture::run(
        "an_opened_edit_tool_call_shows_its_change_as_a_line_diff",
        |world| async move {
            world.session.page.set_viewport_size(DESKTOP).await?;
            let key = world.start_held_task("Show a line diff").await?;
            let diff = Diff {
                path: DIFF_PATH.to_owned(),
                old_text: Some("a\nb\nc\nd\ne\nf\ng\nh\ni".to_owned()),
                new_text: "a\nb\nc\nd\nE\nf\ng\nh\ni".to_owned(),
                truncated: false,
            };
            show_diff(&world, &key, diff).await?;
            let session = &world.session;

            let block = diff_block(&session.page, DIFF_PATH);
            for count in ["+1", "\u{2212}1"] {
                expect(block.clone())
                    .with_timeout(UI_TIMEOUT)
                    .to_contain_text(count)
                    .await
                    .context("the counts of the header")?;
            }
            let rows = session
                .evaluate("read the diff rows", &rows_script("row.textContent"))
                .await?;
            assert_eq!(
                rows.trim_matches('"'),
                "  b|  c|  d|- e|+ E|  f|  g|  h",
                "unchanged lines b to d and f to h around the change, no a and no i"
            );
            let tints = session
                .evaluate(
                    "read the diff tints",
                    &rows_script("getComputedStyle(row).backgroundColor"),
                )
                .await?;
            let tints: Vec<&str> = tints.trim_matches('"').split('|').collect();
            let (context, removed, added) = (tints[0], tints[3], tints[4]);
            assert_ne!(removed, context, "the removed line has a tint");
            assert_ne!(added, context, "the added line has a tint");
            assert_ne!(added, removed, "the tints differ");
            assert_no_sideways_scroll(&session.page, "with a line diff at the desktop width").await
        },
    )
    .await
}

/// task-ui, "Changed words within a line", scenario "One word changed": the changed word of the
/// removed and of the added line has a background of its own, different from its line's.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_changed_word_is_emphasized_within_its_line() -> Result<()> {
    fixture::run(
        "a_changed_word_is_emphasized_within_its_line",
        |world| async move {
            world.session.page.set_viewport_size(DESKTOP).await?;
            let key = world.start_held_task("Show a changed word").await?;
            let diff = Diff {
                path: DIFF_PATH.to_owned(),
                old_text: Some("let total = 0;\n".to_owned()),
                new_text: "let total = 1;\n".to_owned(),
                truncated: false,
            };
            show_diff(&world, &key, diff).await?;

            let block = diff_block_selector(DIFF_PATH);
            let backgrounds = world
                .session
                .evaluate(
                    "read the backgrounds of the changed words",
                    &format!(
                        "['del', 'add'].map(kind => {{ const word = document.querySelector('{block} .diff-' + kind + '-word'); \
                         return word.textContent + ':' + getComputedStyle(word).backgroundColor + ':' + getComputedStyle(word.closest('.diff-' + kind)).backgroundColor; }}).join('|')"
                    ),
                )
                .await?;
            for (pair, text) in backgrounds.trim_matches('"').split('|').zip(["0", "1"]) {
                let parts: Vec<&str> = pair.split(':').collect();
                assert_eq!(parts[0], text, "the changed word");
                assert_ne!(parts[1], parts[2], "the word is on a tint of its own: {pair}");
            }
            Ok(())
        },
    )
    .await
}

/// task-ui, "Diff lines do not widen the page", scenario "Long line on a phone".
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_long_diff_line_scrolls_inside_its_block_on_a_phone() -> Result<()> {
    fixture::run(
        "a_long_diff_line_scrolls_inside_its_block_on_a_phone",
        |world| async move {
            world.session.page.set_viewport_size(PHONE).await?;
            let key = world.start_held_task("Show a long diff line").await?;
            let diff = Diff {
                path: DIFF_PATH.to_owned(),
                old_text: Some("a\nb".to_owned()),
                new_text: format!("a\n{}", "x".repeat(400)),
                truncated: false,
            };
            show_diff(&world, &key, diff).await?;

            let scrolls = world
                .session
                .evaluate(
                    "measure the diff block",
                    &format!(
                        "(() => {{ const p = document.querySelector('{} pre'); return String(p.scrollWidth > p.clientWidth); }})()",
                        diff_block_selector(DIFF_PATH)
                    ),
                )
                .await?;
            assert_eq!(scrolls, "true", "the diff block scrolls sideways");
            assert_no_sideways_scroll(&world.session.page, "with a long diff line at 390 px")
                .await
        },
    )
    .await
}

/// The input of the opened row of `transcript`: every row has its input in the page and only an
/// opened one shows it; the opened row is the first.
#[expect(
    clippy::disallowed_methods,
    reason = "the opened row is the first of the nested rows"
)]
fn opened_row_input(transcript: &Locator) -> Locator {
    transcript.get_by_text("Input", true).first()
}

/// Opens a held task whose first turn writes nothing more, so the transcript is the test's.
async fn held_task(world: &World) -> Result<String> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            "Fetch the package index",
            None,
        )
        .await?;
    world
        .session
        .expect_text(data::NETWORK_NEED, RUN_TIMEOUT)
        .await?;
    Ok(key)
}

/// The agent's message of these tests, split into the chunks it streams.
const STREAMED: [&str; 3] = [
    "The index lists ",
    "three packages, ",
    "all of them current.",
];

/// task-ui, "Streaming answer": a message that streams in chunks grows in place on an open page,
/// from the live text and from the draft writes that contain it, without a repeated part.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_streaming_answer_grows_in_place_without_a_repeated_part() -> Result<()> {
    fixture::run(
        "a_streaming_answer_grows_in_place_without_a_repeated_part",
        streaming_body,
    )
    .await
}

async fn streaming_body(world: Arc<World>) -> Result<()> {
    let key = held_task(&world).await?;
    let transcript = world.session.page.locator("#transcript");

    let message = db::append_agent_text(&world.pool, &key, 1, "m1", STREAMED[0]).await?;
    world
        .session
        .expect_region_text("#transcript", STREAMED[0], UI_TIMEOUT)
        .await?;
    // The live text arrives before the draft write that contains it.
    db::publish_text_delta(&world.pool, &key, message, STREAMED[0].len(), STREAMED[1]).await?;
    world
        .session
        .expect_region_text("#transcript", "The index lists three packages,", UI_TIMEOUT)
        .await?;
    db::append_agent_text(&world.pool, &key, 2, "m1", STREAMED[1]).await?;
    db::publish_text_delta(
        &world.pool,
        &key,
        message,
        STREAMED[0].len() + STREAMED[1].len(),
        STREAMED[2],
    )
    .await?;
    db::append_agent_text(&world.pool, &key, 3, "m1", STREAMED[2]).await?;

    world
        .session
        .expect_region_text("#transcript", &STREAMED.concat(), UI_TIMEOUT)
        .await?;
    expect(transcript.get_by_text("The index lists", false))
        .with_timeout(UI_TIMEOUT)
        .to_have_count(1)
        .await
        .context("one message element holds the text, nothing is repeated")
}

/// task-ui, "Late viewer": a board member opens the task while a message has been streaming for a
/// while; the page shows the text so far and the message keeps growing from there.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_late_viewer_sees_the_text_so_far_and_the_message_keeps_growing() -> Result<()> {
    fixture::run(
        "a_late_viewer_sees_the_text_so_far_and_the_message_keeps_growing",
        late_viewer_body,
    )
    .await
}

async fn late_viewer_body(world: Arc<World>) -> Result<()> {
    let key = held_task(&world).await?;
    // The message has been streaming for a while: its draft holds the first two chunks.
    let message = db::append_agent_text(&world.pool, &key, 1, "m1", STREAMED[0]).await?;
    db::append_agent_text(&world.pool, &key, 2, "m1", STREAMED[1]).await?;
    let so_far = STREAMED[..2].concat();

    let viewer = Session::start_logged_in(&world.env).await?;
    let result = async {
        viewer.open_task(&world.env, &key).await?;
        viewer
            .expect_region_text("#transcript", &so_far, UI_TIMEOUT)
            .await?;
        db::publish_text_delta(&world.pool, &key, message, so_far.len(), STREAMED[2]).await?;
        viewer
            .expect_region_text("#transcript", &STREAMED.concat(), UI_TIMEOUT)
            .await?;
        expect(
            viewer
                .page
                .locator("#transcript")
                .get_by_text("The index lists", false),
        )
        .with_timeout(UI_TIMEOUT)
        .to_have_count(1)
        .await
        .context("the text so far appears once")
    }
    .await;
    viewer.close_page().await;
    result
}
