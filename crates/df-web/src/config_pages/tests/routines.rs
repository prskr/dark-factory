//! Tests of the routines page: list, filter, form, toggle, Run now, delete and the live preview.

use axum::http::StatusCode;

use super::{assert_saved, audit};
use crate::testkit::{Seed, TestApp, form, header_str, tag_around, text};

/// The seeded project and persona: created by the first call, found by the later ones.
async fn seed(pool: &df_db::PgPool) -> Seed {
    let one = |sql: &'static str| async move {
        sqlx::query_scalar::<_, uuid::Uuid>(sql)
            .fetch_optional(pool)
            .await
            .unwrap()
    };
    match (
        one("SELECT id FROM projects LIMIT 1").await,
        one("SELECT id FROM personas LIMIT 1").await,
        one("SELECT id FROM model_providers LIMIT 1").await,
    ) {
        (Some(project), Some(persona), Some(provider)) => Seed {
            project,
            persona,
            provider,
        },
        _ => crate::testkit::seed(pool).await,
    }
}

/// A valid routine form for the seeded project and persona.
fn routine_form(seed: &Seed, name: &str) -> String {
    form(&[
        ("project_id", &seed.project.to_string()),
        ("persona_id", &seed.persona.to_string()),
        ("name", name),
        ("prompt", "Check the dependencies."),
        ("schedule", "0 2 * * *"),
        ("timezone", "Europe/Berlin"),
        ("enabled", "on"),
    ])
}

async fn create(app: &TestApp, cookie: &str, name: &str) -> uuid::Uuid {
    let seed = seed(&app.pool).await;
    let response = app
        .post("/routines", &routine_form(&seed, name), cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    sqlx::query_scalar("SELECT id FROM routines WHERE name = $1")
        .bind(name)
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

// Scenario "Empty list".
#[tokio::test]
async fn the_list_without_routines_explains_and_offers_to_create_one() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get("/routines", &cookie).await).await;

    assert!(html.contains("No routines yet"), "{html}");
    assert!(
        html.contains("A routine creates a task in its project on a schedule"),
        "{html}"
    );
    assert!(html.contains("hx-get=\"/routines/new\""), "{html}");
    assert!(
        html.contains(
            "Routines create a task on a cron schedule. A firing is skipped while the routine's last task is still open."
        ),
        "{html}"
    );
}

#[tokio::test]
async fn the_new_routine_form_has_project_persona_name_prompt_schedule_timezone_and_enabled() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;

    let html = text(app.get_htmx("/routines/new", &cookie).await).await;

    for needle in [
        "New routine",
        "Create routine",
        "name=\"project_id\"",
        "name=\"persona_id\"",
        "name=\"name\"",
        "name=\"prompt\"",
        "name=\"schedule\"",
        "placeholder=\"0 2 * * *\"",
        "name=\"timezone\"",
        "list=\"timezones\"",
        "<option value=\"Europe/Berlin\">",
        "name=\"enabled\"",
        "The description of every task this routine creates.",
        "Five fields: minute, hour, day of month, month, day of week.",
        "IANA time zone, for example UTC or America/New_York.",
        "A disabled routine doesn't fire on its schedule. Run now still works.",
        "hx-get=\"/routines/preview\"",
        "hx-trigger=\"keyup changed delay:300ms, input changed delay:300ms, change\"",
        "hx-include=\"[name=schedule],[name=timezone]\"",
    ] {
        assert!(html.contains(needle), "{needle}: {html}");
    }
    for input in ["id=\"schedule\"", "id=\"timezone\""] {
        let tag = tag_around(&html, input);
        assert!(
            tag.contains("hx-sync=\"#schedule:replace\""),
            "both previews share one queue: {tag}"
        );
    }
    assert!(html.contains("value=\"UTC\""), "UTC is the default: {html}");
    let enabled = tag_around(&html, "id=\"enabled\"");
    assert!(
        enabled.contains("type=\"checkbox\"") && !enabled.contains("role=\"switch\""),
        "the form's Enabled is a plain checkbox: {enabled}"
    );
}

#[tokio::test]
async fn a_plain_browser_request_for_a_form_goes_to_the_list() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let response = app.get("/routines/new", &cookie).await;

    assert_eq!(header_str(&response, "location"), "/routines");
}

