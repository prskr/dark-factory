//! The contrast of the main pages (`e2e-runner`, "Contrast check of the main pages",
//! `just e2e-local`): axe-core's `color-contrast` rule runs over the pages in a light and in a dark
//! session and fails on text below 4.5:1 (3:1 for large text). The failure names the page, the
//! theme, the element, the ratio and the colours. Each group creates the content it checks and
//! waits for it before axe runs. Needs the environment of `E2eEnv`, so the tests are ignored by
//! default.

use anyhow::{Context, Result, ensure};
use df_e2e::browser::{self, Session};
use df_e2e::fixture::{self, World};
use df_e2e::wait::UI_TIMEOUT;
use df_e2e::{data, db};
use df_proto::transcript::v1::Diff;
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, ColorScheme, EmulateMediaOptions, GetByRoleOptions, Page};

/// What a session does before axe runs on a page. The page is waited for (`ready` is text the
/// seeded content shows), so a live region does not change under the check.
enum Step {
    /// Open `path` and wait for `ready`.
    Open { path: String, ready: String },
    /// Open the task and its details tab "Artifacts", and wait for the card of the artifact.
    ArtifactsTab { key: String },
    /// Open the saved system prompt of the persona in the preview of its Markdown field, and wait
    /// for `ready` (a selector of the rendered content) to show.
    PersonaPreview { display_name: String, ready: String },
    /// Open the task, open its edit tool call `title` and wait for the diff block.
    EditCall {
        key: String,
        title: String,
        path: String,
    },
}

fn open(path: impl Into<String>, ready: impl Into<String>) -> Step {
    Step::Open {
        path: path.into(),
        ready: ready.into(),
    }
}

impl Step {
    /// The page as the failure message names it.
    fn name(&self) -> String {
        match self {
            Self::Open { path, .. } => path.clone(),
            Self::ArtifactsTab { key } => format!("/tasks/{key} (Artifacts tab)"),
            Self::PersonaPreview { .. } => "the system prompt preview".to_owned(),
            Self::EditCall { key, .. } => format!("/tasks/{key} (opened edit call)"),
        }
    }

    async fn perform(&self, world: &World, session: &Session) -> Result<()> {
        let page = &session.page;
        match self {
            Self::Open { path, ready } => session.open_path(&world.env, path, ready).await,
            Self::ArtifactsTab { key } => {
                session.open_artifacts_tab(&world.env, key).await?;
                expect(page.locator("#panel-artifacts"))
                    .with_timeout(UI_TIMEOUT)
                    .to_contain_text(data::RESEARCH_ARTIFACT)
                    .await
                    .context("the Artifacts tab lists the artifact")
            }
            Self::PersonaPreview {
                display_name,
                ready,
            } => {
                session
                    .open_persona_page(&world.env, display_name, "System prompt")
                    .await?;
                page.get_by_role(
                    AriaRole::Radio,
                    Some(GetByRoleOptions::default().name("Preview").exact(true)),
                )
                .click(None)
                .await
                .context("show the preview of the system prompt")?;
                expect(page.locator(ready.as_str()))
                    .with_timeout(UI_TIMEOUT)
                    .to_be_visible()
                    .await
                    .with_context(|| format!("the preview renders {ready}"))
            }
            Self::EditCall { key, title, path } => {
                session
                    .open_path(&world.env, &format!("/tasks/{key}"), title)
                    .await?;
                page.locator("#transcript")
                    .get_by_text(title, true)
                    .click(None)
                    .await
                    .context("open the edit call")?;
                expect(browser::diff_block(page, path))
                    .with_timeout(UI_TIMEOUT)
                    .to_be_visible()
                    .await
                    .context("an opened edit call shows its diff block")
            }
        }
    }
}

