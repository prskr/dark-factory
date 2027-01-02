//! Tests of the build list, the build page, its live log and the build actions
//! (`specs/image-builds`).

use std::time::Duration;

use axum::http::StatusCode;
use df_core::config::BuildContainerConfig;
use df_core::{ImageBuildConfig, ImageBuildId, ProjectId};
use df_db::catalog::Actor;
use df_db::image_builds::{
    BuildOutcome, LogContainer, append_log, cancel_build, dispatch_queued, finish_build,
    mark_running, record_commit, record_context, start_build,
};

use crate::ImageSources;
use crate::testkit::{SseReader, TestApp, seed, text};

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

/// An app with project `DF` that builds its image.
async fn app() -> (TestApp, ProjectId) {
    let app = TestApp::with_images(sources()).await;
    let seeded = seed(&app.pool).await;
    sqlx::query("UPDATE projects SET image_source = 'build'")
        .execute(&app.pool)
        .await
        .unwrap();
    (app, ProjectId::from_uuid(seeded.project))
}

async fn start(app: &TestApp, project: ProjectId) -> ImageBuildId {
    let (principal, roles) = crate::testkit::actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let id = start_build(&app.pool, actor, project).await.unwrap().id;
    sqlx::query("UPDATE image_builds SET created_by = 'Jane Doe' WHERE id = $1")
        .bind(id.as_uuid())
        .execute(&app.pool)
        .await
        .unwrap();
    id
}

/// A build that left the queue, read `4f1c2ab` of `main` and has its pod.
async fn running(app: &TestApp, project: ProjectId) -> ImageBuildId {
    let id = start(app, project).await;
    dispatch_queued(&app.pool, None).await.unwrap();
    record_commit(
        &app.pool,
        id,
        "4f1c2ab9d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f",
        "main",
    )
    .await
    .unwrap();
    record_context(
        &app.pool,
        id,
        "ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12",
        "registry.example.org/df/df:ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12-3",
    )
    .await
    .unwrap();
    mark_running(&app.pool, id).await.unwrap();
    id
}

async fn end(app: &TestApp, id: ImageBuildId, outcome: BuildOutcome) {
    finish_build(&app.pool, id, &outcome).await.unwrap();
}

fn failed(reason: &str) -> BuildOutcome {
    BuildOutcome::Failed {
        reason: reason.into(),
    }
}

/// The fixed time the retention tests record on a build, so the notes of the page are predictable
/// (`short_time` reads "Dec 20 04:05").
fn deleted_at() -> jiff_sqlx::Timestamp {
    jiff_sqlx::Timestamp::from("2026-12-20T04:05:06Z".parse::<jiff::Timestamp>().unwrap())
}

/// Records a deleted log on build `id`, bypassing the retention scan (design D8).
async fn mark_log_deleted(app: &TestApp, id: ImageBuildId) {
    sqlx::query("UPDATE image_builds SET log_deleted_at = $2 WHERE id = $1")
        .bind(id.as_uuid())
        .bind(deleted_at())
        .execute(&app.pool)
        .await
        .unwrap();
}

/// Records a deleted image on build `id`, bypassing the retention scan (design D8).
async fn mark_image_deleted(app: &TestApp, id: ImageBuildId) {
    sqlx::query("UPDATE image_builds SET image_deleted_at = $2 WHERE id = $1")
        .bind(id.as_uuid())
        .bind(deleted_at())
        .execute(&app.pool)
        .await
        .unwrap();
}

/// Records the registry's refusal of the image delete on build `id` (design D8).
async fn mark_image_refused(app: &TestApp, id: ImageBuildId, error: &str) {
    sqlx::query("UPDATE image_builds SET image_delete_error = $2 WHERE id = $1")
        .bind(id.as_uuid())
        .bind(error)
        .execute(&app.pool)
        .await
        .unwrap();
}

async fn page(app: &TestApp, uri: &str) -> String {
    let response = app.get(uri, &app.login().await).await;
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    text(response).await
}

async fn audit(app: &TestApp, action: &str) -> Vec<serde_json::Value> {
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
        .bind(action)
        .fetch_all(&app.pool)
        .await
        .unwrap()
}

fn position(html: &str, needle: &str) -> usize {
    html.find(needle)
        .unwrap_or_else(|| panic!("{needle} missing in {html}"))
}

