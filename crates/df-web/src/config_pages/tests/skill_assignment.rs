//! Tests of the "Skills" tab of the persona page and of the project settings page
//! (`configuration-management`, "Persona skills" and "Project skills").

use axum::http::StatusCode;
use df_core::skill::BASICS_SKILL;
use uuid::Uuid;

use super::{audit, project_form};
use crate::testkit::{Seed, TestApp, form, open_tab, seed, tab_labels, text};

/// A skill `name`; returns its id.
async fn skill(app: &TestApp, cookie: &str, name: &str) -> Uuid {
    let body = form(&[
        ("name", name),
        ("description", &format!("Description of {name}.")),
    ]);
    app.post("/skills", &body, cookie).await;
    sqlx::query_scalar("SELECT id FROM skills WHERE name = $1")
        .bind(name)
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

fn persona_body(seed: &Seed, extra: &[(&str, &str)]) -> String {
    let provider = seed.provider.to_string();
    let mut pairs = vec![
        ("display_name", "Linus"),
        ("handle", "linus"),
        ("commit_email", "linus@example.org"),
        ("system_prompt", "Be Linus."),
        ("harness", "claude-code"),
        ("model_provider_id", provider.as_str()),
        ("model", "claude-sonnet-5-5"),
        ("tab", "skills"),
    ];
    pairs.extend_from_slice(extra);
    form(&pairs)
}

async fn persona_skills(app: &TestApp) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT s.name FROM persona_skills ps JOIN skills s ON s.id = ps.skill_id ORDER BY s.name",
    )
    .fetch_all(&app.pool)
    .await
    .unwrap()
}

async fn project_skills(app: &TestApp) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT s.name FROM project_skills ps JOIN skills s ON s.id = ps.skill_id ORDER BY s.name",
    )
    .fetch_all(&app.pool)
    .await
    .unwrap()
}

fn checked(html: &str, id: Uuid) -> bool {
    let at = html
        .find(&format!("name=\"skill_{id}\""))
        .unwrap_or_else(|| panic!("no checkbox for {id}: {html}"));
    let tag = &html[html[..at].rfind('<').unwrap()..at + html[at..].find('>').unwrap()];
    tag.contains(" checked")
}

#[tokio::test]
async fn the_persona_page_has_a_skills_tab_after_commits_that_the_url_opens() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;

    let html = text(
        app.get(&format!("/personas/{}?tab=skills", seed.persona), &cookie)
            .await,
    )
    .await;

    assert_eq!(
        tab_labels(&html),
        ["General", "System prompt", "Commits", "Skills"]
    );
    assert_eq!(open_tab(&html), "skills");
}

#[tokio::test]
async fn the_persona_tab_shows_the_intro_the_basics_checked_and_disabled_and_the_skills() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let notes = skill(&app, &cookie, "release-notes").await;

    let html = text(
        app.get(&format!("/personas/{}?tab=skills", seed.persona), &cookie)
            .await,
    )
    .await;

    assert!(html.contains("Every run of this persona gets the checked skills, together with the skills of the task&#39;s project.") || html.contains("Every run of this persona gets the checked skills, together with the skills of the task's project."), "{html}");
    let basics = &html[html.find(BASICS_SKILL).unwrap()..];
    let basics = &basics[..basics.find("</li>").unwrap()];
    assert!(basics.contains("every run"), "{basics}");
    let input = &html[..html.find(BASICS_SKILL).unwrap()];
    let input = &input[input.rfind("<input").unwrap()..];
    assert!(
        input.contains(" checked") && input.contains(" disabled"),
        "{input}"
    );
    assert!(!checked(&html, notes), "not assigned yet");
    assert!(html.contains("Description of release-notes."));
}

#[tokio::test]
async fn saving_the_persona_with_a_checked_skill_assigns_it_and_audits_the_skill_list() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let notes = skill(&app, &cookie, "release-notes").await;
    let checked_notes = format!("skill_{notes}");

    let response = app
        .post(
            &format!("/personas/{}", seed.persona),
            &persona_body(
                &seed,
                &[("skills_tab", "1"), (checked_notes.as_str(), "on")],
            ),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(
        checked(&html, notes),
        "the form shows it checked after the save"
    );
    assert_eq!(persona_skills(&app).await, ["release-notes"]);
    let updates = audit(&app, "persona.update").await;
    let last = updates.last().unwrap();
    assert_eq!(
        last["after"]["skills"],
        serde_json::json!(["release-notes"])
    );
    assert_eq!(last["before"]["skills"], serde_json::json!([]));
}

#[tokio::test]
async fn unchecking_a_skill_removes_it_from_the_persona() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let notes = skill(&app, &cookie, "release-notes").await;
    let checked_notes = format!("skill_{notes}");
    let uri = format!("/personas/{}", seed.persona);
    app.post(
        &uri,
        &persona_body(
            &seed,
            &[("skills_tab", "1"), (checked_notes.as_str(), "on")],
        ),
        &cookie,
    )
    .await;

    app.post(&uri, &persona_body(&seed, &[("skills_tab", "1")]), &cookie)
        .await;

    assert!(persona_skills(&app).await.is_empty());
}

