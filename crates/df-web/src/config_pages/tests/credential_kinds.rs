//! Credential kinds in the forms and lists (`specs/configuration-management`): the kind choice, the
//! GitHub App fields and which kinds each consumer accepts.

use axum::http::StatusCode;
use df_core::{ApiUrl, CredentialKind, SecretRef};
use df_db::catalog::{Actor, CredentialRefInput, save_credential_ref};

use super::{assert_saved, audit};
use crate::testkit::{TestApp, actor, form, github_and_forgejo_forges, text};

const KEY_REF: &str = "gh-app/private-key";

/// A new reference with the GitHub App fields, `extra` overriding them.
fn github_app_form(extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("name", "gh-app"),
        ("kind", "github-app"),
        ("app_id", "12345"),
        ("installation_id", "678"),
        ("api_url", "https://api.github.com"),
        ("secret_ref_rest", KEY_REF),
    ];
    for (name, value) in extra {
        pairs.retain(|(existing, _)| existing != name);
        pairs.push((name, value));
    }
    form(&pairs)
}

async fn app_with_github() -> (TestApp, String) {
    let app = TestApp::with_forges(github_and_forgejo_forges()).await;
    let cookie = app.login_admin().await;
    (app, cookie)
}

async fn save_github_app(app: &TestApp, name: &str) -> uuid::Uuid {
    let (principal, roles) = actor();
    save_credential_ref(
        &app.pool,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &CredentialRefInput {
            name: name.into(),
            kind: CredentialKind::GitHubApp {
                secret_ref: SecretRef::parse("k8s://gh-app/private-key").unwrap(),
                app_id: 12345,
                installation_id: 678,
                api_url: ApiUrl::parse("https://api.github.com").unwrap(),
            },
        },
    )
    .await
    .unwrap()
    .id
    .as_uuid()
}

/// A token reference to `k8s://llm-secret/api-key`; returns its id.
async fn token_credential(app: &TestApp, name: &str) -> String {
    let id = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO credential_refs (id, name, secret_ref) VALUES ($1, $2, 'k8s://llm-secret/api-key')")
        .bind(id)
        .bind(name)
        .execute(&app.pool)
        .await
        .unwrap();
    id.to_string()
}

/// The form of an Anthropic model provider named `name`.
fn provider_form(credential: &str, name: &str) -> String {
    form(&[
        ("name", name),
        ("credential_ref_id", credential),
        ("scheme", "x-api-key"),
        ("api_anthropic_messages", "on"),
        ("url_anthropic_messages", "https://api.anthropic.com"),
    ])
}

async fn stored_count(app: &TestApp) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

// Scenario "Kind field of a new reference".
#[tokio::test]
async fn new_form_has_the_kind_select_between_name_and_secret_reference_with_token_preselected() {
    let (app, cookie) = app_with_github().await;
    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    let at = |marker: &str| {
        html.find(marker)
            .unwrap_or_else(|| panic!("{marker}: {html}"))
    };
    assert!(
        at("for=\"name\"") < at("for=\"kind\"")
            && at("for=\"kind\"") < at("for=\"secret_ref_rest\"")
    );
    assert!(
        html.contains("<option value=\"token\" selected>Token</option>"),
        "{html}"
    );
    assert!(
        html.contains("<option value=\"github-app\">GitHub App</option>"),
        "{html}"
    );
    // The GitHub App fields are in the markup, hidden until Alpine shows them.
    assert!(
        html.contains("x-show=\"kind === 'github-app'\" style=\"display: none\""),
        "{html}"
    );
}

#[tokio::test]
async fn api_url_select_without_a_github_route_offers_a_disabled_selected_placeholder() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    assert!(
        html.contains(
            "<option value=\"\" selected disabled>No GitHub forge is configured</option>"
        ),
        "{html}"
    );
}