// Scenario "Create a routine".
#[tokio::test]
async fn creating_a_routine_closes_the_modal_lists_it_and_audits_it() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;

    let response = app
        .post("/routines", &routine_form(&seed, "Nightly deps"), &cookie)
        .await;

    assert_saved(&response);
    let html = text(response).await;
    for needle in [
        "Nightly deps",
        "Linus",
        "0 2 * * *",
        "Europe/Berlin",
        "role=\"switch\"",
        "Never",
    ] {
        assert!(html.contains(needle), "{needle}: {html}");
    }
    let entries = audit(&app, "routine.create").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["after"]["name"], "Nightly deps");
}

// Scenario "Invalid schedule is rejected".
#[tokio::test]
async fn an_invalid_schedule_is_an_error_at_the_field_and_keeps_the_entered_values() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let body = routine_form(&seed, "Nightly deps").replace("0+2+*+*+*", "every+night");

    let response = app.post("/routines", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("Not a cron expression. Use five fields: minute, hour, day of month, month, day of week."),
        "{html}"
    );
    assert!(
        html.contains("aria-describedby=\"schedule-hint schedule-error\""),
        "{html}"
    );
    assert!(html.contains("every night"), "{html}");
    assert!(html.contains("Nightly deps"), "{html}");
    assert!(html.contains("Check the dependencies."), "{html}");
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM routines")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn an_unknown_timezone_is_an_error_at_the_timezone_field() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let body = routine_form(&seed, "Nightly deps").replace("Europe%2FBerlin", "Mars%2FOlympus");

    let response = app.post("/routines", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    let error = &html[html.find("id=\"timezone-error\"").expect(&html)..];
    assert!(error.contains("Unknown timezone."), "{html}");
    assert!(
        html.contains("aria-describedby=\"timezone-hint timezone-error\""),
        "{html}"
    );
}

#[tokio::test]
async fn a_missing_name_and_prompt_are_errors_at_their_fields() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let body = form(&[
        ("project_id", &seed.project.to_string()),
        ("persona_id", &seed.persona.to_string()),
        ("schedule", "0 2 * * *"),
        ("timezone", "UTC"),
    ]);

    let html = text(app.post("/routines", &body, &cookie).await).await;

    assert!(html.contains("id=\"name-error\""), "{html}");
    assert!(html.contains("id=\"prompt-error\""), "{html}");
    assert!(
        html.contains("aria-describedby=\"prompt-hint prompt-error\""),
        "{html}"
    );
}

// Scenario "Duplicate name in a project is rejected".
#[tokio::test]
async fn a_duplicate_name_in_the_project_is_an_error_at_the_name_field() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    create(&app, &cookie, "Nightly deps").await;

    let response = app
        .post("/routines", &routine_form(&seed, "Nightly deps"), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    let error = &html[html.find("id=\"name-error\"").expect(&html)..];
    assert!(
        error.contains("a routine with this name exists in the project"),
        "{html}"
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM routines")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stored, 1);
}

// Scenario "Disabled routine in the list".
#[tokio::test]
async fn a_disabled_routine_that_never_fired_shows_no_next_firing_never_and_no_outcome() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let body = routine_form(&seed, "Nightly deps").replace("&enabled=on", "");
    app.post("/routines", &body, &cookie).await;

    let html = text(app.get("/routines", &cookie).await).await;

    // Desktop table: next firing, last firing and last outcome cells.
    let cell = |inner: &str| format!("<td class=\"whitespace-nowrap px-3 py-3.5\">{inner}</td>");
    let dash = "<span class=\"text-faint\">—</span>";
    let never = "<span class=\"text-faint\">Never</span>";
    assert!(
        html.contains(&format!("{}{}{}", cell(dash), cell(never), cell(dash))),
        "{html}"
    );
    // Phone card.
    assert!(
        html.contains(
            "<dt class=\"text-faint\">Next</dt><dd><span class=\"text-faint\">—</span></dd>"
        ),
        "{html}"
    );
    assert!(
        html.contains("<dt class=\"text-faint\">Last</dt><dd><span class=\"text-faint\">Never</span> <span class=\"text-faint\">—</span></dd>"),
        "{html}"
    );
}