/// The details column of a build page.
fn details_of(html: &str) -> &str {
    let details = &html[position(html, "<aside id=\"build-details\"")..];
    &details[..details.find("</aside>").unwrap()]
}

#[tokio::test]
async fn the_list_shows_the_builds_newest_first_with_cancel_only_on_the_running_one() {
    let (app, project) = app().await;
    let first = running(&app, project).await;
    end(
        &app,
        first,
        BuildOutcome::Succeeded {
            digest: "sha256:9f".into(),
        },
    )
    .await;
    let second = running(&app, project).await;
    end(&app, second, failed("boom")).await;
    running(&app, project).await;

    let html = page(&app, "/projects/DF").await;

    let list = &html[position(&html, "id=\"project-builds\"")..];
    let (three, two, one) = (
        position(list, ">#3<"),
        position(list, ">#2<"),
        position(list, ">#1<"),
    );
    assert!(three < two && two < one, "{list}");
    assert!(list.contains(">Cancel build<"), "{list}");
    assert_eq!(list.matches("/cancel\"").count(), 1, "{list}");
    assert!(list.contains("/projects/DF/builds/3/cancel"), "{list}");
    assert!(list.contains("by Jane Doe"), "{list}");
    assert!(
        list.contains("Builds read .dark-factory/ at the base branch. Runs start once the latest build succeeded."),
        "{list}"
    );
    assert!(list.contains(">Build image<"), "{list}");
}

#[tokio::test]
async fn a_queued_build_reads_queued_instead_of_started() {
    let (app, project) = app().await;
    start(&app, project).await;

    let html = page(&app, "/projects/DF").await;

    assert!(html.contains("Queued "), "{html}");
    assert!(!html.contains("Started "), "{html}");
}

#[tokio::test]
async fn a_build_source_chosen_before_saving_shows_no_builds_and_the_number_a_save_starts() {
    let app = TestApp::with_images(sources()).await;
    seed(&app.pool).await;

    let html = page(&app, "/projects/DF").await;

    let list = &html[position(&html, "id=\"project-builds\"")..];
    assert!(list.contains("No builds yet"), "{list}");
    assert!(
        list.contains("Saving the project starts build 1."),
        "{list}"
    );
    // The section shows only while the choice is "Build from repository".
    assert!(html.contains("x-show=\"source === 'build'\""), "{html}");
    assert!(!list[..list.find("</div>").unwrap()].contains(">Build image<"));
}

#[tokio::test]
async fn the_page_of_a_running_build_shows_its_details() {
    let (app, project) = app().await;
    running(&app, project).await;

    let html = page(&app, "/projects/DF/builds/1").await;

    assert!(html.contains(">Build #1<"), "{html}");
    // State, Cancel and the values sit in the details column, not in the title row.
    let details = &html[position(&html, "<aside id=\"build-details\"")..];
    let details = &details[..details.find("</aside>").unwrap()];
    assert!(details.contains(">Running<"), "{details}");
    assert!(
        details.contains(">Cancel<") && details.contains("hx-target=\"#build-details\""),
        "{details}"
    );
    assert!(details.contains("4f1c2ab on main"), "{details}");
    assert!(!html.contains("id=\"build-header\""), "{html}");
    // The log switches: wrapping off, following on while the build runs.
    assert!(
        html.contains("x-data=\"buildLog({&quot;follow&quot;:true})\""),
        "{html}"
    );
    assert!(
        html.contains(">Wrap lines<") && html.contains("id=\"build-follow\""),
        "{html}"
    );
    assert!(html.contains("4f1c2ab on main"), "{html}");
    assert!(html.contains("Not pushed yet"), "{html}");
    // Started "<time> by <name> · running for <duration>".
    let (_, after) = html
        .split_once("by Jane Doe · running for ")
        .unwrap_or_else(|| panic!("no running time in {html}"));
    let duration = after.split('<').next().unwrap();
    assert!(
        duration.chars().next().is_some_and(|c| c.is_ascii_digit()),
        "{duration:?}"
    );
    assert!(!html.contains(" · running<"), "{html}");
    assert!(html.contains(">Live<"), "{html}");
    // Long values show their ends; the whole value is the title.
    assert!(html.contains("ab12cd34ef56…ab12"), "{html}");
    assert!(
        html.contains("title=\"ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12\"")
    );
    assert!(html.contains("hx-sse:connect=\"/projects/DF/builds/1/events?after=0\""));
}

