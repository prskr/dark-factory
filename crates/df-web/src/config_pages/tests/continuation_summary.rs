//! Tests of the project's continuation summary strategy in the group "Agent runs" of the General
//! tab (`configuration-management`, "Continuation summary strategy of a project" and
//! "Continuation summary field in the project form").

use axum::http::StatusCode;

use super::{REPO, audit, project_form};
use crate::testkit::{TestApp, form, open_tab, seed, seed_provider, text};

const HINT: &str = "Used when a new run cannot resume the agent's session. Mechanical: built from the transcript, no model call. Minion: the factory minion rewrites it after each run and receives the transcript.";
const NEEDS_MODEL: &str = "Minion needs a factory minion model under Model providers.";
const NOTICE_TITLE: &str = "Minion off";
const NOTICE_BODY: &str =
    "The mechanical summary is used until a factory minion model is set under Model providers.";

/// The edit form of project `DF` from the seed with the given extra fields.
fn edit_body(extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("key", "DF"),
        ("name", "Dark Factory"),
        ("repo_url", REPO),
        ("issue_tracker_url", ""),
        ("image", "img:latest"),
        ("base_branch", "main"),
        ("adapter_command", ""),
        ("forge_credential_id", ""),
        ("webhook_wake", "members"),
    ];
    pairs.extend_from_slice(extra);
    form(&pairs)
}

async fn stored(app: &TestApp) -> String {
    sqlx::query_scalar("SELECT continuation_summary FROM projects WHERE key = 'DF'")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

async fn minion_on(app: &TestApp) {
    seed_provider(&app.pool).await;
    sqlx::query("UPDATE minion_settings SET provider_id = (SELECT id FROM model_providers LIMIT 1), model_id = 'claude-sonnet-5-5'")
        .execute(&app.pool)
        .await
        .unwrap();
}

async fn store_minion_strategy(app: &TestApp) {
    sqlx::query("UPDATE projects SET continuation_summary = 'minion' WHERE key = 'DF'")
        .execute(&app.pool)
        .await
        .unwrap();
}

/// The `select` of the field, from its opening tag to its closing tag.
fn select(html: &str) -> &str {
    let select = &html[html.find("id=\"continuation_summary\"").unwrap()..];
    &select[..select.find("</select>").unwrap()]
}

/// The whole field: label, select, hint and notice (the group holds nothing else).
fn field(html: &str) -> &str {
    let start = html.find(">Continuation summary</label>").unwrap();
    let field = &html[start..];
    &field[..field.find("</section>").unwrap()]
}

async fn settings_page(app: &TestApp) -> String {
    text(app.get("/projects/DF", &app.login().await).await).await
}

// Scenario "New project".
#[tokio::test]
async fn a_new_project_without_the_setting_uses_the_mechanical_summary() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let new = text(app.get_htmx("/projects/new", &cookie).await).await;

    let response = app
        .post("/projects", &project_form("DF", REPO), &cookie)
        .await;

    assert!(
        select(&new)
            .contains("<option value=\"mechanical\" selected>Mechanical (default)</option>"),
        "{new}"
    );
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(stored(&app).await, "mechanical");
}

// Scenario "Field in the new-project form".
#[tokio::test]
async fn the_new_project_form_shows_the_group_agent_runs() {
    let app = TestApp::new().await;

    let new = text(app.get_htmx("/projects/new", &app.login().await).await).await;

    assert!(new.contains(">Agent runs</h3>"), "{new}");
    assert!(new.contains(HINT), "{new}");
}

// Scenario "Field on the settings page".
#[tokio::test]
async fn agent_runs_is_followed_by_the_task_retention_group_after_forge_events() {
    let app = TestApp::new().await;
    seed(&app.pool).await;
    minion_on(&app).await;

    let html = settings_page(&app).await;

    let general = &html[html.find("id=\"panel-general\"").unwrap()..];
    let general = &general[..general.find("id=\"panel-security\"").unwrap()];
    let forge = general.find(">Forge events</h3>").unwrap();
    let agent = general.find(">Agent runs</h3>").unwrap();
    let retention = general.find(">Task retention</h3>").unwrap();
    assert!(forge < agent && agent < retention, "{general}");
    assert!(
        !general[retention..].contains("<section"),
        "last group: {general}"
    );
    assert!(html.contains(">Continuation summary</label>"), "{html}");
    assert!(
        select(&html)
            .contains("<option value=\"mechanical\" selected>Mechanical (default)</option>")
            && select(&html).contains("<option value=\"minion\">Minion</option>"),
        "{html}"
    );
    assert!(html.contains(HINT), "{html}");
}

