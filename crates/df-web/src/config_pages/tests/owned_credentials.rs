//! Credential references of MCP servers on the credential page, and deleting references from the
//! list (`specs/configuration-management`: "Credential reference owned by an MCP server",
//! "Server actions on an owned credential's page", "Deleting a credential reference").

use axum::http::StatusCode;
use df_core::SecretRef;
use df_db::oauth_clients::{GrantType, TokenEndpointAuth};
use uuid::Uuid;

use super::audit;
use crate::testkit::{
    TestApp, header_str, mark_needs_authorization, mcp_oauth_credential, owned_mcp_server,
    owned_mcp_server_with, seed, text,
};

const URL: &str = "https://mcp.linear.app/mcp";
const AUTH: &str = "https://auth.linear.app";
const PAGE_LIST: &str = "/mcp-servers";

async fn page(app: &TestApp, cookie: &str, credential: Uuid) -> String {
    text(app.get(&format!("/credentials/{credential}"), cookie).await).await
}

/// The header of the page.
fn header(html: &str) -> &str {
    let from = html.find("<header").expect("a header");
    &html[from..from + html[from..].find("</header>").unwrap()]
}

/// Scenarios "Page of an owned reference" and "Connected MCP credential".
#[tokio::test]
async fn the_page_of_an_owned_reference_names_its_server_and_offers_the_server_buttons() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    app.oauth.connect_without_account(credential).await;

    let html = page(&app, &cookie, credential).await;

    let head = header(&html);
    assert!(
        head.contains(">linear-oauth</h1>") && head.contains(">MCP server OAuth<"),
        "{head}"
    );
    assert!(
        head.contains("Owned by MCP server")
            && head.contains(&format!("hx-get=\"/mcp-servers/{server}?from=detail\""))
            && head.contains("font-mono font-medium underline"),
        "{head}"
    );
    assert!(
        head.contains("Edit MCP server") && head.contains("Delete MCP server"),
        "{head}"
    );
    assert_eq!(
        head.matches("<svg").count(),
        2,
        "a pencil and a trash: {head}"
    );
    assert!(
        head.contains(&format!(
            "hx-delete=\"/mcp-servers/{server}?from=credential\""
        )) && head.contains(
            "hx-confirm=\"Delete MCP server linear? Its credential reference linear-oauth is deleted with it.\""
        ),
        "{head}"
    );
    assert!(!head.contains(">Edit</button>"), "{head}");
    assert!(
        head.contains("flex-wrap"),
        "the buttons wrap on a phone: {head}"
    );
    assert!(
        html.contains("Connected") && html.contains("token valid until"),
        "{html}"
    );
    assert!(
        html.contains(">Connect again</button>") && html.contains(">Disconnect</button>"),
        "{html}"
    );
    for row in [
        ">MCP server URL<",
        ">Private network<",
        ">Authorization server<",
        "Registered automatically",
        ">Client ID<",
        ">Redirect URI<",
        ">Scopes<",
    ] {
        assert!(html.contains(row), "{row} in {html}");
    }
    assert!(
        html.contains(&format!("https://factory.test/oauth/callback/{credential}")),
        "{html}"
    );
}

/// Scenario "Page of an owned reference for a board member".
#[tokio::test]
async fn a_board_member_sees_the_server_name_as_text_and_no_server_button() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (_, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;

    let html = page(&app, &cookie, credential).await;

    let head = header(&html);
    assert!(head.contains("Owned by MCP server"), "{head}");
    assert!(
        !head.contains("hx-get") && !head.contains("hx-delete"),
        "{head}"
    );
    assert!(
        !head.contains("Edit MCP server") && !head.contains("Delete MCP server"),
        "{head}"
    );
}