#[test]
#[expect(
    deprecated,
    reason = "legacy: compares script text, to be replaced by a browser test"
)]
fn the_log_component_follows_new_lines_on_the_page_and_lets_go_of_its_observer() {
    let js = crate::assets::script_source("buildLog.ts");

    assert!(js.contains("Alpine.data('buildLog'"), "{js}");
    // The page scrolls, not the log box: following scrolls the window.
    assert!(
        js.contains("new MutationObserver") && js.contains("window.scrollTo"),
        "{js}"
    );
    assert!(
        js.contains("destroy()") && js.contains(".disconnect()"),
        "{js}"
    );
    assert!(
        crate::layout::COMPONENT_SCRIPTS.contains(&"buildLog.js"),
        "registered before Alpine"
    );
}

#[tokio::test]
async fn the_log_marks_step_lines_and_numbers_the_stored_lines() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    append_log(
        &app.pool,
        id,
        LogContainer::Builder,
        "INFO[0011] RUN apt-get update\nReading package lists...\n",
    )
    .await
    .unwrap();

    let html = page(&app, "/projects/DF/builds/1").await;

    let log = &html[position(&html, "id=\"build-log\"")..];
    assert!(
        log.contains("font-semibold\">INFO[0011] RUN apt-get update"),
        "{log}"
    );
    assert!(
        log.contains("font-normal\">Reading package lists..."),
        "{log}"
    );
    assert!(
        log.contains(">1</span>") && log.contains(">2</span>"),
        "{log}"
    );
    assert!(log.contains("data-container=\"builder\""), "{log}");
}

#[tokio::test]
async fn output_with_html_is_shown_as_text() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    append_log(
        &app.pool,
        id,
        LogContainer::Builder,
        "<img src=x onerror=alert(1)>\n",
    )
    .await
    .unwrap();

    let html = page(&app, "/projects/DF/builds/1").await;

    assert!(
        html.contains("&lt;img src=x onerror=alert(1)&gt;"),
        "{html}"
    );
    assert!(!html.contains("<img src=x"));
}

#[tokio::test]
async fn a_log_that_dropped_output_starts_with_the_dropped_size() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    append_log(&app.pool, id, LogContainer::Builder, "x\n")
        .await
        .unwrap();
    sqlx::query("UPDATE image_builds SET log_dropped_bytes = $2 WHERE id = $1")
        .bind(id.as_uuid())
        .bind(5_i64 * 1024 * 1024)
        .execute(&app.pool)
        .await
        .unwrap();

    let html = page(&app, "/projects/DF/builds/1").await;

    assert!(
        html.contains("Earlier output dropped: 5.0 MiB. The log keeps the last 10 MiB."),
        "{html}"
    );
}

#[tokio::test]
async fn a_build_that_failed_before_its_pod_says_what_it_lacks() {
    let (app, project) = app().await;
    let id = start(&app, project).await;
    dispatch_queued(&app.pool, None).await.unwrap();
    record_commit(
        &app.pool,
        id,
        "9e3d1aa0000000000000000000000000000000aa",
        "main",
    )
    .await
    .unwrap();
    end(
        &app,
        id,
        failed(".dark-factory/Containerfile is missing at commit 9e3d1aa."),
    )
    .await;

    let html = page(&app, "/projects/DF/builds/1").await;

    let notice = position(&html, "Failed: ");
    let details = position(&html, "Context hash");
    assert!(notice < details, "the notice comes first: {html}");
    assert!(html.contains(".dark-factory/Containerfile is missing at commit 9e3d1aa."));
    for text in [
        "9e3d1aa on main",
        "Not computed",
        "Not built",
        "Not pushed",
        "No output: the build failed before its pod started.",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    assert!(
        !html.contains(">Cancel<") && !html.contains(">Live<"),
        "{html}"
    );
    // Nothing to follow once the build is over; wrapping stays.
    assert!(
        !html.contains("id=\"build-follow\"") && html.contains(">Wrap lines<"),
        "{html}"
    );
    assert!(!html.contains("/projects/DF/builds/1/events"), "{html}");
}

#[tokio::test]
async fn a_succeeded_build_shows_image_and_digest() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    end(
        &app,
        id,
        BuildOutcome::Succeeded {
            digest: "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
                .into(),
        },
    )
    .await;

    let html = page(&app, "/projects/DF/builds/1").await;

    assert!(html.contains(">Succeeded<"), "{html}");
    assert!(html.contains("sha256:9f86d081884c…0a08"), "{html}");
    assert!(
        html.contains("registry.example.org/df/df:ab12cd34ef56…ab12-3"),
        "{html}"
    );
}

