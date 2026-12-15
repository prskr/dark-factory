//! Tests of the project image source of the project form (`configuration-management`, "Project
//! image source", "Leaving the build source", "Project without usable image source").

use axum::http::StatusCode;
use df_core::ImageBuildConfig;
use df_core::config::BuildContainerConfig;

use super::{REPO, assert_project_created, assert_project_saved};
use crate::ImageSources;
use crate::testkit::{TestApp, form, seed, tag_around, text};

fn builds() -> ImageBuildConfig {
    ImageBuildConfig {
        namespace: "df-builds".into(),
        registry_prefix: "registry.example.org/df".into(),
        push_secret: "df-push".into(),
        builder: BuildContainerConfig {
            image: "builder:1".into(),
            ..BuildContainerConfig::default()
        },
        pusher: BuildContainerConfig {
            image: "pusher:1".into(),
            ..BuildContainerConfig::default()
        },
        ..ImageBuildConfig::default()
    }
}

fn everything() -> ImageSources {
    ImageSources {
        default_image: Some("ghcr.io/example/base:1".into()),
        build: builds(),
    }
}

/// The form of project `DF` as the settings page posts it, with the given image fields.
fn project_post(source: &str, image: &str) -> String {
    form(&[
        ("key", "DF"),
        ("name", "Dark Factory"),
        ("repo_url", REPO),
        ("issue_tracker_url", ""),
        ("image_source", source),
        ("image", image),
        ("base_branch", "main"),
        ("adapter_command", ""),
        ("forge_credential_id", ""),
        ("webhook_wake", "members"),
    ])
}

async fn stored_image(app: &TestApp) -> (String, Option<String>) {
    sqlx::query_as("SELECT image_source, image FROM projects WHERE key = 'DF'")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

fn position(html: &str, needle: &str) -> usize {
    html.find(needle)
        .unwrap_or_else(|| panic!("{needle} missing in {html}"))
}

#[tokio::test]
async fn the_form_offers_the_enabled_choices_in_order_with_their_descriptions() {
    let app = TestApp::with_images(everything()).await;
    seed(&app.pool).await;
    let html = text(app.get("/projects/DF", &app.login().await).await).await;

    let image = position(&html, ">Image</label>");
    let described = position(&html, "A ready-made image reference.");
    let build = position(&html, ">Build from repository</label>");
    let build_text = position(
        &html,
        "Built from .dark-factory/Containerfile on the base branch.",
    );
    let default = position(&html, ">Instance default</label>");
    let default_text = position(&html, "ghcr.io/example/base:1");
    assert!(image < described && described < build && build < build_text);
    assert!(build_text < default && default < default_text);
    assert!(html.contains(">Project image</legend>") || html.contains(">Project image<"));
    // The reference field sits under the "Image" row, before the next choice.
    let field = position(&html, "id=\"image\"");
    assert!(described < field && field < build, "{html}");
}

#[tokio::test]
async fn an_incomplete_build_configuration_hides_the_build_choice_and_names_the_missing_key() {
    let mut incomplete = builds();
    incomplete.push_secret.clear();
    let app = TestApp::with_images(ImageSources {
        default_image: None,
        build: incomplete,
    })
    .await;
    seed(&app.pool).await;

    let html = text(app.get("/projects/DF", &app.login().await).await).await;

    assert!(!html.contains(">Build from repository</label>"), "{html}");
    assert!(html.contains(
        "Build from repository is not available: the instance configuration lacks imageBuild.pushSecret."
    ));
}

#[tokio::test]
async fn without_a_default_image_the_form_does_not_offer_the_instance_default() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let html = text(app.get("/projects/DF", &app.login().await).await).await;

    assert!(!html.contains(">Instance default</label>"), "{html}");
}

#[tokio::test]
async fn a_new_project_on_the_instance_default_is_stored_without_an_image_reference() {
    let app = TestApp::with_images(everything()).await;

    let response = app
        .post(
            "/projects",
            &project_post("default", ""),
            &app.login().await,
        )
        .await;

    assert_project_created(&response);
    assert_eq!(stored_image(&app).await, ("default".into(), None));
}

#[tokio::test]
async fn the_image_choice_without_a_reference_is_refused_under_the_field() {
    let app = TestApp::with_images(everything()).await;

    let response = app
        .post(
            "/projects",
            &project_post("image", "  "),
            &app.login().await,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(html.contains("Enter an image reference."), "{html}");
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn a_form_without_the_choice_stores_the_posted_reference_as_the_image_source() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let response = app
        .post(
            "/projects/DF",
            &project_post("", "ghcr.io/example/new:2"),
            &app.login().await,
        )
        .await;

    assert_project_saved(&response);
    assert_eq!(
        stored_image(&app).await,
        ("image".into(), Some("ghcr.io/example/new:2".into()))
    );
}

#[tokio::test]
async fn a_source_the_instance_does_not_offer_cannot_be_chosen() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    for source in ["build", "default"] {
        let response = app
            .post(
                "/projects/DF",
                &project_post(source, ""),
                &app.login().await,
            )
            .await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{source}"
        );
    }
    assert_eq!(
        stored_image(&app).await,
        ("image".into(), Some("img:latest".into()))
    );
}

