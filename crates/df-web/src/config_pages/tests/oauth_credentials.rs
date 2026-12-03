//! `oauth` credential references in the credentials list, the form and the pickers
//! (`specs/configuration-management`, "OAuth credential references in the list").

use std::sync::Arc;

use df_core::config::DataKeyConfig;
use df_core::testing::FakeSecretStore;
use df_core::{CredentialKind, DefaultSecretStore, GeneratedSecrets, SecretRef};
use df_db::catalog::{Actor, CredentialRefInput, save_credential_ref};
use df_db::data_keys::DataKeys;
use df_db::oauth_clients::{ClientSecret, NewClient, TokenEndpointAuth, create};
use df_db::oauth_grants::{TokenSet, store};
use jiff::{SignedDuration, Timestamp};
use secrecy::SecretString;

use crate::testkit::{TestApp, actor, text};

const CHIP: &str = "<span class=\"inline-flex items-center rounded-full bg-sunk px-2.5 py-0.5 text-xs text-muted\">OAuth</span>";

async fn oauth_credential(app: &TestApp, name: &str) -> uuid::Uuid {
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
            kind: CredentialKind::OAuth,
        },
    )
    .await
    .unwrap()
    .id
    .as_uuid()
}

/// A client of `credential` with its endpoint and resource, and a stored grant.
async fn connect(app: &TestApp, credential: uuid::Uuid, endpoint: &str, resource: Option<&str>) {
    let keys = DataKeys::new(
        app.pool.clone(),
        DefaultSecretStore::for_tests(
            Arc::new(FakeSecretStore::new()),
            GeneratedSecrets::Kubernetes,
        ),
        DataKeyConfig::default(),
    );
    let client = create(
        &app.pool,
        &keys,
        &NewClient {
            credential_ref_id: credential,
            client_id: "c".into(),
            token_endpoint: endpoint.into(),
            resource: resource.map(str::to_owned),
            scopes: vec![],
            auth: TokenEndpointAuth::None,
            secret: ClientSecret::None,
        },
    )
    .await
    .unwrap();
    let now = Timestamp::now();
    let tokens = TokenSet {
        access_token: SecretString::from("gho_visible_token"),
        refresh_token: None,
        obtained_at: now,
        expires_at: now + SignedDuration::from_hours(1),
        scopes: vec![],
    };
    let mut conn = app.pool.acquire().await.unwrap();
    store(&mut conn, &keys, client.id, "instance", &tokens)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_connected_oauth_credential_shows_its_resource_and_no_token() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = oauth_credential(&app, "docs-mcp").await;
    connect(
        &app,
        id,
        "https://auth.example.com/token",
        Some("https://mcp.example.com/mcp"),
    )
    .await;

    let html = text(app.get("/credentials", &cookie).await).await;

    assert!(
        html.contains(&format!(
            "<span class=\"truncate\">docs-mcp</span><span class=\"shrink-0\">{CHIP}</span>"
        )),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"font-mono\">https://mcp.example.com/mcp</span>"),
        "{html}"
    );
    assert!(!html.contains("gho_visible_token") && !html.contains("$xchacha20poly1305$"));
    assert!(!html.contains("auth.example.com"), "{html}");
    assert!(
        !html.contains(&format!("/credentials/{id}/edit")),
        "no form for it: {html}"
    );
}

#[tokio::test]
async fn an_oauth_credential_without_resource_shows_the_host_of_its_token_endpoint() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = oauth_credential(&app, "forgejo-app").await;
    connect(
        &app,
        id,
        "https://git.example.com/login/oauth/access_token",
        None,
    )
    .await;

    let html = text(app.get("/credentials", &cookie).await).await;

    assert!(html.contains(CHIP), "{html}");
    assert!(
        html.contains("<span class=\"font-mono\">git.example.com</span>"),
        "{html}"
    );
    assert!(!html.contains("login/oauth"), "{html}");
}

#[tokio::test]
async fn an_oauth_credential_without_client_is_not_connected_in_italic_not_monospace() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    oauth_credential(&app, "forgejo-app").await;

    let html = text(app.get("/credentials", &cookie).await).await;

    assert!(html.contains(CHIP), "{html}");
    assert!(
        html.contains("<span class=\"italic text-faint\">not connected</span>"),
        "{html}"
    );
}

#[tokio::test]
async fn the_credential_form_offers_no_oauth_kind() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    assert!(
        html.contains("value=\"token\"") && html.contains("value=\"github-app\""),
        "{html}"
    );
    assert!(!html.contains("value=\"oauth\""), "{html}");
}

#[tokio::test]
async fn the_forged_oauth_kind_is_refused_by_the_form() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let body =
        crate::testkit::form(&[("name", "x"), ("kind", "oauth"), ("secret_ref_rest", "a/b")]);

    let response = app.post("/credentials", &body, &cookie).await;

    assert_eq!(
        response.status(),
        axum::http::StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn the_forge_credential_picker_does_not_offer_an_oauth_reference() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    oauth_credential(&app, "forgejo-app").await;
    let (principal, roles) = actor();
    save_credential_ref(
        &app.pool,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &CredentialRefInput {
            name: "forgejo-bot".into(),
            kind: CredentialKind::Token {
                secret_ref: SecretRef::parse("k8s://forgejo/token").unwrap(),
            },
        },
    )
    .await
    .unwrap();

    let html = text(app.get_htmx("/projects/new", &cookie).await).await;

    assert!(html.contains(">forgejo-bot</option>"), "{html}");
    assert!(!html.contains("forgejo-app"), "{html}");
}

#[tokio::test]
async fn model_provider_and_mcp_server_pickers_do_not_offer_an_oauth_reference() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    oauth_credential(&app, "docs-mcp").await;

    for uri in ["/model-providers/new", "/mcp-servers/new"] {
        let html = text(app.get_htmx(uri, &cookie).await).await;
        assert!(!html.contains("docs-mcp"), "{uri}: {html}");
    }
}

#[tokio::test]
async fn an_oauth_reference_cannot_be_saved_as_another_kind_through_the_form() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = oauth_credential(&app, "docs-mcp").await;
    let body = crate::testkit::form(&[
        ("name", "docs-mcp"),
        ("kind", "token"),
        ("secret_ref_rest", "docs/token"),
    ]);

    let response = app
        .post(&format!("/credentials/{id}"), &body, &cookie)
        .await;

    assert_eq!(
        response.status(),
        axum::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(
        text(response)
            .await
            .contains("connected through OAuth; its kind cannot change"),
    );
    let kind: String = sqlx::query_scalar("SELECT kind FROM credential_refs WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(kind, "oauth");
}

#[tokio::test]
async fn editing_an_oauth_reference_is_not_found() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = oauth_credential(&app, "docs-mcp").await;

    let response = app
        .get_htmx(&format!("/credentials/{id}/edit"), &cookie)
        .await;

    assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
}
