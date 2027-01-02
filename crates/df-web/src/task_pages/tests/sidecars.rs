//! The "Sidecars" section of the task page and the sidecar log modal (`sidecar-services`,
//! "Sidecar logs for humans" and "Sidecar log rendering").

use axum::http::StatusCode;
use df_core::RunId;
use df_core::seams::SidecarState;
use df_core::sidecar::SidecarSpec;

use crate::htmx::Region;
use crate::testkit::html::Document;
use crate::testkit::{TestApp, insert_run, new_task, seed, text};

/// Run 3 of `DF-1` with sidecar `postgres`, in `state`.
async fn run_with_postgres(app: &TestApp, state: &str) -> RunId {
    let seeded = seed(&app.pool).await;
    let task = new_task(&app.pool, &seeded, "Sidecars").await;
    let run = insert_run(&app.pool, task.id, 3, state).await;
    let sidecars = serde_json::to_value([SidecarSpec::new("postgres", "postgres:17")]).unwrap();
    sqlx::query("UPDATE runs SET sidecars = $2 WHERE id = $1")
        .bind(run)
        .bind(sidecars)
        .execute(&app.pool)
        .await
        .unwrap();
    RunId::from_uuid(run)
}

async fn get(app: &TestApp, uri: &str) -> String {
    let response = app.get_htmx(uri, &app.login().await).await;
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    text(response).await
}

const SECTION: &str = "/tasks/DF-1/sidecars";

fn log_uri(run: RunId) -> String {
    format!("/tasks/DF-1/runs/{run}/sidecars/postgres/log")
}

#[tokio::test]
async fn the_task_page_loads_the_section_between_properties_and_dependencies() {
    let app = TestApp::new().await;
    run_with_postgres(&app, "running").await;

    let html = text(app.get("/tasks/DF-1", &app.login().await).await).await;
    let document = Document::parse(&html);

    let placeholder = document.by_id(Region::TaskSidecars.id());
    assert_eq!(placeholder.attr("hx-get"), Some(SECTION));
    // The section loads between the properties and the dependencies.
    let properties = html.find("Persona").unwrap();
    let dependencies = html.find("id=\"dependencies\"").unwrap();
    let at = html.find(&format!("hx-get=\"{SECTION}\"")).unwrap();
    assert!(properties < at && at < dependencies, "{html}");
}

#[tokio::test]
async fn the_section_lists_each_sidecar_with_state_restarts_and_a_log_action() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    app.provider
        .set_sidecar_log(run, "postgres", SidecarState::Running, 2, &[]);

    let html = get(&app, SECTION).await;
    let document = Document::parse(&html);
    let section = document.by_id(Region::TaskSidecars.id());

    let text = section.text();
    for part in ["Sidecars", "postgres", "running · 2 restarts"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let uri = log_uri(run);
    let log = document.by_role("button", "Log of sidecar postgres");
    assert_eq!(log.attr("hx-get"), Some(uri.as_str()));
    assert!(log.is_inside(&section));
}

#[tokio::test]
async fn the_section_is_a_closed_disclosure_with_the_count() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    app.provider
        .set_sidecar_log(run, "postgres", SidecarState::Running, 2, &[]);

    let html = get(&app, SECTION).await;
    let document = Document::parse(&html);
    let section = document.by_id(Region::TaskSidecars.id());

    // A closed disclosure like "Runs": the reader opens it, and `open` is in `morphIgnore`,
    // so a live update keeps the choice.
    assert_eq!(section.tag(), "details");
    assert_eq!(section.attr("open"), None);
    // The header shows the title and the number of sidecars.
    let text = section.text();
    assert!(text.starts_with("Sidecars 1"), "{text}");
}

#[tokio::test]
async fn a_waiting_sidecar_shows_its_reason_and_no_restarts() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    let waiting = SidecarState::Waiting("CrashLoopBackOff".into());
    app.provider
        .set_sidecar_log(run, "postgres", waiting, 0, &[]);

    let html = get(&app, SECTION).await;
    let document = Document::parse(&html);
    let text = document.by_id(Region::TaskSidecars.id()).text();

    assert!(text.contains("CrashLoopBackOff · no restarts"), "{text}");
}

#[tokio::test]
async fn sidecars_the_provider_cannot_read_are_said_to_be_unreadable() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    app.provider.break_sidecar_log(run, "postgres");

    let html = get(&app, SECTION).await;
    let document = Document::parse(&html);
    let section = document.by_id(Region::TaskSidecars.id());

    assert_eq!(section.tag(), "details");
    assert_eq!(section.attr("open"), None);
    // The note stands alone in the closed disclosure; without rows the header carries no count.
    let text = section.text();
    assert!(
        text.starts_with("Sidecars The sidecars can't be read right now."),
        "{text}",
    );
    assert!(document.all_by_role("button").is_empty(), "{html}");
}

