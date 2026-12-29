//! The transcript of a task in a real browser (`just e2e-local`): where it ends when request cards
//! are pending, and tool call groups that stay open while another call arrives. Needs the
//! environment of `E2eEnv`, so the tests are ignored by default.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Context, Result};
use df_core::TaskStatus;
use df_e2e::browser::{
    DESKTOP, PHONE, Session, assert_no_sideways_scroll, button_in, diff_block, diff_block_selector,
};
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RECONNECT_TIMEOUT, RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};
use df_proto::transcript::v1::Diff;
use playwright_rs::expect;
use playwright_rs::protocol::{
    AriaRole, ContinueOptions, FulfillOptions, GetByRoleOptions, Locator, Route,
};
use tokio::sync::Notify;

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

/// task-ui, "Agent messages without text", scenarios "Blank message between tool calls" and
/// "Blank message live": the page is open while a turn runs that has an agent message of only
/// whitespace between two tool call streaks. Once the stream has processed the blank message it
/// has no bubble, live and after a reload, the calls stay one group, and the message after the
/// streak shows as a bubble of its own (D10).
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_blank_message_between_tool_calls_shows_no_bubble_live_and_keeps_one_group() -> Result<()>
{
    fixture::run(
        "a_blank_message_between_tool_calls_shows_no_bubble_live_and_keeps_one_group",
        |world| async move {
            let session = &world.session;
            let key = held_task(&world).await?;
            let transcript = session.page.locator("#transcript");
            let head = transcript.get_by_role(
                AriaRole::Button,
                Some(GetByRoleOptions::default().name("tool calls")),
            );

            db::append_tool_call(&world.pool, &key, 1, "blank-1", "Read a.rs").await?;
            db::append_tool_call(&world.pool, &key, 2, "blank-2", "Read b.rs").await?;
            db::append_tool_call(&world.pool, &key, 3, "blank-3", "Read c.rs").await?;
            expect(head.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("3 tool calls")
                .await
                .context("the first streak arrives as one group")?;

            // The blank message and a live delta for it. The held task has an agent message and
            // system rows of its own, so the check is on the element of the blank message itself:
            // it must never exist, live or after a reload.
            let blank = db::append_agent_text(&world.pool, &key, 4, "m1", "\n\n").await?;
            let blank_item = transcript.locator(format!("#item-{blank}"));
            db::publish_text_delta(&world.pool, &key, blank, 2, " ").await?;
            db::append_tool_call(&world.pool, &key, 5, "blank-4", "Read d.rs").await?;
            db::append_tool_call(&world.pool, &key, 6, "blank-5", "Read e.rs").await?;
            expect(head.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("5 tool calls")
                .await
                .context("the blank message did not split the group")?;

            // The message after the streak appears as a bubble of its own. With it the stream has
            // processed everything before it, so the absence of the blank bubble is no race.
            let done = db::append_agent_text(&world.pool, &key, 7, "m2", "Done").await?;
            let done_item = transcript.locator(format!("#item-{done}"));
            expect(done_item.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("Done")
                .await
                .context("the message after the streak appears as a bubble")?;
            expect(blank_item.clone())
                .with_timeout(UI_TIMEOUT)
                .to_have_count(0)
                .await
                .context("the blank message has no bubble")?;

            // After a reload the page shows the same facts.
            session.open_task(&world.env, &key).await?;
            expect(head.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("5 tool calls")
                .await
                .context("the reloaded page has the one group of five calls")?;
            expect(done_item.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("Done")
                .await
                .context("the reloaded page has the bubble of the message after the streak")?;
            expect(blank_item.clone())
                .with_timeout(UI_TIMEOUT)
                .to_have_count(0)
                .await
                .context("the reloaded page has no bubble of the blank message")?;
            Ok(())
        },
    )
    .await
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

// --- Lazy tool call content (design D2, D3 of `lazy-tool-call-content`) ---

/// The summary of the tool call row titled `title`.
fn row_summary(transcript: &Locator, title: &str) -> Locator {
    transcript
        .get_by_text(title, true)
        .locator("xpath=ancestor::summary")
}

/// The input of the calls these tests append (`db::append_tool_call`): the path in its JSON.
const CALL_INPUT: &str = "src/lib.rs";

/// Opens the row titled `title` of the transcript and waits for its content (the input).
async fn open_row(session: &Session, title: &str) -> Result<Locator> {
    let transcript = session.page.locator("#transcript");
    let summary = row_summary(&transcript, title);
    expect(summary.clone())
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .with_context(|| format!("the row {title} arrives"))?;
    // The page has the row without its content.
    expect(transcript.get_by_text(CALL_INPUT, false))
        .with_timeout(UI_TIMEOUT)
        .to_have_count(0)
        .await
        .context("the content is not in the page")?;
    summary
        .click(None)
        .await
        .with_context(|| format!("open {title}"))?;
    expect(transcript.get_by_text(CALL_INPUT, false))
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .with_context(|| format!("the opened row {title} shows its content"))?;
    Ok(transcript)
}

/// The answer of a load of a tool call row, fetched when the row is opened and delivered only
/// when the test releases it: the way the scenarios "Slow answer" and "Change while the content
/// loads" keep the content on its way.
struct HeldLoad {
    held: Arc<AtomicBool>,
    release: Arc<Notify>,
    delivered: Arc<AtomicBool>,
}

impl HeldLoad {
    fn new() -> Self {
        Self {
            held: Arc::new(AtomicBool::new(false)),
            release: Arc::new(Notify::new()),
            delivered: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Installs the route that holds the answer of every load of tool call content.
    async fn install(&self, session: &Session) -> Result<()> {
        let (held, release, delivered) = (
            Arc::clone(&self.held),
            Arc::clone(&self.release),
            Arc::clone(&self.delivered),
        );
        session
            .page
            .route("**/tool-calls/*", move |route| {
                let (held, release, delivered) = (
                    Arc::clone(&held),
                    Arc::clone(&release),
                    Arc::clone(&delivered),
                );
                async move { hold_answer(route, held, release, delivered).await }
            })
            .await
            .context("route the loads of tool call content")
    }

    /// Waits until the answer of a load is fetched and held.
    async fn wait_held(&self) -> Result<()> {
        let held = Arc::clone(&self.held);
        eventually("the answer of the load to be held", UI_TIMEOUT, move || {
            let held = Arc::clone(&held);
            async move { Ok(held.load(Ordering::SeqCst).then_some(())) }
        })
        .await
    }

    /// Delivers the held answer.
    fn release(&self) {
        self.release.notify_one();
    }

    /// Waits until the held answer is delivered to the page.
    async fn wait_delivered(&self) -> Result<()> {
        let delivered = Arc::clone(&self.delivered);
        eventually("the held answer to be delivered", UI_TIMEOUT, move || {
            let delivered = Arc::clone(&delivered);
            async move { Ok(delivered.load(Ordering::SeqCst).then_some(())) }
        })
        .await
    }
}

/// Fetches the answer of a load now and fulfils the request with it only once `release` is
/// notified: while the test holds it, the answer is on its way and the row shows "Loading…".
async fn hold_answer(
    route: Route,
    held: Arc<AtomicBool>,
    release: Arc<Notify>,
    delivered: Arc<AtomicBool>,
) -> std::result::Result<(), playwright_rs::Error> {
    let response = route.fetch(None).await?;
    held.store(true, Ordering::SeqCst);
    release.notified().await;
    let result = route
        .fulfill(
            FulfillOptions::builder()
                .status(response.status)
                .body(response.body)
                .content_type("text/html; charset=utf-8")
                .build(),
        )
        .await;
    delivered.store(true, Ordering::SeqCst);
    result
}

/// task-ui, "Tool call content loads when its row is opened", scenario "Open a row with the
/// keyboard": Enter on the focused row opens it and loads its content, and the focus stays on
/// the row.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_tool_call_row_opens_with_the_keyboard_and_loads_its_content() -> Result<()> {
    fixture::run(
        "a_tool_call_row_opens_with_the_keyboard_and_loads_its_content",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            db::append_tool_call(&world.pool, &key, 1, "lazy-1", "Read settings").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Read settings");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;

            summary
                .press("Enter", None)
                .await
                .context("open the row with Enter")?;

            expect(transcript.get_by_text(CALL_INPUT, false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the opened row shows its input")?;
            let focused = session
                .page
                .evaluate_value("document.activeElement.tagName")
                .await?;
            anyhow::ensure!(
                focused == "SUMMARY",
                "the focus stays on the row, got {focused}"
            );
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Slow answer": the opened row shows "Loading…" until the content replaces
/// it.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_opened_row_shows_loading_until_its_content_arrives() -> Result<()> {
    fixture::run(
        "an_opened_row_shows_loading_until_its_content_arrives",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            // The answer of the load is held until the test releases it.
            let load = HeldLoad::new();
            load.install(session).await?;
            db::append_tool_call(&world.pool, &key, 1, "lazy-2", "Read settings").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Read settings");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;

            summary.click(None).await.context("open the row")?;
            load.wait_held().await?;

            expect(transcript.locator(".tool-load-loading"))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row shows Loading… while the answer is on its way")?;
            load.release();

            expect(transcript.get_by_text(CALL_INPUT, false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the content replaces the button")?;
            expect(transcript.locator(".tool-load-loading"))
                .with_timeout(UI_TIMEOUT)
                .to_have_count(0)
                .await
                .context("a loaded row has no button left")?;
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Reopen a row": closing and reopening a loaded row shows its content at
/// once, without a new request.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_reopened_row_shows_its_content_without_a_new_request() -> Result<()> {
    fixture::run(
        "a_reopened_row_shows_its_content_without_a_new_request",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            let loads = Arc::new(AtomicUsize::new(0));
            let seen = Arc::clone(&loads);
            session
                .page
                .route("**/tool-calls/*", move |route| {
                    let seen = Arc::clone(&seen);
                    async move {
                        seen.fetch_add(1, Ordering::SeqCst);
                        route.continue_(None).await
                    }
                })
                .await?;
            db::append_tool_call(&world.pool, &key, 1, "lazy-3", "Read settings").await?;
            let transcript = open_row(session, "Read settings").await?;
            let summary = row_summary(&transcript, "Read settings");

            summary.click(None).await.context("close the row")?;
            summary.click(None).await.context("reopen the row")?;

            expect(transcript.get_by_text(CALL_INPUT, false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the reopened row shows its content at once")?;
            anyhow::ensure!(
                loads.load(Ordering::SeqCst) == 1,
                "one request for the row, got {}",
                loads.load(Ordering::SeqCst)
            );
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Row that arrived live": a new tool call on an open page arrives without
/// its content, and opening its row loads it.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_row_that_arrived_live_loads_its_content_when_opened() -> Result<()> {
    fixture::run(
        "a_row_that_arrived_live_loads_its_content_when_opened",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            // The page is open; the call arrives over its stream.
            db::append_tool_call(&world.pool, &key, 1, "lazy-4", "Read settings").await?;
            open_row(session, "Read settings").await?;
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Archived chat": a tool call row in the transcript of an archived chat,
/// selected in the archive modal, loads its content in the modal.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_tool_call_row_of_an_archived_chat_loads_its_content_in_the_modal() -> Result<()> {
    fixture::run(
        "a_tool_call_row_of_an_archived_chat_loads_its_content_in_the_modal",
        |world| async move {
            let session = &world.session;
            // A chat whose turn ends without output: no marker of the chat script matches.
            let topic = world.unique("Plan the archive");
            let chat = session
                .create_chat(&world.env, data::CHAT_PROJECT_KEY, &topic)
                .await?;
            world.wait_for_status(&chat, TaskStatus::Waiting).await?;
            db::append_tool_call(&world.pool, &chat, 1, "lazy-5", "Read settings").await?;
            session.archive_chat().await?;

            // The modal part runs at phone width: at desktop width the projects nav takes the
            // whole height of the list column when there are many projects (the seed creates 35),
            // so the chat list with the "Archived chats" button has no height to click.
            session.page.set_viewport_size(PHONE).await?;

            // The archive modal of the project, with the chat selected.
            session
                .page
                .goto(
                    &format!(
                        "{}/chats?project={}",
                        world.env.base_url,
                        data::CHAT_PROJECT_KEY
                    ),
                    None,
                )
                .await?;
            session
                .page
                .get_by_role(
                    AriaRole::Button,
                    Some(GetByRoleOptions::default().name("Archived chats")),
                )
                .click(None)
                .await
                .context("open the archive modal")?;
            let dialog = session.page.locator("dialog#archive");
            expect(dialog.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            // The row shows the topic twice, as its title and as its last message, so the text
            // matches two elements; the link of the row is unique.
            dialog
                .get_by_role(
                    AriaRole::Link,
                    Some(GetByRoleOptions::default().name(&topic)),
                )
                .click(None)
                .await
                .context("select the archived chat")?;

            let transcript = dialog.locator("#transcript");
            let summary = row_summary(&transcript, "Read settings");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row of the archived chat")?;
            summary.click(None).await.context("open the row")?;
            expect(transcript.get_by_text(CALL_INPUT, false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the content loads in the modal")?;
            Ok(())
        },
    )
    .await
}

/// task-ui, "Failed load of tool call content", scenario "No connection": the row stays open
/// with the button "Load content", and a toast says the server could not be reached.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_row_opened_offline_keeps_its_load_button_and_shows_a_toast() -> Result<()> {
    fixture::run(
        "a_row_opened_offline_keeps_its_load_button_and_shows_a_toast",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            db::append_tool_call(&world.pool, &key, 1, "lazy-6", "Read settings").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Read settings");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;

            session.set_offline(true).await?;
            summary.click(None).await.context("open the row offline")?;

            expect(button_in(&transcript, "Load content"))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row keeps its load button")?;
            expect(session.page.locator("#toasts"))
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("Could not reach the server")
                .await
                .context("the toast names the lost connection")?;
            session.set_offline(false).await?;
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Server error": the row stays open with the button, and a toast shows the
/// error.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_row_whose_load_answers_an_error_keeps_its_button_and_shows_a_toast() -> Result<()> {
    fixture::run(
        "a_row_whose_load_answers_an_error_keeps_its_button_and_shows_a_toast",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            db::append_tool_call(&world.pool, &key, 1, "lazy-7", "Read settings").await?;
            // The load is answered by the server with an error: an unknown item.
            let missing = format!("{}/tasks/{key}/tool-calls/999999999", world.env.base_url);
            session
                .page
                .route("**/tool-calls/*", move |route| {
                    let missing = missing.clone();
                    async move {
                        route
                            .continue_(Some(ContinueOptions::builder().url(missing).build()))
                            .await
                    }
                })
                .await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Read settings");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;

            summary.click(None).await.context("open the row")?;

            expect(button_in(&transcript, "Load content"))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row keeps its load button")?;
            expect(session.page.locator("#toasts"))
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("404")
                .await
                .context("the toast shows the error")?;
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Try again with the button": with the connection back, Enter on the button
/// loads the content, and the focus moves to the row.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_failed_load_is_retried_with_the_button_and_the_focus_moves_to_the_row() -> Result<()> {
    fixture::run(
        "a_failed_load_is_retried_with_the_button_and_the_focus_moves_to_the_row",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            db::append_tool_call(&world.pool, &key, 1, "lazy-8", "Read settings").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Read settings");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            session.set_offline(true).await?;
            summary.click(None).await.context("open the row offline")?;
            let load = button_in(&transcript, "Load content");
            expect(load.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            session.set_offline(false).await?;

            load.press("Enter", None)
                .await
                .context("press the button with Enter")?;

            expect(transcript.get_by_text(CALL_INPUT, false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the button loads the content")?;
            let focused = session
                .page
                .evaluate_value("document.activeElement.tagName")
                .await?;
            anyhow::ensure!(
                focused == "SUMMARY",
                "the focus moves to the row, got {focused}"
            );
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Try again by reopening": with the connection back, closing and opening
/// the row loads the content.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_failed_load_is_retried_by_reopening_the_row() -> Result<()> {
    fixture::run(
        "a_failed_load_is_retried_by_reopening_the_row",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            db::append_tool_call(&world.pool, &key, 1, "lazy-9", "Read settings").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Read settings");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            session.set_offline(true).await?;
            summary.click(None).await.context("open the row offline")?;
            expect(button_in(&transcript, "Load content"))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            session.set_offline(false).await?;

            summary.click(None).await.context("close the row")?;
            summary.click(None).await.context("reopen the row")?;

            expect(transcript.get_by_text(CALL_INPUT, false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("reopening loads the content")?;
            Ok(())
        },
    )
    .await
}

/// task-ui, "Live updates of an opened tool call row", scenario "Running call finishes": the
/// open row of a running call shows the result when the call finishes, without an action.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_open_row_of_a_running_call_shows_the_result_when_it_finishes() -> Result<()> {
    fixture::run(
        "an_open_row_of_a_running_call_shows_the_result_when_it_finishes",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            db::append_running_tool_call(&world.pool, &key, 1, "lazy-10", "Run tests").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Run tests");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            summary.click(None).await.context("open the running row")?;
            // The opened row shows the input of the running call.
            expect(transcript.get_by_text("cargo test", true))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the opened running row shows its input")?;

            db::finish_tool_call(&world.pool, &key, 2, "lazy-10", "41 passed").await?;

            expect(transcript.get_by_text("41 passed", false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the open row shows the result")?;
            expect(transcript.get_by_text("completed", true))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row shows the finished status")?;
            expect(transcript.get_by_text("cargo test", true))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row stays open")?;
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Call finishes while the page is disconnected": the reconnect brings the
/// change with its content, and the row is still open.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_open_row_shows_the_result_of_a_call_that_finished_while_disconnected() -> Result<()> {
    fixture::run(
        "an_open_row_shows_the_result_of_a_call_that_finished_while_disconnected",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            db::append_running_tool_call(&world.pool, &key, 1, "lazy-11", "Run tests").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Run tests");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            summary.click(None).await.context("open the running row")?;
            expect(transcript.get_by_text("cargo test", true))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;

            session.set_offline(true).await?;
            db::finish_tool_call(&world.pool, &key, 2, "lazy-11", "41 passed").await?;
            session.set_offline(false).await?;

            expect(transcript.get_by_text("41 passed", false))
                .with_timeout(RECONNECT_TIMEOUT)
                .to_be_visible()
                .await
                .context("the reconnect brings the result")?;
            expect(transcript.get_by_text("cargo test", true))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row is still open")?;
            Ok(())
        },
    )
    .await
}

/// task-ui, scenario "Change while the content loads": the call finishes while the answer of
/// the load is on its way; the late answer with the older content must not replace the newer
/// content.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_change_while_the_content_loads_wins_over_the_late_answer() -> Result<()> {
    fixture::run(
        "a_change_while_the_content_loads_wins_over_the_late_answer",
        |world| async move {
            let key = held_task(&world).await?;
            let session = &world.session;
            // The answer of the load is fetched now (the running call) and delivered only when
            // released.
            let load = HeldLoad::new();
            load.install(session).await?;
            db::append_running_tool_call(&world.pool, &key, 1, "lazy-12", "Run tests").await?;
            let transcript = session.page.locator("#transcript");
            let summary = row_summary(&transcript, "Run tests");
            expect(summary.clone())
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await?;
            summary.click(None).await.context("open the running row")?;
            // The answer of the load is fetched and held.
            load.wait_held().await?;

            // The call finishes while the answer is held: the morph brings the new content.
            db::finish_tool_call(&world.pool, &key, 2, "lazy-12", "41 passed").await?;
            expect(transcript.get_by_text("41 passed", false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the change arrives with its content")?;

            // Release the older answer: it must not replace the newer content.
            load.release();
            load.wait_delivered().await?;
            expect(transcript.get_by_text("41 passed", false))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the late answer did not replace the newer content")?;
            expect(transcript.get_by_text("completed", true))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the row still shows the finished call")?;
            Ok(())
        },
    )
    .await
}