/// `image-builds`, "Retention on the build page", scenario "Deleted log and image": the log
/// section shows only the deleted line, and the Image row the note below the image name.
#[tokio::test]
async fn a_build_whose_log_and_image_were_deleted_shows_the_retention_notes() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    append_log(&app.pool, id, LogContainer::Builder, "RUN echo building\n")
        .await
        .unwrap();
    end(
        &app,
        id,
        BuildOutcome::Succeeded {
            digest: "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
                .into(),
        },
    )
    .await;
    mark_log_deleted(&app, id).await;
    mark_image_deleted(&app, id).await;
    // The dropped-bytes counter stays (design D2), but the page shows no dropped note once the
    // log is gone.
    sqlx::query("UPDATE image_builds SET log_dropped_bytes = $2 WHERE id = $1")
        .bind(id.as_uuid())
        .bind(5_i64 * 1024 * 1024)
        .execute(&app.pool)
        .await
        .unwrap();

    let html = page(&app, "/projects/DF/builds/1").await;

    let log = &html[position(&html, "id=\"build-log\"")..];
    assert!(log.contains("Log deleted on Dec 20 04:05."), "{log}");
    assert!(!log.contains("RUN echo building"), "{log}");
    assert!(!html.contains("Earlier output dropped"), "{html}");
    assert!(!html.contains(">Wrap lines<"), "{html}");
    // The Image row keeps the image name, the note on its own line below it; the Digest row stays.
    let details = details_of(&html);
    let image = position(details, "registry.example.org/df/df:ab12cd34ef56…ab12-3");
    let note = position(details, "Deleted on Dec 20 04:05");
    assert!(image < note, "{details}");
    assert!(
        details.contains("class=\"block text-sm text-muted\""),
        "{details}"
    );
    assert!(details.contains("sha256:9f86d081884c…0a08"), "{details}");
}

/// `image-builds`, "Retention on the build page", scenario "Refused delete": the Image row shows
/// the registry's error below the image name.
#[tokio::test]
async fn a_refused_image_delete_shows_the_registry_error() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    end(
        &app,
        id,
        BuildOutcome::Succeeded {
            digest: "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
                .into(),
        },
    )
    .await;
    mark_image_refused(
        &app,
        id,
        "405 Method Not Allowed: The operation is unsupported.",
    )
    .await;

    let html = page(&app, "/projects/DF/builds/1").await;

    let details = details_of(&html);
    let image = position(details, "registry.example.org/df/df:ab12cd34ef56…ab12-3");
    let note = position(
        details,
        "Not deleted: 405 Method Not Allowed: The operation is unsupported.",
    );
    assert!(image < note, "{details}");
    assert!(!details.contains("Deleted on"), "{details}");
}

/// A registry error that holds HTML renders as text, not as markup.
#[tokio::test]
async fn a_registry_error_with_html_is_shown_as_text() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    end(
        &app,
        id,
        BuildOutcome::Succeeded {
            digest: "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
                .into(),
        },
    )
    .await;
    mark_image_refused(
        &app,
        id,
        "405 Method Not Allowed: <img src=x onerror=alert(1)>",
    )
    .await;

    let html = page(&app, "/projects/DF/builds/1").await;

    assert!(
        html.contains("Not deleted: 405 Method Not Allowed: &lt;img src=x onerror=alert(1)&gt;"),
        "{html}"
    );
    assert!(!html.contains("<img src=x"), "{html}");
}

/// `image-builds`, "Retention on the build page", scenario "Build without a digest": a retained
/// build without a digest shows the deleted log, but no note on the Image row.
#[tokio::test]
async fn a_retained_build_without_a_digest_shows_no_image_note() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    let (principal, roles) = crate::testkit::actor();
    cancel_build(
        &app.pool,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        id,
    )
    .await
    .unwrap();
    mark_log_deleted(&app, id).await;

    let html = page(&app, "/projects/DF/builds/1").await;

    assert!(html.contains("Log deleted on Dec 20 04:05."), "{html}");
    let details = details_of(&html);
    assert!(details.contains("Not built"), "{details}");
    assert!(
        !details.contains("Deleted on") && !details.contains("Not deleted:"),
        "{details}"
    );
}