// Scenario "Opting in".
#[tokio::test]
async fn opting_in_is_stored_and_audited_with_the_old_and_new_value() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;
    minion_on(&app).await;

    let response = app
        .post(
            "/projects/DF",
            &edit_body(&[("continuation_summary", "minion")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(stored(&app).await, "minion");
    let updated = audit(&app, "project.update").await;
    assert_eq!(updated[0]["before"]["continuation_summary"], "mechanical");
    assert_eq!(updated[0]["after"]["continuation_summary"], "minion");
}

// Scenario "Minion not configured".
#[tokio::test]
async fn without_a_minion_model_the_minion_option_is_disabled_and_the_hint_says_why() {
    let app = TestApp::new().await;
    seed(&app.pool).await;

    let html = settings_page(&app).await;

    assert!(
        select(&html).contains(
            "<option value=\"minion\" disabled>Minion — needs a factory minion model</option>"
        ),
        "{html}"
    );
    assert!(
        field(&html).contains(&format!("{HINT} {NEEDS_MODEL}")),
        "{html}"
    );
    assert!(!html.contains(NOTICE_TITLE), "{html}");
}

// Scenario "Minion off".
#[tokio::test]
async fn a_stored_minion_strategy_without_a_model_keeps_the_option_and_shows_the_notice() {
    let app = TestApp::new().await;
    seed(&app.pool).await;
    store_minion_strategy(&app).await;

    let html = settings_page(&app).await;

    assert!(
        select(&html).contains("<option value=\"minion\" selected>Minion</option>"),
        "{html}"
    );
    assert!(!select(&html).contains(" disabled>"), "{html}");
    assert!(!html.contains(NEEDS_MODEL), "{html}");
    let field = field(&html);
    assert!(
        field.contains(NOTICE_TITLE) && field.contains(NOTICE_BODY),
        "{field}"
    );
    assert!(
        field.find(HINT).unwrap() < field.find(NOTICE_TITLE).unwrap(),
        "the notice sits below the hint: {field}"
    );
}

// Scenario "Minion off", last THEN.
#[tokio::test]
async fn saving_the_form_with_the_minion_strategy_unchanged_keeps_it_while_the_minion_is_off() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;
    store_minion_strategy(&app).await;

    let response = app
        .post(
            "/projects/DF",
            &edit_body(&[("continuation_summary", "minion")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(stored(&app).await, "minion");
}

// Scenario "Minion on".
#[tokio::test]
async fn with_a_minion_model_both_options_are_enabled_and_no_notice_shows() {
    let app = TestApp::new().await;
    seed(&app.pool).await;
    minion_on(&app).await;
    store_minion_strategy(&app).await;

    let html = settings_page(&app).await;

    assert!(
        select(&html).contains("<option value=\"mechanical\">Mechanical (default)</option>")
            && select(&html).contains("<option value=\"minion\" selected>Minion</option>"),
        "{html}"
    );
    assert!(!html.contains(NOTICE_TITLE), "{html}");
    assert!(!html.contains(NEEDS_MODEL), "{html}");
}

#[tokio::test]
async fn an_unknown_strategy_is_rejected_on_the_general_tab() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;

    let response = app
        .post(
            "/projects/DF",
            &edit_body(&[("continuation_summary", "model")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(open_tab(&text(response).await), "general");
    assert_eq!(stored(&app).await, "mechanical");
}

#[tokio::test]
async fn a_form_without_the_field_keeps_the_stored_strategy() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;
    store_minion_strategy(&app).await;

    app.post("/projects/DF", &edit_body(&[]), &cookie).await;

    assert_eq!(stored(&app).await, "minion");
}
