//! The waiting reason of a queued task whose project has no usable image (`run-orchestration`,
//! "Runs wait for the project image").

use df_core::config::BuildContainerConfig;
use df_core::{ImageBuildConfig, ProjectId};
use df_db::catalog::Actor;
use df_db::image_builds::{BuildOutcome, dispatch_queued, finish_build, mark_running, start_build};

use crate::ImageSources;
use crate::testkit::{TestApp, new_task, seed, text};

fn sources() -> ImageSources {
    ImageSources {
        default_image: None,
        build: ImageBuildConfig {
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
        },
    }
}

/// Project `DF` builds its image; build `n` of `outcomes` ends as given, `None` stays queued and
/// `Some(None)`-like running is `Running`.
enum Build {
    Queued,
    Running,
    Succeeded,
    Failed,
}

async fn app_with_builds(builds: &[Build]) -> TestApp {
    // Boxed: the app's future holds the whole image build configuration (clippy::large_futures).
    let app = Box::pin(TestApp::with_images(sources())).await;
    let seeded = seed(&app.pool).await;
    new_task(&app.pool, &seeded, "t").await;
    sqlx::query("UPDATE projects SET image_source = 'build'")
        .execute(&app.pool)
        .await
        .unwrap();
    let (principal, roles) = crate::testkit::actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    for build in builds {
        let started = start_build(&app.pool, actor, ProjectId::from_uuid(seeded.project))
            .await
            .unwrap();
        if matches!(build, Build::Queued) {
            continue;
        }
        dispatch_queued(&app.pool, None).await.unwrap();
        mark_running(&app.pool, started.id).await.unwrap();
        match build {
            Build::Succeeded => {
                finish_build(
                    &app.pool,
                    started.id,
                    &BuildOutcome::Succeeded {
                        digest: "sha256:9f".into(),
                    },
                )
                .await
                .unwrap();
            }
            Build::Failed => {
                finish_build(
                    &app.pool,
                    started.id,
                    &BuildOutcome::Failed {
                        reason: "boom".into(),
                    },
                )
                .await
                .unwrap();
            }
            Build::Running | Build::Queued => {}
        }
    }
    app
}

async fn page(app: &TestApp) -> String {
    text(app.get("/tasks/DF-1", &app.login().await).await).await
}

#[tokio::test]
async fn a_failed_latest_build_is_named_with_a_link_to_its_page() {
    let app = app_with_builds(&[Build::Succeeded, Build::Failed]).await;

    let html = page(&app).await;

    assert!(
        html.contains("Waits for a successful image build of DF. "),
        "{html}"
    );
    assert!(
        html.contains("<a href=\"/projects/DF/builds/2\" class=\"underline\">Build #2</a> failed."),
        "{html}"
    );
}

#[tokio::test]
async fn a_queued_or_running_latest_build_is_named_with_its_state() {
    let queued = app_with_builds(&[Build::Queued]).await;
    assert!(page(&queued).await.contains("Build #1</a> is queued."));

    let running = app_with_builds(&[Build::Failed, Build::Running]).await;
    assert!(page(&running).await.contains("Build #2</a> is running."));
}

#[tokio::test]
async fn a_project_without_a_build_says_so() {
    let app = app_with_builds(&[]).await;

    assert!(
        page(&app)
            .await
            .contains("Waits for a successful image build of DF. No build yet.")
    );
}

#[tokio::test]
async fn a_misconfigured_project_links_to_its_settings() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    new_task(&app.pool, &seeded, "t").await;
    sqlx::query("UPDATE projects SET image_source = 'default', image = NULL")
        .execute(&app.pool)
        .await
        .unwrap();

    let html = page(&app).await;

    assert!(
        html.contains("Waits for a project image: <a href=\"/projects/DF\" class=\"underline\">DF</a> has no usable image source."),
        "{html}"
    );
}

#[tokio::test]
async fn a_project_with_a_usable_image_shows_no_waiting_reason() {
    let succeeded = app_with_builds(&[Build::Succeeded]).await;
    assert!(!page(&succeeded).await.contains("Waits for"));

    let plain = TestApp::new().await;
    let seeded = seed(&plain.pool).await;
    new_task(&plain.pool, &seeded, "t").await;
    assert!(!page(&plain).await.contains("Waits for"));
}
