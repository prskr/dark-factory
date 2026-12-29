//! The "Sidecars" section of the task page and the sidecar log modal (`sidecar-services`,
//! "Sidecar logs for humans" and "Sidecar log rendering").

use axum::http::StatusCode;
use df_core::RunId;
use df_core::seams::SidecarState;
use df_core::sidecar::SidecarSpec;

use crate::testkit::{TestApp, attribute_value, insert_run, new_task, seed, tag_around, text};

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

/// The opening tag of the section root must carry `ws-details-full`, which the stylesheet hides
/// in the collapsed details strip, and no display utility that beats that rule from 1280 px:
/// the utilities layer wins over the components layer, so a `md:block` would keep the section
/// visible in the strip. A `max-*` variant only applies below 1280 px and is fine.
fn assert_hides_in_the_collapsed_strip(tag: &str) {
    assert!(tag.contains("ws-details-full"), "{tag}");
    let class = attribute_value(tag, "class").unwrap_or("");
    for token in class.split_whitespace() {
        let (variant, utility) = token.rsplit_once(':').map_or(("", token), |(v, u)| (v, u));
        let display = matches!(
            utility,
            "block"
                | "inline-block"
                | "inline"
                | "flex"
                | "inline-flex"
                | "grid"
                | "hidden"
                | "contents"
        );
        assert!(
            !display || variant.starts_with("max-"),
            "the display utility {token} applies from 1280 px and beats the strip rule: {tag}"
        );
    }
}

/// The opening tag of the answer, which is the root element of the section.
fn root_tag(html: &str) -> &str {
    &html[..=html.find('>').unwrap()]
}

#[tokio::test]
async fn the_task_page_loads_the_section_on_the_desktop_between_properties_and_dependencies() {
    let app = TestApp::new().await;
    run_with_postgres(&app, "running").await;

    let html = text(app.get("/tasks/DF-1", &app.login().await).await).await;

    let placeholder = tag_around(&html, "hx-get=\"/tasks/DF-1/sidecars\"");
    assert_hides_in_the_collapsed_strip(placeholder);
    // Desktop only: below 768 px the placeholder never intersects, so the section never loads.
    assert!(placeholder.contains("max-md:hidden"), "{placeholder}");
    let properties = html.find("Persona").unwrap();
    let dependencies = html.find("id=\"dependencies\"").unwrap();
    let at = html.find("hx-get=\"/tasks/DF-1/sidecars\"").unwrap();
    assert!(properties < at && at < dependencies, "{html}");
}

#[tokio::test]
async fn the_section_lists_each_sidecar_with_state_restarts_and_a_log_action() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    app.provider
        .set_sidecar_log(run, "postgres", SidecarState::Running, 2, &[]);

    let html = get(&app, SECTION).await;

    for part in [">Sidecars<", ">postgres<", "running · 2 restarts", ">Log<"] {
        assert!(html.contains(part), "{part}: {html}");
    }
    assert!(
        html.contains(&format!("hx-get=\"{}\"", log_uri(run))),
        "{html}"
    );
}

#[tokio::test]
async fn the_section_is_a_closed_disclosure_with_the_count_and_hides_in_the_collapsed_strip() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    app.provider
        .set_sidecar_log(run, "postgres", SidecarState::Running, 2, &[]);

    let html = get(&app, SECTION).await;

    // The root is a closed disclosure like "Runs": the reader opens it, and `open` is in
    // `morphIgnore`, so a live update keeps the choice.
    assert!(html.starts_with("<details"), "{html}");
    assert!(!html.contains("<details open"), "{html}");
    let root = root_tag(&html);
    assert_hides_in_the_collapsed_strip(root);
    // Desktop only, like the placeholder it replaces.
    assert!(root.contains("max-md:hidden"), "{root}");
    // The header has the chevrons of the other sections and the number of sidecars.
    assert!(
        html.contains("group-open:hidden") && html.contains("hidden group-open:inline"),
        "{html}"
    );
    assert!(html.contains(">Sidecars<"), "{html}");
    assert!(html.contains("normal-case\">1</span>"), "{html}");
}