#[tokio::test]
async fn on_a_phone_the_header_button_hides_and_the_floating_button_opens_the_routine_form() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "Nightly deps").await;

    let html = text(app.get("/routines", &cookie).await).await;

    let header = &html[html
        .find("<div class=\"hidden md:block\"><button")
        .expect(&html)..];
    assert!(
        header[..header.find("</div>").unwrap()].contains("New routine"),
        "{html}"
    );
    let floating = tag_around(&html, "fixed bottom-20");
    assert!(
        floating.contains("aria-label=\"New routine\"")
            && floating.contains("hx-get=\"/routines/new\""),
        "{floating}"
    );
}

#[tokio::test]
async fn on_a_filtered_list_the_floating_button_opens_the_form_for_that_project() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "Nightly deps").await;

    let html = text(app.get("/routines?project=DF", &cookie).await).await;

    let floating = tag_around(&html, "fixed bottom-20");
    assert!(
        floating.contains("hx-get=\"/routines/new?project=DF\""),
        "{floating}"
    );
    assert!(
        html.contains("aria-label=\"New task\""),
        "the rail still creates tasks: {html}"
    );
}

#[tokio::test]
async fn the_list_shows_the_filtered_project_only_and_the_filter_select() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "Nightly deps").await;
    let other = form(&[
        ("key", "WB"),
        ("name", "Other"),
        ("repo_url", "https://git.example.org/peter/other.git"),
        ("image", "img"),
        ("base_branch", "main"),
        ("webhook_wake", "members"),
    ]);
    app.post("/projects", &other, &cookie).await;

    let all = text(app.get("/routines", &cookie).await).await;
    let df = text(app.get("/routines?project=DF", &cookie).await).await;
    let other = text(app.get("/routines?project=WB", &cookie).await).await;

    assert!(all.contains("All projects"), "{all}");
    assert!(df.contains("Nightly deps"), "{df}");
    assert!(!other.contains("Nightly deps"), "{other}");
    assert!(other.contains("No routines yet"), "{other}");
}

#[tokio::test]
async fn the_edit_form_shows_the_project_read_only_and_saving_updates_the_routine() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = create(&app, &cookie, "Nightly deps").await;

    let html = text(app.get_htmx(&format!("/routines/{id}/edit"), &cookie).await).await;

    assert!(html.contains("Edit routine"), "{html}");
    assert!(html.contains(">Save<"), "{html}");
    assert!(!html.contains("name=\"project_id\""), "{html}");
    assert!(html.contains("value=\"Nightly deps\""), "{html}");

    let seed = seed(&app.pool).await;
    let body = routine_form(&seed, "Weekly deps").replace("0+2+*+*+*", "0+3+*+*+1");
    let response = app.post(&format!("/routines/{id}"), &body, &cookie).await;

    assert_saved(&response);
    let html = text(response).await;
    assert!(
        html.contains("Weekly deps") && html.contains("0 3 * * 1"),
        "{html}"
    );
    assert!(!html.contains("Nightly deps"), "{html}");
    assert_eq!(audit(&app, "routine.update").await.len(), 1);
}

#[tokio::test]
async fn an_unknown_routine_is_not_found() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = uuid::Uuid::now_v7();

    let edit = app.get_htmx(&format!("/routines/{id}/edit"), &cookie).await;
    let run = app.post(&format!("/routines/{id}/run"), "", &cookie).await;

    assert_eq!(edit.status(), StatusCode::NOT_FOUND);
    assert_eq!(run.status(), StatusCode::NOT_FOUND);
}

// Scenario "Disable a routine".
#[tokio::test]
async fn the_switch_disables_a_routine_and_enabling_it_again_computes_the_next_firing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = create(&app, &cookie, "Nightly deps").await;
    let next = || async {
        sqlx::query_scalar::<_, Option<jiff_sqlx::Timestamp>>(
            "SELECT next_fire_at FROM routines WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap()
    };
    assert!(next().await.is_some());

    let off = app
        .post(&format!("/routines/{id}/enabled"), "", &cookie)
        .await;

    assert_eq!(off.status(), StatusCode::OK);
    let html = text(off).await;
    assert!(
        !tag_around(&html, "role=\"switch\"").contains("checked"),
        "{html}"
    );
    assert!(next().await.is_none());

    let on = app
        .post(&format!("/routines/{id}/enabled"), "enabled=on", &cookie)
        .await;
    assert!(tag_around(&text(on).await, "role=\"switch\"").contains("checked"));
    assert!(next().await.is_some());
    assert_eq!(audit(&app, "routine.update").await.len(), 2);
}