#[tokio::test]
async fn switching_to_the_build_source_starts_build_1_and_audits_it() {
    let app = TestApp::with_images(everything()).await;
    seed(&app.pool).await;

    let response = app
        .post(
            "/projects/DF",
            &project_post("build", ""),
            &app.login().await,
        )
        .await;

    assert_project_saved(&response);
    let builds: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT number, state, created_by FROM image_builds")
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(builds, [(1, "queued".into(), "Peter".into())]);
    let starts = super::audit(&app, "image_build.start").await;
    assert_eq!((starts.len(), starts[0]["number"].clone()), (1, 1.into()));
}

#[tokio::test]
async fn leaving_the_build_source_cancels_the_running_build_and_keeps_the_history() {
    let app = TestApp::with_images(everything()).await;
    seed(&app.pool).await;
    let cookie = app.login().await;
    app.post("/projects/DF", &project_post("build", ""), &cookie)
        .await;
    sqlx::query("UPDATE image_builds SET state = 'running'")
        .execute(&app.pool)
        .await
        .unwrap();

    let response = app
        .post("/projects/DF", &project_post("image", "img:2"), &cookie)
        .await;

    assert_project_saved(&response);
    let state: String = sqlx::query_scalar("SELECT state FROM image_builds WHERE number = 1")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(state, "cancelled");
    let page = app.get("/projects/DF/builds/1", &cookie).await;
    assert_eq!(page.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_project_on_a_source_the_instance_dropped_shows_the_notice_and_keeps_the_choice() {
    let app = TestApp::new().await;
    seed(&app.pool).await;
    sqlx::query("UPDATE projects SET image_source = 'default', image = NULL")
        .execute(&app.pool)
        .await
        .unwrap();

    let html = text(app.get("/projects/DF", &app.login().await).await).await;

    assert!(html.contains("No project image"), "{html}");
    assert!(html.contains(
        "DF uses the instance default image, but the instance sets no sandbox.defaultImage. Its tasks stay queued. Choose another image source and save."
    ));
    let radio = tag_around(&html, "id=\"image-source-default\"");
    assert!(radio.contains("checked"), "{radio}");
    assert!(html.contains("Not configured: the instance sets no sandbox.defaultImage."));
}

#[tokio::test]
async fn saving_a_usable_source_clears_the_notice_without_a_reload() {
    let app = TestApp::new().await;
    seed(&app.pool).await;
    sqlx::query("UPDATE projects SET image_source = 'default', image = NULL")
        .execute(&app.pool)
        .await
        .unwrap();
    let cookie = app.login().await;
    let page = text(app.get("/projects/DF", &cookie).await).await;
    assert!(page.contains("id=\"image-notice\""), "{page}");
    assert!(page.contains("No project image"), "{page}");

    let answer = text(
        app.post("/projects/DF", &project_post("image", "img:2"), &cookie)
            .await,
    )
    .await;

    let swap = position(&answer, "hx-target=\"#image-notice\"");
    assert!(
        answer[swap..].starts_with("hx-target=\"#image-notice\" hx-swap=\"innerHTML\"></template>"),
        "{}",
        &answer[swap..]
    );
    assert!(!answer.contains("No project image"), "{answer}");
}

#[tokio::test]
async fn saving_a_project_that_keeps_an_unusable_source_swaps_the_notice_in() {
    let app = TestApp::new().await;
    seed(&app.pool).await;
    sqlx::query("UPDATE projects SET image_source = 'default', image = NULL")
        .execute(&app.pool)
        .await
        .unwrap();
    let cookie = app.login().await;

    let answer = text(
        app.post("/projects/DF", &project_post("default", ""), &cookie)
            .await,
    )
    .await;

    let swap = position(&answer, "hx-target=\"#image-notice\"");
    assert!(answer[swap..].contains("No project image"), "{answer}");
}

#[tokio::test]
async fn a_project_with_a_usable_source_shows_no_notice() {
    let app = TestApp::with_images(everything()).await;
    seed(&app.pool).await;

    let html = text(app.get("/projects/DF", &app.login().await).await).await;

    assert!(!html.contains("No project image"), "{html}");
}