// Scenario "GitHub App fields".
#[tokio::test]
async fn github_app_fields_come_in_order_with_their_labels_and_hints() {
    let (app, cookie) = app_with_github().await;
    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    let order = [
        "for=\"name\"",
        "for=\"kind\"",
        "for=\"app_id\"",
        "for=\"installation_id\"",
        "for=\"api_url\"",
        "for=\"secret_ref_rest\"",
    ];
    let at: Vec<usize> = order.iter().map(|m| html.find(m).unwrap()).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
    for text in [
        ">App ID</label>",
        ">Installation ID</label>",
        ">API URL</label>",
        ">Private key</label>",
        "The API URLs of this instance's GitHub forges.",
        "Secret reference to the App's private key (PEM).",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    let urls = &html[html.find("id=\"api_url\"").unwrap()..];
    let urls = &urls[..urls.find("</select>").unwrap()];
    assert!(
        urls.contains("https://api.github.com") && !urls.contains("codeberg.org"),
        "{urls}"
    );
}

// Scenario "Create a GitHub App reference" and "GitHub App row".
#[tokio::test]
async fn github_app_reference_is_stored_listed_with_chip_and_ids_and_audited() {
    let (app, cookie) = app_with_github().await;

    let response = app
        .post("/credentials", &github_app_form(&[]), &cookie)
        .await;
    assert_saved(&response);

    let row: (String, String, Option<i64>, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT kind, secret_ref, github_app_id, github_installation_id, github_api_url FROM credential_refs",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(
        row,
        (
            "github-app".into(),
            "k8s://gh-app/private-key".into(),
            Some(12345),
            Some(678),
            Some("https://api.github.com".into())
        )
    );
    let list = text(app.get("/credentials", &cookie).await).await;
    assert!(list.contains(">GitHub App</span>"), "{list}");
    assert!(
        list.contains("k8s://gh-app/private-key") && list.contains("App 12345 / 678"),
        "{list}"
    );
    assert_eq!(
        audit(&app, "credential_ref.create").await[0]["after"],
        serde_json::json!({
            "name": "gh-app",
            "kind": "github-app",
            "secret_ref": "k8s://gh-app/private-key",
            "app_id": 12345,
            "installation_id": 678,
            "api_url": "https://api.github.com"
        })
    );
}

// Scenario "Token row".
#[tokio::test]
async fn token_row_shows_the_token_chip_and_its_secret_reference() {
    let (app, cookie) = app_with_github().await;
    let body = form(&[("name", "claude"), ("secret_ref_rest", "claude/token")]);
    app.post("/credentials", &body, &cookie).await;

    let list = text(app.get("/credentials", &cookie).await).await;

    assert!(
        list.contains(">Token</span>") && list.contains("k8s://claude/token"),
        "{list}"
    );
    assert!(!list.contains("App "), "{list}");
}

// Scenario "Missing installation ID".
#[tokio::test]
async fn missing_installation_id_fails_at_the_field_and_stores_nothing() {
    let (app, cookie) = app_with_github().await;

    let response = app
        .post(
            "/credentials",
            &github_app_form(&[("installation_id", "")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(html.contains("Enter a whole number above 0."), "{html}");
    assert!(html.contains("id=\"installation_id-error\""), "{html}");
    assert!(html.contains("border-2 border-failed"), "{html}");
    assert_eq!(stored_count(&app).await, 0);
}

// Scenarios "API URL of no configured route" and "API URL of a Forgejo route".
#[tokio::test]
async fn api_url_of_no_github_route_fails_at_the_field_and_stores_nothing() {
    let (app, cookie) = app_with_github().await;
    for api_url in ["https://evil.example.com", "https://codeberg.org"] {
        let response = app
            .post(
                "/credentials",
                &github_app_form(&[("api_url", api_url)]),
                &cookie,
            )
            .await;

        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{api_url}"
        );
        let html = text(response).await;
        assert!(
            html.contains("Choose one of the offered API URLs."),
            "{html}"
        );
        assert!(html.contains("id=\"api_url-error\""), "{html}");
    }
    assert_eq!(stored_count(&app).await, 0);
}

// Scenario "GitHub App fields ignored for a token".
#[tokio::test]
async fn github_app_fields_are_ignored_for_a_token() {
    let (app, cookie) = app_with_github().await;

    let response = app
        .post(
            "/credentials",
            &github_app_form(&[("kind", "token")]),
            &cookie,
        )
        .await;
    assert_saved(&response);

    let row: (String, Option<i64>, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT kind, github_app_id, github_installation_id, github_api_url FROM credential_refs",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(row, ("token".into(), None, None, None));
}

#[tokio::test]
async fn edit_form_of_a_github_app_shows_its_values_and_the_fields() {
    let (app, cookie) = app_with_github().await;
    let id = save_github_app(&app, "gh-app").await;

    let html = text(
        app.get_htmx(&format!("/credentials/{id}/edit"), &cookie)
            .await,
    )
    .await;

    assert!(
        html.contains("<option value=\"github-app\" selected>GitHub App</option>"),
        "{html}"
    );
    assert!(
        html.contains("value=\"12345\"") && html.contains("value=\"678\""),
        "{html}"
    );
    assert!(html.contains("value=\"gh-app/private-key\""), "{html}");
    assert!(
        !html.contains("x-show=\"kind === 'github-app'\" style=\"display: none\""),
        "{html}"
    );
}

// Scenario "Picker of a model provider".
#[tokio::test]
async fn model_provider_and_mcp_server_pickers_do_not_offer_a_github_app() {
    let (app, cookie) = app_with_github().await;
    save_github_app(&app, "gh-app").await;
    token_credential(&app, "llm-key").await;

    for uri in ["/model-providers/new", "/mcp-servers/new"] {
        let html = text(app.get_htmx(uri, &cookie).await).await;
        assert!(html.contains("llm-key"), "{uri}: {html}");
        assert!(!html.contains("gh-app"), "{uri}: {html}");
    }
}

// Scenario "Forge credential picker".
#[tokio::test]
async fn project_form_offers_tokens_and_github_apps_as_forge_credential() {
    let (app, cookie) = app_with_github().await;
    save_github_app(&app, "gh-app").await;
    token_credential(&app, "llm-key").await;

    let html = text(app.get_htmx("/projects/new", &cookie).await).await;

    assert!(
        html.contains(">gh-app</option>") && html.contains(">llm-key</option>"),
        "{html}"
    );
}

// Scenario "Forged form submission".
#[tokio::test]
async fn model_provider_and_mcp_server_forms_refuse_a_github_app_reference() {
    let (app, cookie) = app_with_github().await;
    let gh = save_github_app(&app, "gh-app").await.to_string();

    let provider = provider_form(&gh, "Anthropic work");
    let response = app.post("/model-providers", &provider, &cookie).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("This credential reference is not a token.")
    );

    let server = form(&[
        ("name", "context7"),
        ("url", "https://mcp.context7.com/mcp"),
        ("credential_ref_id", gh.as_str()),
        ("scheme", "bearer"),
    ]);
    let response = app.post("/mcp-servers", &server, &cookie).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("This credential reference is not a token.")
    );
    let stored: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM model_providers), (SELECT count(*) FROM mcp_servers)",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(stored, (0, 0));
}

// Scenario "Kind change of a used reference".
#[tokio::test]
async fn changing_a_used_token_to_a_github_app_fails_at_the_kind_field() {
    let (app, cookie) = app_with_github().await;
    let claude = token_credential(&app, "claude-key").await;
    let provider = provider_form(&claude, "anthropic");
    let created = app.post("/model-providers", &provider, &cookie).await;
    assert_eq!(created.status(), StatusCode::OK);

    let body = github_app_form(&[("name", "claude-key")]);
    let response = app
        .post(&format!("/credentials/{claude}"), &body, &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("Model provider anthropic uses this reference and accepts only tokens."),
        "{html}"
    );
    assert!(
        html.contains("id=\"kind-error\"") && html.contains("border-2 border-failed"),
        "{html}"
    );
    let kind: String =
        sqlx::query_scalar("SELECT kind FROM credential_refs WHERE name = 'claude-key'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(kind, "token");
}
