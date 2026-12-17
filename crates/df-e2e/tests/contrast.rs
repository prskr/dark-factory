//! The contrast of the main pages (`e2e-runner`, "Contrast check of the main pages",
//! `just e2e-local`): axe-core's `color-contrast` rule runs over the pages in a light and in a dark
//! session and fails on text below 4.5:1 (3:1 for large text). The failure names the page, the
//! theme, the element, the ratio and the colours. Each group creates the content it checks and
//! waits for it before axe runs. Needs the environment of `E2eEnv`, so the tests are ignored by
//! default.

use anyhow::{Context, Result};
use df_e2e::browser::{self, Session};
use df_e2e::fixture::{self, World};
use df_e2e::wait::UI_TIMEOUT;
use df_e2e::{data, db};
use df_proto::transcript::v1::Diff;
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, GetByRoleOptions};

/// What a session does before axe runs on a page. The page is waited for (`ready` is text the
/// seeded content shows), so a live region does not change under the check.
enum Step {
    /// Open `path` and wait for `ready`.
    Open { path: String, ready: String },
    /// Open the task and its details tab "Artifacts", and wait for the card of the artifact.
    ArtifactsTab { key: String },
    /// Open the saved system prompt of the persona in the preview of its Markdown field.
    PersonaPreview { display_name: String },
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
            Self::PersonaPreview { display_name } => {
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
                expect(page.locator("[data-preview] table"))
                    .with_timeout(UI_TIMEOUT)
                    .to_be_visible()
                    .await
                    .context("the preview renders the table")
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

            check_both_themes(&world, &[Step::PersonaPreview { display_name }]).await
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
/// call with a diff of an added and a removed line on their tints. The path has an extension the
/// highlighter does not know: the syntax colours of the default code themes fail the minimum
/// contrast on their own background already (a `.rs` diff: comment #969896 on white 2.9:1), as in
/// a fenced block; that is a known limitation (`docs/tech-debt/TD-148.md`). The pair `floor` /
/// `round` carries the emphasised words ("Changed words within a line"), so their stronger tint
/// is checked too.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_opened_diff_meets_the_minimum_contrast() -> Result<()> {
    fixture::run(
        "an_opened_diff_meets_the_minimum_contrast",
        |world| async move {
            let key = world.start_held_task("Check the contrast of a diff").await?;
            let diff = Diff {
                path: "src/money.unknownext".to_owned(),
                old_text: Some(
                    "/* Rounds to cents.\n   Half up. */\nfn round(amount: f64) -> f64 {\n    let cents = amount * 100.0;\n    cents.floor() / 100.0\n}\n"
                        .to_owned(),
                ),
                new_text: "/* Rounds to cents.\n   Half away from zero. */\nfn round(amount: f64) -> f64 {\n    let cents = amount * 100.0;\n    cents.round() / 100.0\n}\n"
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