/// Scenario "Delete the MCP server from its credential".
#[tokio::test]
async fn deleting_the_server_from_its_credential_page_goes_to_the_list_or_shows_the_refusal() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let seeded = seed(&app.pool).await;
    let (server, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    sqlx::query("INSERT INTO project_mcp_servers (project_id, server_id) VALUES ($1, $2)")
        .bind(seeded.project)
        .bind(server)
        .execute(&app.pool)
        .await
        .unwrap();

    let refused = app
        .delete(&format!("/mcp-servers/{server}?from=credential"), &cookie)
        .await;

    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let body = text(refused).await;
    assert!(
        body.contains("MCP server linear is enabled for DF; disable it there first."),
        "{body}"
    );
    sqlx::query("DELETE FROM project_mcp_servers")
        .execute(&app.pool)
        .await
        .unwrap();

    let deleted = app
        .delete(&format!("/mcp-servers/{server}?from=credential"), &cookie)
        .await;

    assert_eq!(header_str(&deleted, "hx-location"), "/credentials");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM credential_refs WHERE id = $1")
        .bind(credential)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert_eq!(audit(&app, "mcp_server.delete").await.len(), 1);
}

/// Scenario "Edit of an owned reference": the form is refused, and a post stores nothing.
#[tokio::test]
async fn the_edit_of_an_owned_or_unowned_mcp_reference_is_refused() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (_, owned) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    let unowned = mcp_oauth_credential(
        &app.pool,
        "notion-oauth",
        AUTH,
        "https://mcp.notion.com/mcp",
    )
    .await;
    let body = crate::testkit::form(&[("name", "renamed"), ("kind", "oauth")]);

    let get = app
        .get_htmx(&format!("/credentials/{owned}/edit"), &cookie)
        .await;
    let post = app
        .post(&format!("/credentials/{owned}"), &body, &cookie)
        .await;
    let unowned_get = app
        .get_htmx(&format!("/credentials/{unowned}/edit"), &cookie)
        .await;

    for response in [get, post] {
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(
            text(response).await,
            "Change this credential reference in the form of MCP server linear."
        );
    }
    assert_eq!(unowned_get.status(), StatusCode::CONFLICT);
    assert!(
        text(unowned_get)
            .await
            .contains("Not owned by an MCP server")
    );
    let name: String = sqlx::query_scalar("SELECT name FROM credential_refs WHERE id = $1")
        .bind(owned)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(name, "linear-oauth");
}

/// An owned reference whose client was deleted (by the migration) is still owned: owner line, no
/// "Edit", the edit refused, nothing stored.
#[tokio::test]
async fn an_owned_reference_without_a_client_is_owned_and_cannot_be_edited() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (_, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    sqlx::query("DELETE FROM oauth_clients")
        .execute(&app.pool)
        .await
        .unwrap();

    let html = page(&app, &cookie, credential).await;
    let get = app
        .get_htmx(&format!("/credentials/{credential}/edit"), &cookie)
        .await;
    let post = app
        .post(
            &format!("/credentials/{credential}"),
            &crate::testkit::form(&[("name", "renamed"), ("kind", "oauth")]),
            &cookie,
        )
        .await;

    let head = header(&html);
    assert!(
        head.contains("Owned by MCP server") && head.contains(">MCP server OAuth<"),
        "{head}"
    );
    assert!(!head.contains(">Edit</button>"), "{head}");
    assert!(head.contains("Delete MCP server"), "{head}");
    for response in [get, post] {
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(
            text(response).await,
            "Change this credential reference in the form of MCP server linear."
        );
    }
    let name: String = sqlx::query_scalar("SELECT name FROM credential_refs WHERE id = $1")
        .bind(credential)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(name, "linear-oauth");
}

/// The page behind a server form has the refusal line of "Connect" once, and the form brings none.
#[tokio::test]
async fn the_connect_refusal_line_exists_once_on_the_list_and_the_credential_page() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    let marker = "id=\"connect-refusal\"";

    let list = text(app.get(PAGE_LIST, &cookie).await).await;
    let form = text(
        app.get_htmx(&format!("/mcp-servers/{server}"), &cookie)
            .await,
    )
    .await;
    let detail_form = text(
        app.get_htmx(&format!("/mcp-servers/{server}?from=detail"), &cookie)
            .await,
    )
    .await;
    let credential_page = page(&app, &cookie, credential).await;

    assert_eq!(list.matches(marker).count(), 1, "{list}");
    assert_eq!(
        credential_page.matches(marker).count(),
        1,
        "{credential_page}"
    );
    assert_eq!(form.matches(marker).count(), 0, "{form}");
    assert_eq!(detail_form.matches(marker).count(), 0, "{detail_form}");
}