/// Performs each step in `session`, runs axe and collects what failed. Nodes axe cannot measure go
/// to the log of the test.
async fn check(
    world: &World,
    session: &Session,
    theme: &str,
    steps: &[Step],
) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for step in steps {
        step.perform(world, session).await?;
        let report = browser::contrast_violations(&session.page).await?;
        let name = step.name();
        failures.extend(report.failures.iter().map(|f| f.describe(&name, theme)));
        for note in report.diagnostics {
            browser::report("contrast", &format!("{name} ({theme}): {note}"));
        }
    }
    Ok(failures)
}

/// Checks `steps` in the light session of the test and in a dark one, and fails with every
/// violation of both.
async fn check_both_themes(world: &World, steps: &[Step]) -> Result<()> {
    let mut failures = check(world, &world.session, "light", steps).await?;
    let dark = Session::start_logged_in_dark(&world.env).await?;
    let dark_failures = check(world, &dark, "dark", steps).await;
    dark.close_page().await;
    failures.extend(dark_failures?);
    assert!(
        failures.is_empty(),
        "{} contrast violations:\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

/// The inbox with a question card, the timeline of a task whose agent wrote a table with inline
/// code (the agent bubble, `md-agent`), its details tab "Artifacts" and the page of the Markdown
/// artifact.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn the_inbox_the_task_with_its_artifacts_and_the_artifact_meet_the_minimum_contrast()
-> Result<()> {
    fixture::run(
        "the_inbox_the_task_with_its_artifacts_and_the_artifact_meet_the_minimum_contrast",
        |world| async move {
            let researcher = world.start_research().await?.researcher;
            world.session.open_task(&world.env, &researcher).await?;
            world
                .session
                .expect_text("Writing down what I found.", UI_TIMEOUT)
                .await?;
            let question = world.unique("Which colour is the button?");
            db::raise_text_question(&world.pool, &researcher, &question).await?;

            check_both_themes(
                &world,
                &[
                    open("/requests", question),
                    open(format!("/tasks/{researcher}"), "Writing down what I found."),
                    Step::ArtifactsTab {
                        key: researcher.clone(),
                    },
                    open(
                        format!("/tasks/{researcher}/artifacts/{}", data::RESEARCH_ARTIFACT),
                        data::RESEARCH_FINDING,
                    ),
                ],
            )
            .await
        },
    )
    .await
}

/// A chat with a message.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_chat_meets_the_minimum_contrast() -> Result<()> {
    fixture::run("a_chat_meets_the_minimum_contrast", |world| async move {
        let chat = world
            .session
            .create_chat(
                &world.env,
                data::CHAT_PROJECT_KEY,
                "Contrast check of the chat page.",
            )
            .await?;
        check_both_themes(&world, &[open(format!("/chats/{chat}"), "Contrast check")]).await
    })
    .await
}

/// The preview of a Markdown field: a persona's system prompt with a table, inline code and a link.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn the_markdown_preview_meets_the_minimum_contrast() -> Result<()> {
    fixture::run(
        "the_markdown_preview_meets_the_minimum_contrast",
        |world| async move {
            let handle = world.unique("contrast");
            let display_name = format!("Contrast Bot {}", world.suffix);
            let email = format!("{handle}@example.org");
            world
                .session
                .create_persona(&world.env, &display_name, &handle, &email)
                .await?;
            world
                .session
                .write_system_prompt(
                    "Use `code` in prose and [a link](https://example.org).\n\n| Browser | Result |\n|---|---|\n| Firefox | `ok` and a sentence that reads like a long result |\n",
                )
                .await?;
            world.session.save_persona().await?;

            check_both_themes(
                &world,
                &[Step::PersonaPreview {
                    display_name,
                    ready: "[data-preview] table".to_owned(),
                }],
            )
            .await
        },
    )
    .await
}

/// The settings pages, read only.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn the_settings_pages_meet_the_minimum_contrast() -> Result<()> {
    fixture::run(
        "the_settings_pages_meet_the_minimum_contrast",
        |world| async move {
            check_both_themes(
                &world,
                &[
                    open("/projects", data::PROJECT_NAME),
                    open("/personas", "Personas"),
                    open("/credentials", data::CREDENTIAL_NAME),
                    open("/model-providers", "Model providers"),
                    open("/egress/allowlist", "Egress"),
                ],
            )
            .await
        },
    )
    .await
}

