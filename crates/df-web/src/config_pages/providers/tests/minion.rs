//! Tests of the "Factory minion" section of the model providers list.

use axum::http::StatusCode;

use super::{credential, provider_form, stored};
use crate::testkit::{TestApp, form, text};

const EXPLANATION: &str = "Writes task titles and fills empty persona descriptions with one short model call. Calls go through the gateway and count as usage. A small, fast model is enough.";

/// A provider "Anthropic work" with the model `claude-haiku-5-5`; returns its ID.
async fn provider_with_model(app: &TestApp, cookie: &str) -> String {
    let credential = credential(app, "anthropic-key").await;
    let body = provider_form(
        &credential,
        &[
            ("model_id_0", "claude-haiku-5-5"),
            ("model_api_0", "anthropic-messages"),
        ],
    );
    assert_eq!(
        app.post("/model-providers", &body, cookie).await.status(),
        StatusCode::OK
    );
    stored(app, "Anthropic work").await.to_string()
}

/// The model of the minion, `None` while it is off.
async fn model(app: &TestApp) -> Option<String> {
    sqlx::query_scalar("SELECT model_id FROM minion_settings")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

async fn effort(app: &TestApp) -> Option<String> {
    sqlx::query_scalar("SELECT reasoning_effort FROM minion_settings")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_section_with_the_minion_off_shows_the_explanation_and_the_select_set_to_off() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    provider_with_model(&app, &cookie).await;

    let html = text(app.get("/model-providers", &cookie).await).await;

    assert!(html.contains("Factory minion"), "{html}");
    assert!(html.contains(EXPLANATION), "{html}");
    assert!(html.contains("Anthropic work · claude-haiku-5-5"), "{html}");
    assert!(
        html.contains(r#"<option value="" selected>Off</option>"#),
        "{html}"
    );
    let field = &html[html.find(r#"id="minion-effort""#).unwrap()..];
    assert!(
        field[..field.find("</div>").unwrap()].contains("hidden"),
        "the effort field is hidden while Off is selected: {field}"
    );
}

#[tokio::test]
async fn the_effort_hint_follows_the_effort_input_and_comes_before_save_for_phones() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    provider_with_model(&app, &cookie).await;

    let html = text(app.get("/model-providers", &cookie).await).await;

    let input = html.find(r#"id="reasoning_effort""#).unwrap();
    let hint = html.find(r#"id="minion-effort-hint""#).unwrap();
    let save = html.find(">Save<").unwrap();
    assert!(input < hint && hint < save, "{input} {hint} {save}");
}

#[tokio::test]
async fn turning_the_minion_on_stores_it_audits_it_and_shows_it_as_a_user_of_the_provider() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let provider = provider_with_model(&app, &cookie).await;
    let body = form(&[
        ("model", &format!("{provider}/claude-haiku-5-5")),
        ("reasoning_effort", "low"),
    ]);

    let response = app.post("/model-providers/minion", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(text(response).await.contains("Factory minion saved"));
    assert_eq!(model(&app).await.as_deref(), Some("claude-haiku-5-5"));
    assert_eq!(effort(&app).await.as_deref(), Some("low"));
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'minion.update'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(audited, 1);
    let list = text(app.get("/model-providers", &cookie).await).await;
    assert!(!list.contains("no persona"), "{list}");
    assert!(
        list.contains(r#"value="low""#),
        "the saved effort is shown: {list}"
    );
}

#[tokio::test]
async fn selecting_off_turns_the_minion_off_and_drops_the_effort() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let provider = provider_with_model(&app, &cookie).await;
    let on = form(&[
        ("model", &format!("{provider}/claude-haiku-5-5")),
        ("reasoning_effort", "low"),
    ]);
    app.post("/model-providers/minion", &on, &cookie).await;

    let response = app
        .post(
            "/model-providers/minion",
            &form(&[("model", ""), ("reasoning_effort", "low")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(model(&app).await, None);
    assert_eq!(effort(&app).await, None);
}

#[tokio::test]
async fn a_reasoning_effort_that_is_not_one_lowercase_word_is_rejected_and_the_setting_stays() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let provider = provider_with_model(&app, &cookie).await;
    let body = form(&[
        ("model", &format!("{provider}/claude-haiku-5-5")),
        ("reasoning_effort", "very low"),
    ]);

    let response = app.post("/model-providers/minion", &body, &cookie).await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text(response).await.contains(
        "Reasoning effort: use one lowercase word (a–z, 0–9, - or _) of at most 32 characters."
    ));
    assert_eq!(model(&app).await, None);
}

#[tokio::test]
async fn the_suggestions_are_listed_per_wire_api_with_the_hint() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    provider_with_model(&app, &cookie).await;

    let html = text(app.get("/model-providers", &cookie).await).await;

    let claude = &html[html
        .find(r#"<datalist id="minion-efforts-anthropic-messages">"#)
        .unwrap()..];
    let claude = &claude[..claude.find("</datalist>").unwrap()];
    for effort in ["low", "medium", "high", "xhigh", "max"] {
        assert!(
            claude.contains(&format!(r#"<option value="{effort}">"#)),
            "{effort}"
        );
    }
    assert!(!claude.contains(r#""minimal""#) && !claude.contains(r#""none""#));
    let openai = &html[html
        .find(r#"<datalist id="minion-efforts-openai">"#)
        .unwrap()..];
    let openai = &openai[..openai.find("</datalist>").unwrap()];
    for effort in ["none", "minimal", "low", "medium", "high"] {
        assert!(
            openai.contains(&format!(r#"<option value="{effort}">"#)),
            "{effort}"
        );
    }
    assert!(html.contains("Reasoning effort is optional. Accepted values depend on the model."));
}

#[tokio::test]
async fn the_provider_and_the_model_of_the_minion_cannot_be_removed() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let provider = provider_with_model(&app, &cookie).await;
    app.post(
        "/model-providers/minion",
        &form(&[("model", &format!("{provider}/claude-haiku-5-5"))]),
        &cookie,
    )
    .await;

    let deleted = app
        .delete(&format!("/model-providers/{provider}"), &cookie)
        .await;
    let without_model = provider_form(&credential(&app, "other").await, &[]);
    let removed = app
        .post(
            &format!("/model-providers/{provider}"),
            &without_model,
            &cookie,
        )
        .await;

    assert!(text(deleted).await.contains("used by the factory minion"));
    assert_eq!(removed.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text(removed).await.contains("factory minion"));
}

#[tokio::test]
async fn turning_the_minion_on_enqueues_a_description_job_for_a_persona_without_one() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let provider = provider_with_model(&app, &cookie).await;
    sqlx::query("INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, model, model_provider_id) VALUES (gen_random_uuid(), 'Linus', 'linus', 'l@example.org', 'Review patches.', 'claude-haiku-5-5', $1::uuid)")
        .bind(&provider)
        .execute(&app.pool)
        .await
        .unwrap();

    app.post(
        "/model-providers/minion",
        &form(&[("model", &format!("{provider}/claude-haiku-5-5"))]),
        &cookie,
    )
    .await;

    let jobs: i64 =
        sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind = 'minion.persona_description'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(jobs, 1);
}
