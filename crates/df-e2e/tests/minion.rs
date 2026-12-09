//! The factory minion (`factory-minion`, `just e2e-local`): turned on in the Factory minion
//! section with the fake upstream as provider (JSON answers), it writes the title of a task
//! created without one, shows its usage on the task, and answers the 🪄 buttons of the title
//! rename and the persona description. Needs the environment of `E2eEnv`, so the test is ignored
//! by default.
//!
//! The setting is instance-wide, and a task created while it is on gets no `set_task_title`
//! request. This is the only test of its binary, and the binaries run one after the other, so no
//! other test sees the minion on. The test turns it off again, also after a failure.

use std::sync::Arc;

use anyhow::{Context, Result};
use df_e2e::browser::{DESKTOP, PHONE, button, button_in};
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};
use playwright_rs::expect;
use playwright_rs::protocol::SelectOption;

/// The text the fake upstream answers every call with (`fake-acp-agent`, `upstream.rs`).
const ANSWER: &str = "Hello from the fake upstream.";
/// The title the board member gives the task.
const ORIGINAL: &str = "Original title";
const OPENAI_MODEL_ID: &str = "e2e-openai";
const DOWN_MODEL_ID: &str = "e2e-down";
/// A title (78 of at most 80 characters) too long for the row of a phone next to the key.
const LONG_TITLE: &str =
    "A title that is much too long for the row of a phone next to the key of a task";
/// Boxes of elements on one row differ by less than this in `y` (sub-pixel rounding of the
/// layout).
const SAME_ROW_PX: f64 = 2.0;
/// Right edges that are aligned differ by less than this (the input's border and the buttons'
/// rounding).
const ALIGNED_PX: f64 = 4.0;

/// The three providers of the test, named uniquely so that the test runs twice against the same
/// instance. The labels are how the Factory minion select shows their model.
struct Providers {
    openai: String,
    down: String,
    slow: String,
    /// The model of `slow`: the fake upstream holds a request for it until the next one arrives.
    slow_model: String,
}

impl Providers {
    fn new(world: &World) -> Self {
        Self {
            openai: world.unique("e2e-openai"),
            down: world.unique("e2e-down"),
            slow: world.unique("e2e-slow"),
            slow_model: format!("{}e2e", data::SLOW_MODEL_PREFIX),
        }
    }

    fn openai_label(&self) -> String {
        format!("{} · {OPENAI_MODEL_ID}", self.openai)
    }

    fn down_label(&self) -> String {
        format!("{} · {DOWN_MODEL_ID}", self.down)
    }