/// task-ui, "Syntax highlighting in diffs", scenario "Readable in both themes": an opened edit
/// call with a `.rs` diff whose changed lines carry a keyword (`let`), a string (`"cent"` /
/// `"cents"`), a comment (the second line of the `/* … */` block) and emphasised words (the
/// changed words within a line, `cent` / `cents` and `floor` / `round`), on their line and word
/// tints, in the light and in the dark theme.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_opened_diff_meets_the_minimum_contrast() -> Result<()> {
    fixture::run(
        "an_opened_diff_meets_the_minimum_contrast",
        |world| async move {
            let key = world.start_held_task("Check the contrast of a diff").await?;
            let diff = Diff {
                path: "src/money.rs".to_owned(),
                old_text: Some(
                    "/* Rounds to cents.\n   Half up. */\nfn round(amount: f64) -> f64 {\n    let cents = amount * 100.0;\n    let unit = \"cent\";\n    cents.floor() / 100.0\n}\n"
                        .to_owned(),
                ),
                new_text: "/* Rounds to cents.\n   Half away from zero. */\nfn round(amount: f64) -> f64 {\n    let cents = amount * 100.0;\n    let unit = \"cents\";\n    cents.round() / 100.0\n}\n"
                    .to_owned(),
                truncated: false,
            };
            let path = diff.path.clone();
            let title = format!("Edit {path}");
            db::append_edit_tool_call(&world.pool, &key, 1, "edit-1", &title, vec![diff]).await?;

            check_both_themes(&world, &[Step::EditCall { key, title, path }]).await
        },
    )
    .await
}

/// The computed color of the one span of class `cls` inside `region` whose text is exactly
/// `text`, as an `rgb(…)` string. Exactly one span must match: `querySelector` would silently
/// take the first of several.
async fn color_of_span(page: &Page, region: &str, cls: &str, text: &str) -> Result<String> {
    let region = serde_json::to_string(region)?;
    let cls = serde_json::to_string(cls)?;
    let text = serde_json::to_string(text)?;
    let color = page
        .evaluate_value(&format!(
            "(() => {{ const spans = [...document.querySelectorAll({region} + ' span.' + {cls})].filter((span) => span.textContent === {text}); if (spans.length !== 1) return 'matches=' + spans.length; return getComputedStyle(spans[0]).color; }})()"
        ))
        .await?;
    ensure!(
        !color.starts_with("matches="),
        "expected exactly one span of class {cls} with the text {text} in {region}: {color}"
    );
    Ok(color)
}

/// The computed colors of the keyword, the string and the comment of the fence in the open
/// preview, as `rgb(…)` strings.
async fn fence_colors(page: &Page) -> Result<serde_json::Value> {
    Ok(serde_json::json!({
        "keyword": color_of_span(page, "[data-preview]", "hl-keyword", "fn").await?,
        "string": color_of_span(page, "[data-preview]", "hl-string", "\"hi\"").await?,
        "comment": color_of_span(page, "[data-preview]", "hl-comment", "// greeting").await?,
    }))
}