/// Scenario "Unowned MCP server OAuth reference".
#[tokio::test]
async fn an_unowned_mcp_reference_has_no_owner_button_connect_or_private_network() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let notion = mcp_oauth_credential(
        &app.pool,
        "notion-oauth",
        AUTH,
        "https://mcp.notion.com/mcp",
    )
    .await;

    let html = page(&app, &cookie, notion).await;

    let head = header(&html);
    assert!(
        head.contains(
            "Not owned by an MCP server; delete it, or create the MCP server with OAuth."
        ),
        "{head}"
    );
    assert!(!head.contains("<button"), "no header button: {head}");
    assert!(html.contains("Not connected"), "{html}");
    for absent in [
        ">Connect<",
        ">Connect again<",
        ">Disconnect<",
        ">Private network<",
        ">Edit<",
    ] {
        assert!(!html.contains(absent), "{absent} in {html}");
    }
    let list = text(app.get("/credentials", &cookie).await).await;
    assert!(
        list.contains("Delete credential reference notion-oauth"),
        "{list}"
    );
}

/// Scenario "Client credentials page".
#[tokio::test]
async fn the_page_of_a_client_credentials_reference_offers_edit_mcp_server_and_no_connect() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (_, credential) = owned_mcp_server_with(&app, "agw", URL, AUTH, |client| {
        client.authorization_endpoint = None;
        client.grant_type = GrantType::ClientCredentials;
        client.auth = TokenEndpointAuth::Basic;
        client.secret =
            df_db::catalog::McpClientSecret::Reference(SecretRef::parse("k8s://a/b").unwrap());
    })
    .await;
    // A client credentials client has a token without a connect.
    sqlx::query(
        "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, obtained_at, expires_at)
         SELECT $1, id, 'instance', '$xchacha20poly1305$k=1$AAAA$AAAA', now(), now() + interval '1 hour'
         FROM oauth_clients",
    )
    .bind(Uuid::now_v7())
    .execute(&app.pool)
    .await
    .unwrap();

    let connected = page(&app, &cookie, credential).await;

    assert!(
        connected.contains("Connected") && connected.contains("token valid until"),
        "{connected}"
    );
    assert!(
        connected.contains("Client credentials (no sign-in)"),
        "{connected}"
    );
    assert!(
        header(&connected).contains("Edit MCP server"),
        "{connected}"
    );
    for absent in ["Connect again", ">Disconnect<", ">Redirect URI<"] {
        assert!(!connected.contains(absent), "{absent} in {connected}");
    }

    mark_needs_authorization(&app.pool, credential).await;
    let html = page(&app, &cookie, credential).await;
    let next = &html[html.find("Edit and save the MCP server").unwrap()..];
    assert!(
        next[..next.find("</section>").unwrap()].contains("Edit MCP server"),
        "{next}"
    );
    for absent in ["Connect again", ">Disconnect<", ">Redirect URI<"] {
        assert!(!html.contains(absent), "{absent} in {html}");
    }
}

/// Scenario "Connected MCP credential": the list row.
#[tokio::test]
async fn the_list_row_of_an_owned_reference_shows_the_url_and_the_state() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (_, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    app.oauth.connect_without_account(credential).await;

    let list = text(app.get("/credentials", &cookie).await).await;

    assert!(
        list.contains(&format!("<span class=\"font-mono\">{URL}</span>"))
            && list.contains("Connected"),
        "{list}"
    );
}

/// Scenario "Not offered in pickers": the project form's forge picker has no MCP credential.
#[tokio::test]
async fn the_forge_picker_of_the_project_form_does_not_offer_an_mcp_oauth_credential() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    owned_mcp_server(&app, "docs", URL, AUTH).await;
    token(&app, "forge-token").await;

    let html = text(app.get_htmx("/projects/new", &cookie).await).await;

    assert!(html.contains("forge-token"), "{html}");
    assert!(!html.contains("docs-oauth"), "{html}");
}

