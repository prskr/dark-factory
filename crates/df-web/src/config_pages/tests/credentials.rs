//! Tests of the credential reference forms and list.

use axum::http::StatusCode;

use super::{assert_saved, audit};
use crate::testkit::{TestApp, attribute_value, form, tag_around, text};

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
    assert_eq!(
        controls,
        [
            "name",
            "kind",
            "app_id",
            "installation_id",
            "api_url",
            "forgejo_url",
            "client_id",
            // MCP server OAuth: URL, "Private network", the client choices with their sub-fields
            // (the sub-fields of the default choice sit below "Use a registered client").
            "mcp_url",
            "private_network",
            "client_choice",
            "client_choice",
            "authorization_server",
            "mcp_client_id",
            "client_auth",
            "mcp_secret_ref_rest",
            "client_choice",
            "secret_ref_rest",
            // The read-only redirect URI of a Forgejo OAuth application has no name.
            "",
            "mcp_scopes",
            // The read-only redirect URI of an MCP server OAuth credential.
            ""
        ],
        "{html}"
    );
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
        ("secret_ref_rest", "claude/token"),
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
        list.contains(
            "References to secrets in a secret store, and OAuth connections with encrypted tokens."
        ),
        "{list}"
    );
    assert_eq!(
        audit(&app, "credential_ref.create").await[0]["after"],
        serde_json::json!({
            "name": "claude-subscription",
            "kind": "token",
            "secret_ref": "k8s://claude/token"
        })
    );

    // Edit: change the key.
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let edited = form(&[
        ("name", "claude-subscription"),
        ("secret_ref_rest", "claude/oauth"),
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
        ("secret_ref_rest", "claude/token"),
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
    assert!(
        segment < html.find("id=\"secret_ref_rest\"").unwrap(),
        "{html}"
    );
}

#[tokio::test]
async fn invalid_credential_references_are_not_stored() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let body = form(&[("name", ""), ("secret_ref_rest", "claude/../token")]);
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
    let body = form(&[("name", "x"), ("secret_ref_rest", "")]);
    let response = app.post("/credentials", &body, &cookie).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Secret reference is required.")
    );
}