    fn slow_label(&self) -> String {
        format!("{} · {}", self.slow, self.slow_model)
    }
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn the_minion_writes_titles_and_descriptions_and_its_usage_shows_on_the_task() -> Result<()> {
    fixture::run(
        "the_minion_writes_titles_and_descriptions_and_its_usage_shows_on_the_task",
        |world| async move {
            // Three providers of the test: one on the OpenAI wire API (the fake upstream answers
            // it), one for a model the fake upstream holds until the next call, and one whose
            // upstream refuses the connection, for the failing call.
            let providers = Providers::new(&world);
            let created = create_providers(&world, &providers).await;
            let outcome = match created {
                Ok(()) => journey(&world, &providers).await,
                Err(e) => Err(e),
            };
            // Off again, whatever happened: the setting is shared by the instance. Turning the
            // minion on filled the empty description of the seeded persona: put it back.
            let off = select_model(&world, None).await;
            let restored = db::set_persona_description(&world.pool, data::PERSONA_HANDLE, "").await;
            let removed = remove_providers(&world, &providers).await;
            outcome.and(off).and(restored).and(removed)
        },
    )
    .await
}

async fn journey(world: &Arc<World>, providers: &Providers) -> Result<()> {
    let page = &world.session.page;
    // Scenario "Section with the minion off": the effort field is hidden while Off is selected.
    page.goto(&format!("{}/model-providers", world.env.base_url), None)
        .await
        .context("open the model providers")?;
    expect(page.locator("#minion-panel"))
        .to_contain_text("Factory minion")
        .await?;
    expect(page.locator("#minion-effort"))
        .to_be_hidden()
        .await?;

    // Selecting a model shows the field without a reload and lists the efforts of its wire API.
    let model = format!("{} · {}", data::MODEL_PROVIDER_NAME, data::PERSONA_MODEL);
    page.locator("#minion-model")
        .select_option(SelectOption::Label(model.clone()), None)
        .await?;
    expect(page.locator("#minion-effort"))
        .to_be_visible()
        .await?;
    expect(page.locator("#reasoning_effort"))
        .to_have_attribute("list", "minion-efforts-anthropic-messages")
        .await?;
    select_model(world, Some(&model)).await?;

    // Scenario "Minion makes the title": a task without a title gets a generated one.
    let key = world
        .session
        .create_task(
            &world.env,
            data::PROJECT_KEY,
            "Stop the nightly backup job from running twice.",
            None,
        )
        .await?;
    let (title, source) = eventually("the generated title", RUN_TIMEOUT, || async {
        let (title, source) = db::task_title(&world.pool, &key).await?;
        Ok((source == "generated").then_some((title, source)))
    })
    .await?;
    assert_eq!((title.as_str(), source.as_str()), (ANSWER, "generated"));

    // The minion's usage is a card after the run cards.
    world.session.open_task(&world.env, &key).await?;
    world.session.open_runs().await?;
    expect(page.locator("#minion-usage"))
        .to_contain_text("Factory minion")
        .await?;
    expect(page.locator("#minion-usage"))
        .to_contain_text("fake-model")
        .await?;

    rename_steps(world, providers, &key, &model).await?;
    persona_steps(world, providers, &model).await
}

/// The 🪄 button of the title rename: a suggestion, Cancel, a failing call and the pending state.
async fn rename_steps(
    world: &Arc<World>,
    providers: &Providers,
    key: &str,
    model: &str,
) -> Result<()> {
    let page = &world.session.page;
    // The board member gives the task a title of their own.
    open_rename(world).await?;
    page.locator("#title").fill(ORIGINAL, None).await?;
    button(page, "Save").click(None).await?;
    eventually("the saved title", UI_TIMEOUT, || async {
        let (title, source) = db::task_title(&world.pool, key).await?;
        Ok((title == ORIGINAL && source == "user").then_some(()))
    })
    .await?;

    // Scenario "Cancel the suggestion": the 🪄 button puts a title into the input, Cancel keeps
    // the old one, and nothing is stored.
    open_rename(world).await?;
    page.locator("#title").fill("My own title", None).await?;
    button(page, "Generate title from the description")
        .click(None)
        .await?;
    expect(page.locator("#title")).to_have_value(ANSWER).await?;
    button(page, "Cancel").click(None).await?;
    expect(page.locator("#task-head"))
        .to_contain_text(ORIGINAL)
        .await?;
    let (stored, source) = db::task_title(&world.pool, key).await?;
    assert_eq!((stored.as_str(), source.as_str()), (ORIGINAL, "user"));

    running_step(world, providers, key).await?;
    phone_step(world, key).await?;

    // Scenario "Call fails": the connection of the provider is refused at once; the error shows
    // and the typed text stays.
    select_model(world, Some(&providers.down_label())).await?;
    world.session.open_task(&world.env, key).await?;
    open_rename(world).await?;
    page.locator("#title").fill("Typed title", None).await?;
    button(page, "Generate title from the description")
        .click(None)
        .await?;
    expect(page.locator("#task-head [role=alert]"))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("The factory minion could not write a title. Try again.")
        .await
        .context("the error of the failed call")?;
    expect(page.locator("#title"))
        .to_have_value("Typed title")
        .await?;
    expect(page.locator("#title"))
        .not()
        .to_have_attribute("readonly", "")
        .await?;
    button(page, "Cancel").click(None).await?;
    select_model(world, Some(model)).await
}

/// Scenario "Running": the fake upstream holds the call of the slow model until a second call for
/// it arrives, so the field is read-only and keeps its text while the call is pending, however
/// long the page takes; a title suggestion fetched by the page is that second call, and the first
/// call takes its answer.
async fn running_step(world: &Arc<World>, providers: &Providers, key: &str) -> Result<()> {
    let page = &world.session.page;
    select_model(world, Some(&providers.slow_label())).await?;
    world.session.open_task(&world.env, key).await?;
    open_rename(world).await?;
    page.locator("#title").fill("Typed title", None).await?;
    button(page, "Generate title from the description")
        .click(None)
        .await?;
    expect(page.locator("#title"))
        .to_have_attribute("readonly", "")
        .await
        .context("the title input is read-only while the call is pending")?;
    expect(page.locator("#title"))
        .to_have_value("Typed title")
        .await?;

    // The second call is a request of the page itself (a second page would queue behind the event
    // streams of the first: the browser allows few connections per host).
    let second = page
        .evaluate_value(&format!(
            "fetch('/minion/tasks/{key}/title-suggestion', {{method: 'POST', headers: {{'HX-Request': 'true'}}}}).then(r => r.text())"
        ))
        .await
        .context("the second call")?;
    assert_eq!(second, ANSWER, "the second call is answered at once");

    expect(page.locator("#title"))
        .with_timeout(UI_TIMEOUT)
        .to_have_value(ANSWER)
        .await
        .context("the answer of the held call")?;
    expect(page.locator("#title"))
        .not()
        .to_have_attribute("readonly", "")
        .await?;
    Ok(())
}

/// Scenario "Rename on a phone": at 390 px a long title of the closed header is cut off on the
/// key's row; in the open rename the key and the input share a row and Save and Cancel sit
/// right-aligned on the next one, so the input keeps the width of the row.
async fn phone_step(world: &Arc<World>, key: &str) -> Result<()> {
    let page = &world.session.page;
    world.session.open_task(&world.env, key).await?;
    page.set_viewport_size(PHONE).await?;
    let checked: Result<()> = async {
        let head = page.locator("#task-head");
        open_rename(world).await?;
        page.locator("#title").fill(LONG_TITLE, None).await?;
        button_in(&head, "Save").click(None).await?;
        expect(button_in(&head, "Rename task"))
            .with_timeout(UI_TIMEOUT)
            .to_contain_text("A title that is much too long")
            .await
            .context("the long title is saved and the header is closed")?;
        let key_box = head
            .get_by_text(key, true)
            .bounding_box()
            .await?
            .with_context(|| format!("the key {key} has a box"))?;
        let title_button = button_in(&head, "Rename task")
            .bounding_box()
            .await?
            .context("the title button has a box")?;
        assert!(
            (key_box.y - title_button.y).abs() < title_button.height / 2.0,
            "the long title is cut off on the key's row: {key_box:?} {title_button:?}"
        );
        open_rename(world).await?;
        expect(page.locator("#title"))
            .to_be_visible()
            .await
            .context("the rename form shows on a phone")?;
        let key_box = head
            .get_by_text(key, true)
            .bounding_box()
            .await?
            .with_context(|| format!("the key {key} has a box"))?;
        let input = page
            .locator("#title")
            .bounding_box()
            .await?
            .context("the input has a box")?;
        let save = button_in(&head, "Save")
            .bounding_box()
            .await?
            .context("Save has a box")?;
        let cancel = button_in(&head, "Cancel")
            .bounding_box()
            .await?
            .context("Cancel has a box")?;
        assert!(
            (key_box.y - input.y).abs() < input.height,
            "key and input share a row: {key_box:?} {input:?}"
        );
        assert!(
            save.y >= input.y + input.height,
            "Save is on the next row: {save:?} {input:?}"
        );
        assert!(
            (save.y - cancel.y).abs() < SAME_ROW_PX
                && (cancel.x + cancel.width - (input.x + input.width)).abs() < ALIGNED_PX,
            "Save and Cancel are right-aligned with the input on one row: {save:?} {cancel:?} {input:?}"
        );
        assert!(
            // The row is the width left by the back link, the status badge and the Details button.
            input.width >= 160.0,
            "the input keeps the row width and is not squeezed by the buttons: {input:?}"
        );
        button_in(&head, "Cancel").click(None).await?;
        Ok(())
    }
    .await;
    page.set_viewport_size(DESKTOP).await?;
    checked
}

/// The persona description: filled in the background, the 🪄 button, and the effort suggestions
/// that follow the wire API of the selected model.
async fn persona_steps(world: &Arc<World>, providers: &Providers, model: &str) -> Result<()> {
    let page = &world.session.page;
    // Scenario "Persona without a description": turning the minion on filled the empty
    // description of the seeded persona.
    eventually("the filled persona description", RUN_TIMEOUT, || async {
        let stored = db::persona_description(&world.pool, data::PERSONA_HANDLE).await?;
        Ok((stored == ANSWER).then_some(()))
    })
    .await?;

    // The 🪄 button of the persona description replaces the text in the box and stores nothing.
    world
        .session
        .open_persona_page(&world.env, data::PERSONA_NAME, "General")
        .await?;
    page.locator("#description")
        .fill("typed text", None)
        .await?;
    button(page, "Generate description from the system prompt")
        .click(None)
        .await?;
    expect(page.locator("#description"))
        .to_have_value(ANSWER)
        .await?;

    // Selecting a model of the OpenAI wire API switches the suggestions of the effort field.
    page.goto(&format!("{}/model-providers", world.env.base_url), None)
        .await
        .context("open the model providers")?;
    page.locator("#minion-model")
        .select_option(SelectOption::Label(providers.openai_label()), None)
        .await?;
    expect(page.locator("#reasoning_effort"))
        .to_have_attribute("list", "minion-efforts-openai")
        .await?;
    page.locator("#minion-model")
        .select_option(SelectOption::Label(model.to_owned()), None)
        .await?;
    expect(page.locator("#reasoning_effort"))
        .to_have_attribute("list", "minion-efforts-anthropic-messages")
        .await?;
    Ok(())
}

/// Creates the three providers of the test.
async fn create_providers(world: &Arc<World>, providers: &Providers) -> Result<()> {
    db::create_model_provider(
        &world.pool,
        &providers.openai,
        data::MODEL_CREDENTIAL_NAME,
        "openai-chat",
        &data::fake_upstream_url(),
        OPENAI_MODEL_ID,
    )
    .await?;
    db::create_model_provider(
        &world.pool,
        &providers.slow,
        data::MODEL_CREDENTIAL_NAME,
        "openai-chat",
        &data::fake_upstream_url(),
        &providers.slow_model,
    )
    .await?;
    // Nothing listens on port 1 of the gateway's own host: the connection is refused at once.
    db::create_model_provider(
        &world.pool,
        &providers.down,
        data::MODEL_CREDENTIAL_NAME,
        "anthropic-messages",
        "http://127.0.0.1:1",
        DOWN_MODEL_ID,
    )
    .await
}

async fn remove_providers(world: &Arc<World>, providers: &Providers) -> Result<()> {
    let down = db::delete_model_provider(&world.pool, &providers.down).await;
    let slow = db::delete_model_provider(&world.pool, &providers.slow).await;
    db::delete_model_provider(&world.pool, &providers.openai)
        .await
        .and(slow)
        .and(down)
}

/// Opens the inline rename of the open task.
async fn open_rename(world: &Arc<World>) -> Result<()> {
    button(&world.session.page, "Rename task")
        .click(None)
        .await
        .context("open the rename")
}

/// Selects `model` ("Provider · model") in the Factory minion section, or Off, and saves.
async fn select_model(world: &Arc<World>, model: Option<&str>) -> Result<()> {
    let page = &world.session.page;
    page.goto(&format!("{}/model-providers", world.env.base_url), None)
        .await
        .context("open the model providers")?;
    let label = model.unwrap_or("Off");
    page.locator("#minion-model")
        .select_option(SelectOption::Label(label.to_owned()), None)
        .await
        .with_context(|| format!("select {label}"))?;
    page.locator("#minion-panel")
        .get_by_role(
            playwright_rs::protocol::AriaRole::Button,
            Some(
                playwright_rs::protocol::GetByRoleOptions::default()
                    .name("Save")
                    .exact(true),
            ),
        )
        .click(None)
        .await?;
    expect(page.locator("#minion-panel"))
        .to_contain_text("Factory minion saved")
        .await
        .with_context(|| format!("save {label}"))
}