#[tokio::test]
async fn a_waiting_sidecar_shows_its_reason_and_no_restarts() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    let waiting = SidecarState::Waiting("CrashLoopBackOff".into());
    app.provider
        .set_sidecar_log(run, "postgres", waiting, 0, &[]);

    let html = get(&app, SECTION).await;

    assert!(html.contains("CrashLoopBackOff · no restarts"), "{html}");
}

#[tokio::test]
async fn sidecars_the_provider_cannot_read_are_said_to_be_unreadable() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "running").await;
    app.provider.break_sidecar_log(run, "postgres");

    let html = get(&app, SECTION).await;

    assert!(
        html.contains("The sidecars can't be read right now.")
            || html.contains("The sidecars can&#39;t be read right now."),
        "{html}"
    );
    assert!(!html.contains(">Log<"), "{html}");
    // The note stays inside the closed disclosure, whose header carries no count without rows.
    assert!(html.starts_with("<details"), "{html}");
    assert!(!html.contains("<details open"), "{html}");
    assert_hides_in_the_collapsed_strip(root_tag(&html));
    assert!(!html.contains("normal-case"), "{html}");
}

#[tokio::test]
async fn after_the_pod_is_gone_the_section_says_so_and_offers_no_log() {
    let app = TestApp::new().await;
    run_with_postgres(&app, "succeeded").await;

    let html = get(&app, SECTION).await;

    assert!(html.contains(">Sidecars<"), "{html}");
    assert!(html.contains("Logs are gone with the sandbox."), "{html}");
    assert!(!html.contains(">Log<"), "{html}");
    assert!(html.starts_with("<details"), "{html}");
    assert!(!html.contains("<details open"), "{html}");
    assert_hides_in_the_collapsed_strip(root_tag(&html));
    assert!(!html.contains("normal-case"), "{html}");
}

#[tokio::test]
async fn a_run_still_waiting_for_its_pod_shows_nothing_and_asks_again() {
    let app = TestApp::new().await;
    run_with_postgres(&app, "provisioning").await;

    let html = get(&app, SECTION).await;

    assert!(!html.contains("Sidecars"), "{html}");
    assert!(html.contains("hx-trigger=\"load delay:10s\""), "{html}");
    // The placeholder that asks again hides in the collapsed strip like the first one.
    assert_hides_in_the_collapsed_strip(root_tag(&html));
    assert!(root_tag(&html).contains("max-md:hidden"), "{html}");
}

#[tokio::test]
async fn a_task_without_sidecars_has_an_empty_section() {
    let app = TestApp::new().await;
    let seeded = seed(&app.pool).await;
    let task = new_task(&app.pool, &seeded, "No sidecars").await;
    insert_run(&app.pool, task.id, 1, "running").await;

    let html = get(&app, SECTION).await;

    assert!(!html.contains("Sidecars"), "{html}");
    assert!(!html.contains("hx-trigger"), "{html}");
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

    for part in [
        "Log of sidecar postgres",
        "DF-1 run 3 · running · 2 restarts · last 500 lines",
        ">1</span>",
        "database system is ready",
        ">Refresh<",
    ] {
        assert!(first.contains(part), "{part}: {first}");
    }
    assert!(
        first.contains(&format!("hx-get=\"{}\"", log_uri(run))),
        "{first}"
    );
    // Refresh is in the header of the dialog, next to Close.
    let refresh = first.find(">Refresh<").unwrap();
    let close = first.find("aria-label=\"Close\"").unwrap();
    assert!(refresh < close, "{first}");
    set(&["database system is ready", "checkpoint starting"]);
    let refreshed = get(&app, &log_uri(run)).await;
    assert!(refreshed.contains(">2</span>"), "{refreshed}");
    assert!(refreshed.contains("checkpoint starting"), "{refreshed}");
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

    assert!(html.contains("green line"), "{html}");
    assert!(!html.contains('\u{1b}'), "{html}");
    assert!(html.contains("crlf line"), "{html}");
    assert!(html.contains("· 1 restart ·"), "{html}");
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
    assert!(!html.contains("<script>alert"), "{html}");
}

#[tokio::test]
async fn the_log_modal_of_a_gone_pod_says_so() {
    let app = TestApp::new().await;
    let run = run_with_postgres(&app, "succeeded").await;

    let html = get(&app, &log_uri(run)).await;

    assert!(html.contains("Logs are gone with the sandbox."), "{html}");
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