#[tokio::test]
async fn an_unknown_build_is_not_found() {
    let (app, _) = app().await;

    let response = app.get("/projects/DF/builds/7", &app.login().await).await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cancelling_a_running_build_marks_it_cancelled_and_audits_it() {
    let (app, project) = app().await;
    running(&app, project).await;
    let cookie = app.login().await;

    let response = app.post("/projects/DF/builds/1/cancel", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains(">Cancelled<"), "{html}");
    assert!(!html.contains(">Cancel build<"), "{html}");
    let state: String = sqlx::query_scalar("SELECT state FROM image_builds")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(state, "cancelled");
    let audits = audit(&app, "image_build.cancel").await;
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0]["number"], 1);
}

#[tokio::test]
async fn cancelling_from_the_build_page_answers_with_the_details() {
    let (app, project) = app().await;
    running(&app, project).await;
    let request =
        crate::testkit::post_request("/projects/DF/builds/1/cancel", "", &app.login().await, true);
    let (mut parts, body) = request.into_parts();
    parts
        .headers
        .insert("hx-target", "build-details".parse().unwrap());

    let response = app.send(axum::http::Request::from_parts(parts, body)).await;

    let html = text(response).await;
    assert!(
        html.contains("id=\"build-details\"") && html.contains(">Cancelled<"),
        "{html}"
    );
    assert!(!html.contains(">Cancel<"), "{html}");
}

#[tokio::test]
async fn build_image_starts_the_next_build_and_cancels_the_running_one() {
    let (app, project) = app().await;
    running(&app, project).await;

    let response = app
        .post("/projects/DF/builds", "", &app.login().await)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let states: Vec<(i64, String)> =
        sqlx::query_as("SELECT number, state FROM image_builds ORDER BY number")
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert_eq!(states, [(1, "cancelled".into()), (2, "queued".into())]);
    let starts = audit(&app, "image_build.start").await;
    assert_eq!(starts.last().unwrap()["number"], 2);
}

#[tokio::test]
async fn build_image_is_refused_for_a_project_that_does_not_build() {
    let app = TestApp::with_images(sources()).await;
    seed(&app.pool).await;

    let response = app
        .post("/projects/DF/builds", "", &app.login().await)
        .await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    // The message shows in place, in the section the button swaps, not as an error page.
    assert!(
        response
            .extensions()
            .get::<crate::htmx::ErrorAnswer>()
            .is_none()
    );
    let html = text(response).await;
    assert!(html.contains("id=\"project-builds\""), "{html}");
    assert!(
        html.contains("DF does not build its image from the repository."),
        "{html}"
    );
    let builds: i64 = sqlx::query_scalar("SELECT count(*) FROM image_builds")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(builds, 0);
}

#[tokio::test]
async fn the_stream_appends_new_output_and_ends_with_the_build() {
    let (app, project) = app().await;
    let id = running(&app, project).await;
    append_log(&app.pool, id, LogContainer::Builder, "first\n")
        .await
        .unwrap();
    let cookie = app.login().await;
    let response = app
        .get("/projects/DF/builds/1/events?after=1", &cookie)
        .await;
    let mut events = SseReader::new(response);

    append_log(&app.pool, id, LogContainer::Builder, "RUN make\n")
        .await
        .unwrap();
    let frame = events.next().await;

    assert!(
        frame.data.contains("hx-target=\"#build-log\""),
        "{}",
        frame.data
    );
    assert!(
        frame.data.contains("font-semibold\">RUN make"),
        "{}",
        frame.data
    );
    // Numbering continues after the stored lines.
    assert!(frame.data.contains(">2</span>"), "{}", frame.data);

    end(&app, id, failed("exit code 2")).await;
    let frame = events.next().await;
    assert!(frame.data.contains("id=\"build-details\"") && frame.data.contains(">Failed<"));
    assert!(
        frame.data.contains("hx-target=\"#build-follow\""),
        "{}",
        frame.data
    );
    assert!(
        frame.data.contains("Failed: </span>exit code 2") || frame.data.contains("exit code 2")
    );
    assert!(
        frame.data.contains("hx-target=\"#build-stream\""),
        "{}",
        frame.data
    );
    assert!(events.ends_within(Duration::from_secs(5)).await);
}