#[tokio::test]
async fn after_the_pod_is_gone_the_section_says_so_and_offers_no_log() {
    let app = TestApp::new().await;
    run_with_postgres(&app, "succeeded").await;

    let html = get(&app, SECTION).await;
    let document = Document::parse(&html);
    let section = document.by_id(Region::TaskSidecars.id());

    assert_eq!(section.tag(), "details");
    assert_eq!(section.attr("open"), None);
    let text = section.text();
    assert!(
        text.starts_with("Sidecars Logs are gone with the sandbox."),
        "{text}",
    );
    assert!(document.all_by_role("button").is_empty(), "{html}");
}

#[tokio::test]
async fn a_run_still_waiting_for_its_pod_shows_nothing_and_asks_again() {
    let app = TestApp::new().await;
    run_with_postgres(&app, "provisioning").await;

    let html = get(&app, SECTION).await;
    let document = Document::parse(&html);
    let placeholder = document.by_id(Region::TaskSidecars.id());

    assert_eq!(placeholder.attr("hx-get"), Some(SECTION));
    assert_eq!(placeholder.attr("hx-trigger"), Some("load delay:10s"));
    assert_eq!(placeholder.text(), "");
}

#[tokio::test]
async fn a_task_without_sidecars_has_an_empty_section() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let task = new_task(&app.pool, &seeded, "No sidecars").await;
    insert_run(&app.pool, task.id, 1, "running").await;

    let html = get(&app, SECTION).await;

    assert!(html.trim().is_empty(), "{html}");
}

#[tokio::test]
async fn the_log_modal_shows_numbered_lines_and_refresh_shows_new_ones() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    let set = |lines: &[&str]| {
        app.provider
            .set_sidecar_log(run, "postgres", SidecarState::Running, 2, lines);
    };
    set(&["database system is ready"]);

    let first = get(&app, &log_uri(run)).await;
    let document = Document::parse(&first);
    let dialog = document.by_id("modal");

    assert_eq!(
        document.by_role("heading", "Log of sidecar postgres").tag(),
        "h2"
    );
    let text = dialog.text();
    for part in [
        "DF-1 run 3 · running · 2 restarts · last 500 lines",
        "1 database system is ready",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let uri = log_uri(run);
    let refresh = document.by_role("button", "Refresh");
    assert_eq!(refresh.attr("hx-get"), Some(uri.as_str()));
    assert!(refresh.is_inside(&dialog));
    assert!(document.by_role("button", "Close").is_inside(&dialog));
    // Refresh sits in the header of the dialog, before Close.
    let refresh_at = first.find(">Refresh<").unwrap();
    let close_at = first.find("aria-label=\"Close\"").unwrap();
    assert!(refresh_at < close_at, "{first}");

    set(&["database system is ready", "checkpoint starting"]);
    let refreshed = get(&app, &log_uri(run)).await;
    let document = Document::parse(&refreshed);
    let text = document.by_id("modal").text();
    assert!(text.contains("2 checkpoint starting"), "{text}");
}

#[tokio::test]
async fn the_log_modal_removes_escape_codes_and_shows_markup_as_text() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    let lines = [
        "\u{1b}[32mgreen\u{1b}[0m line",
        "<script>alert(1)</script>",
        "crlf line\r",
    ];
    app.provider
        .set_sidecar_log(run, "postgres", SidecarState::Running, 1, &lines);

    let html = get(&app, &log_uri(run)).await;
    let document = Document::parse(&html);
    let text = document.by_id("modal").text();

    assert!(text.contains("green line"), "{text}");
    assert!(!html.contains('\u{1b}'), "{html}");
    assert!(text.contains("crlf line"), "{text}");
    assert!(text.contains("· 1 restart ·"), "{text}");
    // Markup in a line shows as text: escaped in the source, decoded by the parser.
    assert!(text.contains("<script>alert(1)</script>"), "{text}");
    assert!(!html.contains("<script>alert"), "{html}");
}

#[tokio::test]
async fn the_log_modal_of_a_gone_pod_says_so() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "succeeded").await;

    let html = get(&app, &log_uri(run)).await;
    let document = Document::parse(&html);
    let text = document.by_id("modal").text();

    assert!(text.contains("Logs are gone with the sandbox."), "{text}");
}

#[tokio::test]
async fn the_log_of_a_sidecar_the_run_does_not_have_is_not_found() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;

    let response = app
        .get_htmx(
            &format!("/tasks/DF-1/runs/{run}/sidecars/other/log"),
            &app.login().await,
        )
        .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