// Scenario "Run now".
#[tokio::test]
async fn run_now_creates_a_task_and_shows_its_key_in_the_list_and_a_toast() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = create(&app, &cookie, "Nightly deps").await;

    let response = app.post(&format!("/routines/{id}/run"), "", &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(
        html.contains("<hx-partial hx-target=\"#toasts\" hx-swap=\"innerHTML\">"),
        "{html}"
    );
    assert!(html.contains("Created DF-1"), "{html}");
    assert!(
        html.contains("<span class=\"text-muted\">created </span><a href=\"/tasks/DF-1\""),
        "{html}"
    );
    assert_eq!(audit(&app, "routine.run_now").await.len(), 1);
}

#[tokio::test]
async fn run_now_while_the_last_task_is_open_reports_a_skip() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = create(&app, &cookie, "Nightly deps").await;
    app.post(&format!("/routines/{id}/run"), "", &cookie).await;

    let html = text(app.post(&format!("/routines/{id}/run"), "", &cookie).await).await;

    assert!(html.contains("Skipped: DF-1 is still open"), "{html}");
    assert!(
        html.contains("<span class=\"text-muted\">skipped: </span><a href=\"/tasks/DF-1\""),
        "{html}"
    );
    assert!(
        html.contains("</a><span class=\"text-muted\"> still open</span>"),
        "{html}"
    );
}

#[tokio::test]
async fn deleting_a_routine_removes_it_from_the_list_and_audits_it() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = create(&app, &cookie, "Nightly deps").await;

    let page = text(app.get("/routines", &cookie).await).await;
    assert!(page.contains("Delete Nightly deps?"), "{page}");
    assert!(page.contains("Keep routine"), "{page}");
    assert!(
        page.contains("Tasks it already created stay and keep"),
        "{page}"
    );

    let response = app
        .post(&format!("/routines/{id}/delete"), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("No routines yet"), "{html}");
    assert_eq!(audit(&app, "routine.delete").await.len(), 1);
}

#[tokio::test]
async fn the_list_has_the_columns_of_the_design_and_cards_for_a_phone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    create(&app, &cookie, "Nightly deps").await;

    let html = text(app.get("/routines", &cookie).await).await;

    for column in [
        ">Routine<",
        ">Project<",
        ">Schedule<",
        ">Enabled<",
        ">Next firing<",
        ">Last firing<",
        ">Last outcome<",
    ] {
        assert!(html.contains(column), "{column}: {html}");
    }
    assert!(html.contains("<ul class=\"divide-y divide-border rounded-xl border border-border bg-panel md:hidden\""), "{html}");
}

// Scenario "Live preview of the next firing".
#[tokio::test]
async fn the_preview_shows_the_next_firing_in_the_timezone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    // A fixed day away from a DST change.
    let at: jiff::Timestamp = "2026-11-03T10:00:00Z".parse().unwrap();
    app.clock.freeze();
    app.clock
        .advance(at.as_second() - crate::auth::Clock::now_unix(&*app.clock));

    let html = text(
        app.get_htmx(
            "/routines/preview?schedule=0%202%20*%20*%20*&timezone=Europe%2FBerlin",
            &cookie,
        )
        .await,
    )
    .await;

    assert!(
        html.contains("Wed, Nov 4, 2026, 02:00 (Europe/Berlin)"),
        "{html}"
    );
}

#[tokio::test]
async fn the_preview_shows_a_dash_and_the_error_while_the_schedule_is_invalid() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(
        app.get_htmx("/routines/preview?schedule=nope&timezone=UTC", &cookie)
            .await,
    )
    .await;

    assert!(html.contains("—"), "{html}");
    assert!(html.contains("Not a cron expression."), "{html}");
}

#[tokio::test]
async fn the_preview_reports_an_unknown_timezone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(
        app.get_htmx(
            "/routines/preview?schedule=0%202%20*%20*%20*&timezone=Mars",
            &cookie,
        )
        .await,
    )
    .await;

    assert!(html.contains("Unknown timezone."), "{html}");
}