/// markdown-rendering, "Code themes per color scheme", scenario "Default themes": with no code
/// themes configured, a fenced block takes the colors of `Dark Factory` — the light colors in the
/// light UI theme, the dark colors in the dark one — and its keywords, strings and comments meet
/// the minimum contrast. The fence sits in the preview of a persona's system prompt, which the
/// control plane renders like a message.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_fence_takes_the_default_theme_colors_and_meets_the_minimum_contrast() -> Result<()> {
    fixture::run(
        "a_fence_takes_the_default_theme_colors_and_meets_the_minimum_contrast",
        |world| async move {
            let handle = world.unique("contrast-fence");
            let display_name = format!("Contrast Fence {}", world.suffix);
            let email = format!("{handle}@example.org");
            world
                .session
                .create_persona(&world.env, &display_name, &handle, &email)
                .await?;
            world
                .session
                .write_system_prompt(
                    "```rust\nfn main() {\n    let s = \"hi\"; // greeting\n}\n```",
                )
                .await?;
            world.session.save_persona().await?;

            let step = || Step::PersonaPreview {
                display_name: display_name.clone(),
                ready: "[data-preview] pre.hl-code".to_owned(),
            };
            let mut failures = check(&world, &world.session, "light", &[step()]).await?;
            // The light colors of `Dark Factory` (`styles/input.css`).
            let light = fence_colors(&world.session.page).await?;
            for (slot, expected) in [
                ("keyword", "rgb(112, 26, 117)"),
                ("string", "rgb(20, 83, 45)"),
                ("comment", "rgb(68, 64, 60)"),
            ] {
                ensure!(
                    light[slot] == expected,
                    "the light {slot} of the fence is not `Dark Factory`: {light}"
                );
            }

            let dark = Session::start_logged_in_dark(&world.env).await?;
            let dark_run = async {
                let failures = check(&world, &dark, "dark", &[step()]).await?;
                // The dark colors of `Dark Factory`.
                let dark = fence_colors(&dark.page).await?;
                for (slot, expected) in [
                    ("keyword", "rgb(240, 171, 252)"),
                    ("string", "rgb(134, 239, 172)"),
                    ("comment", "rgb(214, 211, 209)"),
                ] {
                    ensure!(
                        dark[slot] == expected,
                        "the dark {slot} of the fence is not `Dark Factory`: {dark}"
                    );
                }
                Ok(failures)
            }
            .await;
            dark.close_page().await;
            failures.extend(dark_run?);
            assert!(
                failures.is_empty(),
                "{} contrast violations:\n{}",
                failures.len(),
                failures.join("\n")
            );
            Ok(())
        },
    )
    .await
}

/// markdown-rendering, "Code themes per color scheme", scenario "Scheme changes while the page is
/// open": a highlighted fence on a task page takes the colors of the browser's color scheme, and
/// switching the scheme with `emulate_media` — without a reload — changes the computed color of a
/// span from the light `Dark Factory` value to the dark one.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_fence_on_a_task_page_follows_the_color_scheme_without_a_reload() -> Result<()> {
    fixture::run(
        "a_fence_on_a_task_page_follows_the_color_scheme_without_a_reload",
        |world| async move {
            let key = world
                .start_held_task("Check the color scheme of a fence")
                .await?;
            // A complete agent message with a rust fence: the tool call after it closes the
            // message, and a complete message renders as Markdown, its fences highlighted.
            db::append_agent_text(
                &world.pool,
                &key,
                1,
                "m1",
                "```rust\nfn main() {\n    // greeting\n}\n```",
            )
            .await?;
            db::append_tool_call(&world.pool, &key, 2, "read-1", "Read a file").await?;
            world.session.open_task(&world.env, &key).await?;

            let page = &world.session.page;
            expect(page.locator("#transcript span.hl-comment"))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the fence on the task page is highlighted")?;
            // The light colors of `Dark Factory` (`styles/input.css`).
            let light = color_of_span(page, "#transcript", "hl-keyword", "fn").await?;
            ensure!(
                light == "rgb(112, 26, 117)",
                "the light keyword of the fence is not `Dark Factory`: {light}"
            );

            // Switch the color scheme without a reload: the span takes the dark color.
            page.emulate_media(
                EmulateMediaOptions::builder()
                    .color_scheme(ColorScheme::Dark)
                    .build(),
            )
            .await?;
            let dark = color_of_span(page, "#transcript", "hl-keyword", "fn").await?;
            ensure!(
                dark == "rgb(240, 171, 252)",
                "the keyword did not take the dark `Dark Factory` color without a reload: {dark}"
            );
            Ok(())
        },
    )
    .await
}
