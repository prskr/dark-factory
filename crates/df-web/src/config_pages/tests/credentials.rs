//! Tests of the credential reference forms and list.

use axum::http::StatusCode;

use super::{assert_saved, audit};
use crate::testkit::{TestApp, form, text};

#[tokio::test]
async fn credential_form_has_no_value_field() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;
    let form_html = html.split("<form").nth(1).expect("form");
    let controls: Vec<&str> = form_html
        .split(['<'])
        .filter(|tag| {
            tag.starts_with("input ") || tag.starts_with("textarea") || tag.starts_with("select")
        })
        .map(|tag| {
            tag.split("name=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .unwrap_or("")
        })
        .collect();
    assert_eq!(controls, ["name", "secret_ref"], "{html}");
    assert!(!html.contains("type=\"password\""));
    assert!(html.contains("Secret reference"), "{html}");
    assert!(
        html.contains("Secret name and key in the instance namespace, for example claude/token."),
        "{html}"
    );
    // The prefix is plain text, not a form control.
    assert!(html.contains("k8s://"), "{html}");
}

#[tokio::test]
async fn credential_reference_is_created_listed_and_audited() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let body = form(&[
        ("name", "claude-subscription"),
        ("secret_ref", "claude/token"),
    ]);
    let response = app.post("/credentials", &body, &cookie).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_saved(&response);

    let row: (String, String) = sqlx::query_as("SELECT name, secret_ref FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(
        row,
        ("claude-subscription".into(), "k8s://claude/token".into())
    );
    let list = text(app.get("/credentials", &cookie).await).await;
    assert!(
        list.contains("claude-subscription") && list.contains("k8s://claude/token"),
        "{list}"
    );
    assert!(
        list.contains("References to secrets in a secret store. The values never reach the control plane database."),
        "{list}"
    );
    assert_eq!(
        audit(&app, "credential_ref.create").await[0]["after"],
        serde_json::json!({ "name": "claude-subscription", "secret_ref": "k8s://claude/token" })
    );

    // Edit: change the key.
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let edited = form(&[
        ("name", "claude-subscription"),
        ("secret_ref", "claude/oauth"),
    ]);
    app.post(&format!("/credentials/{id}"), &edited, &cookie)
        .await;
    let updates = audit(&app, "credential_ref.update").await;
    assert_eq!(
        (
            updates[0]["before"]["secret_ref"].clone(),
            updates[0]["after"]["secret_ref"].clone()
        ),
        ("k8s://claude/token".into(), "k8s://claude/oauth".into())
    );
}

#[tokio::test]
async fn edit_form_shows_the_stored_reference_without_its_prefix() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let body = form(&[
        ("name", "claude-subscription"),
        ("secret_ref", "claude/token"),
    ]);
    app.post("/credentials", &body, &cookie).await;
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let html = text(
        app.get_htmx(&format!("/credentials/{id}/edit"), &cookie)
            .await,
    )
    .await;

    assert!(html.contains("value=\"claude/token\""), "{html}");
    assert!(!html.contains("value=\"k8s://claude/token\""), "{html}");
    // The fixed prefix segment is plain text in front of the input, not a form control.
    let segment = html.find(">k8s://</span>").expect("prefix segment");
    assert!(segment < html.find("id=\"secret_ref\"").unwrap(), "{html}");
}

#[tokio::test]
async fn invalid_credential_references_are_not_stored() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let body = form(&[("name", ""), ("secret_ref", "claude/../token")]);
    let response = app.post("/credentials", &body, &cookie).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(html.contains("Name is required."), "{html}");
    assert!(
        html.contains("Path segment 2 must not be &quot;.&quot; or &quot;..&quot;."),
        "{html}"
    );
    assert!(html.contains("value=\"claude/../token\""), "{html}");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn an_empty_secret_reference_is_required_not_a_grammar_error() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let body = form(&[("name", "x"), ("secret_ref", "")]);
    let response = app.post("/credentials", &body, &cookie).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Secret reference is required.")
    );
}