async fn stored_references(app: &TestApp) -> Vec<String> {
    sqlx::query_scalar("SELECT secret_ref FROM credential_refs")
        .fetch_all(&app.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_kubernetes_rules_fail_at_the_field_and_store_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    for rest in ["Claude/token", "a/b/c"] {
        let reference = df_core::SecretRef::parse(&format!("k8s://{rest}")).unwrap();
        app.secrets.reject(
            &reference,
            "a Kubernetes reference is `k8s://<secret>/<key>`",
        );
        let body = form(&[("name", "x"), ("secret_ref_rest", rest)]);
        let response = app.post("/credentials", &body, &cookie).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let html = text(response).await;
        assert!(
            html.contains("a Kubernetes reference is `k8s://&lt;secret&gt;/&lt;key&gt;`"),
            "{html}"
        );
        assert!(html.contains(&format!("value=\"{rest}\"")), "{html}");
    }
    assert!(stored_references(&app).await.is_empty());
}

#[tokio::test]
async fn with_a_plugin_store_the_field_offers_both_schemes_and_stores_the_chosen_one() {
    let app = TestApp::with_secret_store_plugin(None).await;
    let cookie = app.login().await;
    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    assert!(
        html.contains("name=\"secret_ref_scheme\"") && html.contains("aria-label=\"Scheme\""),
        "{html}"
    );
    let scheme = html.find("name=\"secret_ref_scheme\"").unwrap();
    let select = &html[scheme..scheme + html[scheme..].find("</select>").unwrap()];
    assert!(
        select.contains("<option value=\"k8s\" selected>k8s://</option>")
            && select.contains("<option value=\"bao\">bao://</option>"),
        "{select}"
    );
    assert!(
        html.contains("k8s: Secret name and key in the instance namespace, for example claude/token. Other schemes: as the secret store plugin describes it."),
        "{html}"
    );
    assert!(!html.contains(">k8s://</span>"), "no fixed segment: {html}");

    let body = form(&[
        ("name", "openai-team"),
        ("secret_ref_scheme", "bao"),
        ("secret_ref_rest", "secret/forge/github#token"),
    ]);
    let response = app.post("/credentials", &body, &cookie).await;
    assert_saved(&response);
    assert_eq!(
        stored_references(&app).await,
        ["bao://secret/forge/github#token"]
    );
}

#[tokio::test]
async fn the_default_secret_store_is_preselected_for_a_new_reference() {
    let app = TestApp::with_secret_store_plugin(Some("bao://secret/dark-factory")).await;
    let cookie = app.login().await;
    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;
    assert!(
        html.contains("<option value=\"bao\" selected>bao://</option>")
            && html.contains("<option value=\"k8s\">k8s://</option>"),
        "{html}"
    );
}

#[tokio::test]
async fn editing_keeps_the_stored_scheme_and_a_save_says_save() {
    let app = TestApp::with_secret_store_plugin(None).await;
    let cookie = app.login().await;
    let body = form(&[
        ("name", "forge"),
        ("secret_ref_scheme", "bao"),
        ("secret_ref_rest", "secret/forge#token"),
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

    assert!(
        html.contains("<option value=\"bao\" selected>bao://</option>")
            && html.contains("value=\"secret/forge#token\""),
        "{html}"
    );
    assert!(html.contains(">Save</button>"), "{html}");
}

#[tokio::test]
async fn a_stored_reference_of_a_removed_store_shows_a_note_instead_of_its_rest() {
    for plugin in [false, true] {
        let app = if plugin {
            TestApp::with_secret_store_plugin(None).await
        } else {
            TestApp::new().await
        };
        let cookie = app.login().await;
        app.post(
            "/credentials",
            &form(&[
                ("name", "claude-subscription"),
                ("secret_ref_scheme", "k8s"),
                ("secret_ref_rest", "a/b"),
            ]),
            &cookie,
        )
        .await;
        sqlx::query("UPDATE credential_refs SET secret_ref = 'azkv://vault/a'")
            .execute(&app.pool)
            .await
            .unwrap();
        let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM credential_refs")
            .fetch_one(&app.pool)
            .await
            .unwrap();

        let html = text(
            app.get_htmx(&format!("/credentials/{id}/edit"), &cookie)
                .await,
        )
        .await;

        assert!(html.contains("id=\"secret_ref_rest-note\""), "{html}");
        assert!(
            html.contains("azkv://vault/a</span> is not served by any secret store of this instance. Enter a new reference."),
            "{html}"
        );
        assert!(html.contains("value=\"\""), "empty input: {html}");
        assert!(
            !html.contains("role=\"alert\""),
            "a note, not an error: {html}"
        );
        let note = html.find("id=\"secret_ref_rest-note\"").unwrap();
        assert!(
            html.find("id=\"secret_ref_rest\"").unwrap() < note
                && note < html.find("id=\"secret_ref_rest-hint\"").unwrap(),
            "{html}"
        );
        assert_eq!(
            html.contains("name=\"secret_ref_scheme\""),
            plugin,
            "{html}"
        );
        let input = tag_around(&html, "id=\"secret_ref_rest\"");
        let described_by = attribute_value(input, "aria-describedby").unwrap_or_default();
        assert!(described_by.contains("secret_ref_rest-note"), "{input}");
        if plugin {
            assert!(
                html.contains("<option value=\"k8s\" selected>k8s://</option>"),
                "the default scheme is selected: {html}"
            );
        }
    }
}

#[tokio::test]
async fn a_forged_scheme_or_a_scheme_inside_the_rest_fails_at_the_field() {
    for app in [
        TestApp::new().await,
        TestApp::with_secret_store_plugin(None).await,
    ] {
        let cookie = app.login().await;
        for (scheme, rest) in [("azkv", "vault/a"), ("k8s", "k8s://claude/token")] {
            let body = form(&[
                ("name", "x"),
                ("secret_ref_scheme", scheme),
                ("secret_ref_rest", rest),
            ]);
            let response = app.post("/credentials", &body, &cookie).await;
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert!(
                text(response)
                    .await
                    .contains("id=\"secret_ref_rest-error\""),
                "{scheme} {rest}"
            );
        }
        assert!(stored_references(&app).await.is_empty());
    }
}