/// The server's form opened from the credential's page returns there after the save.
#[tokio::test]
async fn the_server_form_opened_from_the_credential_page_returns_to_it() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;

    let form_html = text(
        app.get_htmx(&format!("/mcp-servers/{server}?from=detail"), &cookie)
            .await,
    )
    .await;
    assert!(
        form_html.contains("name=\"return_to\" value=\"detail\""),
        "{form_html}"
    );
    let response = app
        .post(
            &format!("/mcp-servers/{server}"),
            &crate::testkit::form(&[
                ("name", "linear"),
                ("url", URL),
                ("auth", "oauth"),
                ("return_to", "detail"),
                ("client_choice", "register"),
                ("private_network", "on"),
            ]),
            &cookie,
        )
        .await;

    assert_eq!(
        header_str(&response, "hx-location"),
        format!("/credentials/{credential}")
    );
}

// -- deleting references -------------------------------------------------------------------------

async fn token(app: &TestApp, name: &str) -> Uuid {
    let (principal, roles) = crate::testkit::actor();
    df_db::catalog::save_credential_ref(
        &app.pool,
        df_db::catalog::Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &df_db::catalog::CredentialRefInput {
            name: name.into(),
            kind: df_core::CredentialKind::Token {
                secret_ref: SecretRef::parse("k8s://a/b").unwrap(),
            },
        },
    )
    .await
    .unwrap()
    .id
    .as_uuid()
}

/// Scenarios "Delete button in the row" and "Delete an unused reference".
#[tokio::test]
async fn the_row_has_a_named_delete_button_and_an_unused_reference_is_deleted_and_audited() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = token(&app, "old-key").await;

    let list = text(app.get("/credentials", &cookie).await).await;

    let button =
        crate::testkit::tag_around(&list, "aria-label=\"Delete credential reference old-key\"");
    assert!(
        button.contains(&format!("hx-delete=\"/credentials/{id}\""))
            && button.contains("hx-confirm=\"Delete credential reference old-key?\""),
        "{button}"
    );
    let response = app.delete(&format!("/credentials/{id}"), &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    let after = text(response).await;
    assert!(
        !after.contains("old-key") && !after.contains("role=\"alert\""),
        "{after}"
    );
    let entry = &audit(&app, "credential_ref.delete").await[0];
    assert_eq!(entry["name"], "old-key");
}

/// Scenarios "Delete a used reference", "Delete an owned reference" and "Delete a used
/// credential reference": the alert names the users and nothing is deleted.
#[tokio::test]
async fn a_used_or_owned_reference_is_refused_with_an_alert_naming_its_users() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seeded = seed(&app.pool).await;
    let provider_credential: Uuid =
        sqlx::query_scalar("SELECT credential_ref_id FROM model_providers")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    sqlx::query("UPDATE projects SET forge_credential_id = $1 WHERE id = $2")
        .bind(provider_credential)
        .bind(seeded.project)
        .execute(&app.pool)
        .await
        .unwrap();
    let (_, owned) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    let key = token(&app, "context7-key").await;
    let (principal, roles) = crate::testkit::actor();
    df_db::mcp_servers::save_mcp_server(
        &app.pool,
        df_db::catalog::Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &df_db::mcp_servers::McpServerInput {
            name: "context7".into(),
            url: "https://mcp.context7.com/mcp".into(),
            credential_ref_id: key,
            scheme: df_core::mcp::McpCredentialScheme::Bearer,
            private_network: false,
        },
    )
    .await
    .unwrap();

    for (id, alert) in [
        (
            provider_credential,
            "Credential reference claude-subscription is used by project DF and model provider Claude subscription.",
        ),
        (
            owned,
            "Credential reference linear-oauth belongs to MCP server linear. Delete the MCP server instead.",
        ),
        (key, "MCP server context7 uses this credential reference."),
    ] {
        let response = app.delete(&format!("/credentials/{id}"), &cookie).await;

        assert_eq!(response.status(), StatusCode::OK, "{alert}");
        let html = text(response).await;
        let before_table = &html[..html.find("<table").unwrap()];
        assert!(
            before_table.contains(alert) && before_table.contains("role=\"alert\""),
            "between header and table: {alert} in {before_table}"
        );
        let exists: bool =
            sqlx::query_scalar("SELECT count(*) > 0 FROM credential_refs WHERE id = $1")
                .bind(id)
                .fetch_one(&app.pool)
                .await
                .unwrap();
        assert!(exists, "{alert}");
    }
}