#[tokio::test]
async fn a_persona_save_without_the_skills_tab_keeps_the_assignment() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let notes = skill(&app, &cookie, "release-notes").await;
    let checked_notes = format!("skill_{notes}");
    let uri = format!("/personas/{}", seed.persona);
    app.post(
        &uri,
        &persona_body(
            &seed,
            &[("skills_tab", "1"), (checked_notes.as_str(), "on")],
        ),
        &cookie,
    )
    .await;

    app.post(&uri, &persona_body(&seed, &[]), &cookie).await;

    assert_eq!(persona_persona_count(&app).await, 1);
    assert_eq!(persona_skills(&app).await, ["release-notes"]);
}

async fn persona_persona_count(app: &TestApp) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM persona_skills")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_project_page_has_a_skills_tab_last_listing_instance_skills_only() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    seed(&app.pool).await;
    let notes = skill(&app, &cookie, "release-notes").await;

    let html = text(app.get("/projects/DF?tab=skills", &cookie).await).await;

    assert_eq!(tab_labels(&html).iter().rev().nth(1), Some(&"Skills"));
    assert_eq!(open_tab(&html), "skills");
    assert!(html.contains("Every run of a task in this project gets the checked skills, whatever its persona. Built-in skills reach every run."));
    assert!(html.contains("release-notes") && html.contains("Description of release-notes."));
    assert!(!checked(&html, notes));
    let skills = &html[html.find("id=\"panel-skills\"").unwrap()..];
    assert!(
        !skills.contains(&format!("aria-label=\"{BASICS_SKILL}\"")),
        "built-ins are not listed"
    );
}

#[tokio::test]
async fn saving_the_project_with_a_checked_skill_assigns_it_and_a_save_without_the_tab_keeps_it() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    seed(&app.pool).await;
    let deploy = skill(&app, &cookie, "deploy-checks").await;
    let repo = "https://git.example.org/peter/dark-factory.git";
    let with_skill = format!(
        "{}&tab=skills&skills_tab=1&skill_{deploy}=on",
        project_form("DF", repo)
    );

    let response = app.post("/projects/DF", &with_skill, &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(checked(&text(response).await, deploy));
    assert_eq!(project_skills(&app).await, ["deploy-checks"]);
    let updates = audit(&app, "project.update").await;
    assert_eq!(
        updates.last().unwrap()["after"]["skills"],
        serde_json::json!(["deploy-checks"])
    );

    app.post("/projects/DF", &project_form("DF", repo), &cookie)
        .await;
    assert_eq!(project_skills(&app).await, ["deploy-checks"]);

    app.post(
        "/projects/DF",
        &format!("{}&skills_tab=1", project_form("DF", repo)),
        &cookie,
    )
    .await;
    assert!(project_skills(&app).await.is_empty());
}

#[tokio::test]
async fn one_persona_save_with_a_field_and_a_skill_change_writes_one_audit_entry_with_both() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let notes = skill(&app, &cookie, "release-notes").await;
    let checked_notes = format!("skill_{notes}");
    let before = audit(&app, "persona.update").await.len();
    let body = persona_body(
        &seed,
        &[("skills_tab", "1"), (checked_notes.as_str(), "on")],
    )
    .replace("Be+Linus.", "Be+Linus+more.");

    app.post(&format!("/personas/{}", seed.persona), &body, &cookie)
        .await;

    let updates = audit(&app, "persona.update").await;
    assert_eq!(updates.len(), before + 1, "{updates:?}");
    let entry = updates.last().unwrap();
    assert_eq!(entry["after"]["system_prompt"], "Be Linus more.");
    assert_eq!(entry["before"]["skills"], serde_json::json!([]));
    assert_eq!(
        entry["after"]["skills"],
        serde_json::json!(["release-notes"])
    );
}

#[tokio::test]
async fn one_project_save_with_a_field_and_a_skill_change_writes_one_audit_entry_with_both() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    seed(&app.pool).await;
    let deploy = skill(&app, &cookie, "deploy-checks").await;
    let repo = "https://git.example.org/peter/dark-factory.git";
    let before = audit(&app, "project.update").await.len();
    let body = format!(
        "{}&tab=skills&skills_tab=1&skill_{deploy}=on",
        project_form("DF", repo).replace("Dark+Factory", "Dark+Factory+2")
    );

    app.post("/projects/DF", &body, &cookie).await;

    let updates = audit(&app, "project.update").await;
    assert_eq!(updates.len(), before + 1, "{updates:?}");
    let entry = updates.last().unwrap();
    assert_eq!(entry["after"]["name"], "Dark Factory 2");
    assert_eq!(entry["before"]["skills"], serde_json::json!([]));
    assert_eq!(
        entry["after"]["skills"],
        serde_json::json!(["deploy-checks"])
    );
}
