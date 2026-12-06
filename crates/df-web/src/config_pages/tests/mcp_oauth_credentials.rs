//! MCP server OAuth credential references in the credential form, the list and the credential's
//! page (`specs/configuration-management`, `specs/oauth-connect`: client credentials).

use axum::http::StatusCode;
use df_core::oauth_connect::{DiscoveryFailure, DiscoveryField, Registered, SecretAuth};
use df_core::{AuthorizationNeededReason, SecretRef};
use df_db::oauth_clients::StoredSecret;
use jiff::Timestamp;
use uuid::Uuid;

use crate::testkit::{TestApp, form, header_str, tag_around, text};

const URL: &str = "https://mcp.example.com/mcp";
const CALLBACK: &str = "https://factory.test/oauth/callback";

/// The form of an automatically registered credential, `extra` overriding fields.
fn mcp_form(extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("name", "linear-oauth"),
        ("kind", "mcp-oauth"),
        ("mcp_url", URL),
        ("client_choice", "register"),
    ];
    for (name, value) in extra {
        pairs.retain(|(existing, _)| existing != name);
        pairs.push((name, value));
    }
    form(&pairs)
}

fn registered_form(extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("client_choice", "registered"),
        ("authorization_server", "https://auth.example.com"),
        ("mcp_client_id", "df-prod"),
        ("client_auth", "client_secret_basic"),
        ("mcp_secret_ref_rest", "linear-oauth/client-secret"),
    ];
    pairs.extend_from_slice(extra);
    mcp_form(&pairs)
}

fn client_credentials_form(extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("name", "agw-oauth"),
        ("client_choice", "client_credentials"),
        ("authorization_server", "https://auth.example.com"),
        ("mcp_client_id", "dark-factory"),
        ("client_auth", "client_secret_basic"),
        ("mcp_secret_ref_rest", "agw-oauth/secret"),
        ("mcp_scopes", "tools:call"),
    ];
    pairs.extend_from_slice(extra);
    mcp_form(&pairs)
}

async fn credential_count(app: &TestApp) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

async fn has_grant(app: &TestApp, id: Uuid) -> bool {
    sqlx::query_scalar(
        "SELECT count(*) > 0 FROM oauth_grants g JOIN oauth_clients c ON c.id = g.oauth_client_id
         WHERE c.credential_ref_id = $1",
    )
    .bind(id)
    .fetch_one(&app.pool)
    .await
    .unwrap()
}

async fn client(app: &TestApp, id: Uuid) -> df_db::oauth_clients::Client {
    df_db::oauth_clients::get_by_credential(&app.pool, id)
        .await
        .unwrap()
        .expect("a client")
}

/// Posts `body` as `cookie` and returns the id of the saved credential.
async fn create(app: &TestApp, cookie: &str, body: &str) -> Uuid {
    let response = app.post("/credentials", body, cookie).await;
    assert_eq!(response.status(), StatusCode::OK);
    header_str(&response, "hx-location")
        .strip_prefix("/credentials/")
        .expect("the credential's page")
        .parse()
        .unwrap()
}

fn failure(field: DiscoveryField, message: &str) -> DiscoveryFailure {
    DiscoveryFailure {
        field,
        message: message.into(),
    }
}

// -- the form ------------------------------------------------------------------------------------

/// Scenario "Fields".
#[tokio::test]
async fn the_form_of_an_mcp_server_oauth_credential_has_its_fields_in_order_with_their_hints() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle} in {html}"))
    };
    let order = [
        ">MCP server URL<",
        "MCP Streamable HTTP endpoint. Saving discovers its authorization server.",
        ">Private network",
        "Allow the MCP server and its authorization server on private addresses. Only for servers in networks you control.",
        ">Client</legend>",
        "Register Dark Factory automatically",
        "For servers that offer dynamic client registration.",
        "Use a registered client",
        "A client you registered at the authorization server.",
        "Client credentials (no sign-in)",
        "For machine clients, such as an MCP gateway.",
        "Scopes (optional)",
        "placeholder=\"e.g. read write\"",
        "Leave empty to request what the server asks for.",
        "id=\"redirect-uri-mcp\"",
        "Register this URI when you register a client yourself.",
    ];
    let positions: Vec<usize> = order.iter().map(|needle| at(needle)).collect();
    assert!(positions.windows(2).all(|w| w[0] < w[1]), "{positions:?}");
    assert!(
        html.contains(&format!("readonly value=\"{CALLBACK}\"")),
        "{html}"
    );
    assert!(html.contains("value=\"mcp-oauth\""), "{html}");
}

/// Scenario "No OAuth kind in the form".
#[tokio::test]
async fn the_kind_select_has_no_kind_named_oauth() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    assert!(!html.contains(">OAuth</option>"), "{html}");
    assert!(html.contains(">MCP server OAuth</option>"), "{html}");
}

/// Scenario "Fields of a client with a secret": the sub-fields and the secret hint, and no
/// redirect URI for client credentials.
#[tokio::test]
async fn the_form_of_a_client_with_a_secret_shows_its_sub_fields() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let id = create(&app, &cookie, &client_credentials_form(&[])).await;

    let html = text(
        app.get_htmx(&format!("/credentials/{id}/edit"), &cookie)
            .await,
    )
    .await;

    for needle in [
        ">Authorization server<",
        ">Client ID<",
        ">Client authentication<",
        "Client secret (HTTP Basic)",
        ">Client secret<",
        "Sent only to the authorization server above.",
        "value=\"https://auth.example.com\"",
        "value=\"dark-factory\"",
    ] {
        assert!(html.contains(needle), "{needle}: {html}");
    }
    assert!(
        html.contains("x-show=\"client !== 'client_credentials'\" style=\"display: none\""),
        "no redirect URI for client credentials: {html}"
    );
}

/// "Fields of a client with a secret" and design-boards: the sub-fields, the secret included, sit
/// below the chosen option, indented, and only that option has them.
#[tokio::test]
async fn the_sub_fields_render_below_the_chosen_option_and_indented() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let credentials = create(&app, &cookie, &client_credentials_form(&[])).await;
    let registered = create(&app, &cookie, &registered_form(&[("name", "linear-oauth")])).await;

    for (id, own_radio, own_slot, other_slot) in [
        (
            credentials,
            "id=\"client-client_credentials\"",
            "id=\"slot-client-credentials\"",
            "id=\"slot-registered\"",
        ),
        (
            registered,
            "id=\"client-registered\"",
            "id=\"slot-registered\"",
            "id=\"slot-client-credentials\"",
        ),
    ] {
        let html = text(
            app.get_htmx(&format!("/credentials/{id}/edit"), &cookie)
                .await,
        )
        .await;
        let at = |needle: &str| {
            html.find(needle)
                .unwrap_or_else(|| panic!("{needle} in {html}"))
        };
        let (radio, slot, sub, secret) = (
            at(own_radio),
            at(own_slot),
            at("id=\"mcp-sub-fields\""),
            at("id=\"mcp_secret_ref_rest\""),
        );
        assert!(radio < slot && slot < sub && sub < secret, "{html}");
        // The other option's slot is empty: its closing tag follows at once.
        let other = at(other_slot);
        assert!(
            html[other..].contains("></div>") && html[other..].find("></div>").unwrap() < 100,
            "{html}"
        );
        assert!(html.contains("x-data=\"mcpSubFields\""), "{html}");
        assert!(html.contains("data-client-slot=\"registered\""), "{html}");
        assert!(
            html.contains("data-client-slot=\"client_credentials\""),
            "{html}"
        );
        // Indented, and the secret is inside the block, which ends before the fieldset does.
        let block = tag_around(&html, "id=\"mcp-sub-fields\"");
        assert!(block.contains("pl-6"), "{block}");
        assert!(secret < at("</fieldset>"), "{html}");
        assert_eq!(
            html.matches("id=\"mcp_client_id\"").count(),
            1,
            "one set of fields"
        );
    }
}

/// "Form on a phone": the kind opens in the full-height sheet of every credential form, with the
/// sub-fields of the chosen client indented below it.
#[tokio::test]
async fn the_form_of_the_kind_is_a_full_height_sheet_with_indented_sub_fields() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    assert!(
        html.starts_with("<dialog id=\"modal\"") && html.contains("h-dvh"),
        "{html}"
    );
    assert!(
        tag_around(&html, "id=\"mcp-sub-fields\"").contains("pl-6"),
        "{html}"
    );
}

// -- create --------------------------------------------------------------------------------------

/// Scenarios "Create" and "Registration".
#[tokio::test]
async fn a_new_automatically_registered_credential_stores_the_discovered_client_without_a_grant() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let id = create(&app, &cookie, &mcp_form(&[("mcp_scopes", "read write")])).await;

    let stored = client(&app, id).await;
    assert_eq!(stored.resource.as_deref(), Some(URL));
    assert_eq!(stored.issuer, "https://auth.example.com");
    assert_eq!(stored.client_id, "registered-client");
    assert_eq!(stored.scopes, ["read", "write"]);
    assert!(stored.block_private_addresses);
    assert!(!has_grant(&app, id).await);
    let discover = &app.oauth.discover_calls()[0];
    assert_eq!(discover.url.as_str(), URL);
    assert!(!discover.private_network);
    assert_eq!(discover.authorization_server, None);
    assert_eq!(discover.scopes, ["read", "write"]);
    let register = &app.oauth.register_calls()[0];
    assert_eq!(register.redirect_uri, CALLBACK);
    assert_eq!(register.endpoint, "https://auth.example.com/register");
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(
        page.contains("Not connected") && page.contains(">Connect<"),
        "{page}"
    );
}

/// Scenario "Registration returns a client secret": the secret is sealed, `client_secret_basic`
/// is stored.
#[tokio::test]
async fn a_client_secret_from_the_registration_is_stored_sealed() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    app.oauth.register_answers(Ok(Registered {
        client_id: "confidential".into(),
        secret: Some(("reg-secret".into(), SecretAuth::Basic)),
    }));

    let id = create(&app, &cookie, &mcp_form(&[])).await;

    let stored = client(&app, id).await;
    assert!(matches!(stored.secret, StoredSecret::Registered(_)));
    assert_eq!(stored.auth.as_str(), "client_secret_basic");
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(page.contains("stored encrypted"), "{page}");
    assert!(!page.contains("reg-secret"), "{page}");
}

/// Scenario "No registration endpoint".
#[tokio::test]
async fn a_server_without_registration_endpoint_is_refused_at_the_client_field() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    app.oauth
        .discover_answers(Ok(df_core::oauth_connect::Discovered {
            resource: URL.into(),
            issuer: "https://auth.example.com".into(),
            authorization_endpoint: Some("https://auth.example.com/authorize".into()),
            token_endpoint: "https://auth.example.com/token".into(),
            registration_endpoint: None,
            scopes: vec![],
        }));

    let response = app.post("/credentials", &mcp_form(&[]), &cookie).await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("The authorization server offers no client registration. Choose “Use a registered client” and register the redirect URI https://factory.test/oauth/callback there."),
        "{html}"
    );
    assert!(html.contains("id=\"client_choice-error\""), "{html}");
    assert_eq!(credential_count(&app).await, 0);
}

/// Scenario "Pre-registered confidential client".
#[tokio::test]
async fn a_registered_client_stores_the_secret_reference_and_discovers_the_entered_server() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let id = create(&app, &cookie, &registered_form(&[])).await;

    let stored = client(&app, id).await;
    assert_eq!(stored.client_id, "df-prod");
    assert_eq!(
        stored.secret,
        StoredSecret::Reference(SecretRef::parse("k8s://linear-oauth/client-secret").unwrap())
    );
    assert_eq!(stored.auth.as_str(), "client_secret_basic");
    assert_eq!(
        app.oauth.discover_calls()[0]
            .authorization_server
            .as_deref(),
        Some("https://auth.example.com")
    );
    assert!(app.oauth.register_calls().is_empty());
}

#[tokio::test]
async fn a_secret_reference_the_store_cannot_parse_is_shown_at_its_field_and_nothing_is_stored() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let response = app
        .post(
            "/credentials",
            &registered_form(&[("mcp_secret_ref_rest", "claude/../token")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("id=\"mcp_secret_ref_rest-error\"")
    );
    assert_eq!(credential_count(&app).await, 0);
    assert!(app.oauth.discover_calls().is_empty());
}

/// "Authorization server error with an entered server" and "... with automatic registration",
/// and the form texts of the discovery errors: each at its field, nothing stored.
#[tokio::test]
async fn discovery_errors_show_at_their_field_and_store_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let cases = [
        (
            DiscoveryField::Url,
            "The server's metadata names another resource (https://other.example.com/mcp).",
        ),
        (
            DiscoveryField::Url,
            "The server answered without authorization; use a token credential or none.",
        ),
        (
            DiscoveryField::Url,
            "https://mcp.example.com/.well-known/oauth-protected-resource/mcp answered with a redirect; Dark Factory does not follow redirects.",
        ),
        (
            DiscoveryField::AuthorizationServer,
            "The authorization server's metadata names another issuer: expected https://auth.example.com, got https://evil.example.",
        ),
        (
            DiscoveryField::AuthorizationServer,
            "The authorization server does not support PKCE (S256); Dark Factory can't connect to it.",
        ),
        (
            DiscoveryField::AuthorizationServer,
            "The authorization server does not name itself in its answers (RFC 9207); Dark Factory can't connect to it safely.",
        ),
        (
            DiscoveryField::AuthorizationServer,
            "https://10.0.0.5/token is on a private address; turn on \"Private network\" to allow it.",
        ),
    ];
    for (field, message) in cases {
        app.oauth.discover_answers(Err(failure(field, message)));

        // With an entered authorization server, its errors show at "Authorization server".
        let entered = text(
            app.post("/credentials", &registered_form(&[]), &cookie)
                .await,
        )
        .await;
        // With automatic registration they show at "MCP server URL".
        let automatic = text(app.post("/credentials", &mcp_form(&[]), &cookie).await).await;

        // The texts are those of `DiscoveryError`, which maud escapes where it must.
        let escaped = &message.replace('"', "&quot;");
        let (entered_field, automatic_field) = match field {
            DiscoveryField::AuthorizationServer => ("authorization_server", "mcp_url"),
            _ => ("mcp_url", "mcp_url"),
        };
        assert!(
            entered.contains(&format!("id=\"{entered_field}-error\"")) && entered.contains(escaped),
            "{message}: {entered}"
        );
        assert!(
            automatic.contains(&format!("id=\"{automatic_field}-error\""))
                && automatic.contains(escaped),
            "{message}: {automatic}"
        );
        if field == DiscoveryField::AuthorizationServer {
            assert!(!entered.contains("id=\"mcp_url-error\""), "{entered}");
        }
    }
    assert_eq!(credential_count(&app).await, 0);
}

// -- Private network -----------------------------------------------------------------------------

/// Scenario "Board member without admin": read-only checkbox and forged submission.
#[tokio::test]
async fn a_board_member_without_admin_sees_private_network_read_only_and_cannot_turn_it_on() {
    let app = TestApp::new().await;
    let admin = app.login_admin().await;
    let member = app.login().await;
    let id = create(
        &app,
        &admin,
        &mcp_form(&[("name", "wiki-oauth"), ("private_network", "on")]),
    )
    .await;

    let html = text(
        app.get_htmx(&format!("/credentials/{id}/edit"), &member)
            .await,
    )
    .await;
    assert!(
        html.contains("Only admins change this. Allows the MCP server and its authorization server on private addresses."),
        "{html}"
    );
    let checkbox = &html[html.find("id=\"private_network\"").unwrap()..];
    let checkbox = &checkbox[..checkbox.find('>').unwrap()];
    assert!(
        checkbox.contains("checked") && checkbox.contains("disabled"),
        "{checkbox}"
    );

    let forged = app
        .post(
            "/credentials",
            &mcp_form(&[("name", "other"), ("private_network", "on")]),
            &member,
        )
        .await;
    assert_eq!(forged.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text(forged).await.contains("id=\"private_network-error\""));
    assert_eq!(credential_count(&app).await, 1);
}

/// Scenario "Board member edits another field".
#[tokio::test]
async fn a_board_member_who_changes_the_scopes_keeps_private_network_on() {
    let app = TestApp::new().await;
    let admin = app.login_admin().await;
    let member = app.login().await;
    let id = create(
        &app,
        &admin,
        &mcp_form(&[("name", "wiki-oauth"), ("private_network", "on")]),
    )
    .await;

    // A disabled checkbox is not submitted.
    let response = app
        .post(
            &format!("/credentials/{id}"),
            &mcp_form(&[("name", "wiki-oauth"), ("mcp_scopes", "read")]),
            &member,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!client(&app, id).await.block_private_addresses);
    assert!(app.oauth.discover_calls().last().unwrap().private_network);
}

/// Scenario "Board member changes the URL of a private-network credential".
#[tokio::test]
async fn a_board_member_cannot_change_the_url_while_private_network_is_on() {
    let app = TestApp::new().await;
    let admin = app.login_admin().await;
    let member = app.login().await;
    let id = create(
        &app,
        &admin,
        &mcp_form(&[("name", "wiki-oauth"), ("private_network", "on")]),
    )
    .await;
    let calls = app.oauth.discover_calls().len();

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &mcp_form(&[
                ("name", "wiki-oauth"),
                ("mcp_url", "https://mcp.wiki2.corp.internal/mcp"),
            ]),
            &member,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("Only admins change the URL while Private network is on."),
        "{html}"
    );
    assert_eq!(
        app.oauth.discover_calls().len(),
        calls,
        "no discovery request"
    );
    assert_eq!(client(&app, id).await.resource.as_deref(), Some(URL));
}

/// Scenario "Edit": only "Private network" changes, so there is no discovery and the grant stays.
#[tokio::test]
async fn changing_only_private_network_makes_no_request_and_keeps_the_grant() {
    let app = TestApp::new().await;
    let admin = app.login_admin().await;
    let id = create(&app, &admin, &mcp_form(&[])).await;
    app.oauth.connect_without_account(id).await;
    let calls = (
        app.oauth.discover_calls().len(),
        app.oauth.register_calls().len(),
    );

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &mcp_form(&[("private_network", "on")]),
            &admin,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        (
            app.oauth.discover_calls().len(),
            app.oauth.register_calls().len()
        ),
        calls
    );
    assert!(has_grant(&app, id).await);
    assert!(!client(&app, id).await.block_private_addresses);
}

// -- list and page -------------------------------------------------------------------------------

/// Scenarios "Connected MCP credential" (row and page) and "Not connected".
#[tokio::test]
async fn the_row_and_the_page_of_a_connected_mcp_credential_show_its_resource_and_settings() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let connected = create(&app, &cookie, &mcp_form(&[("mcp_scopes", "read write")])).await;
    app.oauth.connect_without_account(connected).await;
    create(
        &app,
        &cookie,
        &mcp_form(&[
            ("name", "notion-oauth"),
            ("mcp_url", "https://mcp.example.com/notion"),
        ]),
    )
    .await;

    let list = text(app.get("/credentials", &cookie).await).await;
    assert!(
        list.contains("<span class=\"font-mono\">https://mcp.example.com/mcp</span>"),
        "{list}"
    );
    assert!(list.contains("Connected"), "{list}");
    assert!(list.contains("Not connected"), "{list}");

    let page = text(app.get(&format!("/credentials/{connected}"), &cookie).await).await;
    for needle in [
        "MCP server OAuth",
        "Connected",
        "token valid until",
        ">Connect again<",
        ">Disconnect<",
        ">MCP server URL<",
        ">Private network<",
        "Off",
        ">Authorization server<",
        "https://auth.example.com",
        "Registered automatically",
        ">Client ID<",
        "registered-client",
        "none (public client)",
        ">Redirect URI<",
        ">Scopes<",
        "read write",
    ] {
        assert!(page.contains(needle), "{needle}: {page}");
    }
    assert!(!page.contains("Connected as"), "{page}");
}

// -- client credentials --------------------------------------------------------------------------

/// Scenario "Create with client credentials".
#[tokio::test]
async fn a_client_credentials_save_requests_a_token_and_the_page_shows_connected_without_connect() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let id = create(&app, &cookie, &client_credentials_form(&[])).await;

    let discover = &app.oauth.discover_calls()[0];
    assert_eq!(discover.client_credentials_auth, Some(SecretAuth::Basic));
    assert_eq!(
        discover.authorization_server.as_deref(),
        Some("https://auth.example.com")
    );
    let token = &app.oauth.first_token_calls()[0];
    assert_eq!(token.auth, SecretAuth::Basic);
    assert_eq!(token.client_id, "dark-factory");
    assert_eq!(token.secret_ref.as_str(), "k8s://agw-oauth/secret");
    assert_eq!(token.resource, URL);
    assert_eq!(token.scopes, ["tools:call"]);
    assert!(app.oauth.register_calls().is_empty());
    assert!(has_grant(&app, id).await);
    let stored = client(&app, id).await;
    assert_eq!(stored.grant_type.as_str(), "client_credentials");
    assert_eq!(stored.authorization_endpoint, None);
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(page.contains("Connected"), "{page}");
    assert!(page.contains("Client credentials (no sign-in)"), "{page}");
    for absent in [
        ">Connect<",
        ">Connect again<",
        ">Disconnect<",
        ">Redirect URI<",
    ] {
        assert!(!page.contains(absent), "{absent}: {page}");
    }
}

/// Scenario "First token refused": the text shows once, the two fields have the error border.
#[tokio::test]
async fn a_refused_first_token_is_shown_once_below_the_client_fields_and_stores_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    app.oauth
        .first_token_answers(Err(df_core::oauth_connect::ConnectError::Exchange(
            "The authorization server refused the client credentials (invalid_client).".into(),
        )));

    let response = app
        .post("/credentials", &client_credentials_form(&[]), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert_eq!(
        html.matches("The authorization server refused the client credentials (invalid_client).")
            .count(),
        1,
        "{html}"
    );
    for field in ["mcp_client_id", "mcp_secret_ref_rest"] {
        let input = &html[html.find(&format!("id=\"{field}\"")).unwrap()..];
        assert!(
            input[..input.find('>').unwrap()].contains("aria-invalid=\"true\""),
            "{field}: {html}"
        );
    }
    // Design boards: only "Client ID" and "Client secret" get the error border, not the group.
    assert!(
        html.contains("<fieldset class=\"space-y-2\">"),
        "the Client fieldset has no error border: {html}"
    );
    // The border of an input with an error is styled from `aria-invalid`.
    assert!(
        tag_around(&html, "id=\"mcp_client_id\"").contains("aria-invalid=\"true\""),
        "{html}"
    );
    let secret_box = &html[..html.find("id=\"mcp_secret_ref_rest\"").unwrap()];
    assert!(
        secret_box[secret_box.rfind("<div class=\"flex min-h-11").unwrap()..]
            .contains("border-failed"),
        "{html}"
    );
    assert_eq!(credential_count(&app).await, 0);
}

async fn mark_client_rejected(app: &TestApp, id: Uuid) {
    let mut conn = app.pool.acquire().await.unwrap();
    df_db::catalog::mark_authorization_needed(
        &mut conn,
        id,
        AuthorizationNeededReason::ClientRejected,
        Timestamp::now(),
    )
    .await
    .unwrap();
}

/// Scenarios "Save again after a refusal", "Page after a refusal" and "Alert link".
#[tokio::test]
async fn saving_a_refused_client_credentials_credential_again_clears_the_mark_and_touches_servers()
{
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let admin = app.login_admin().await;
    let id = create(&app, &cookie, &client_credentials_form(&[])).await;
    let (principal, roles) = crate::testkit::actor();
    let server = df_db::mcp_servers::save_mcp_server(
        &app.pool,
        df_db::catalog::Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &df_db::mcp_servers::McpServerInput {
            name: "agw".into(),
            url: URL.into(),
            credential_ref_id: id,
            scheme: df_core::mcp::McpCredentialScheme::Bearer,
            private_network: false,
        },
    )
    .await
    .unwrap();
    mark_client_rejected(&app, id).await;
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    for needle in [
        "Authorization needed since",
        "the authorization server refused the client credentials",
        "Edit and save to request a new token",
    ] {
        assert!(page.contains(needle), "{needle}: {page}");
    }
    for absent in ["Connect again", ">Disconnect<", ">Redirect URI<"] {
        assert!(!page.contains(absent), "{absent}: {page}");
    }
    assert!(page.contains("Client credentials (no sign-in)"), "{page}");
    assert!(
        page.contains(">Open credential</a>"),
        "the alert link: {page}"
    );
    assert!(
        page.contains("Credential <span class=\"font-mono\">agw-oauth</span> needs authorization."),
        "{page}"
    );

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &client_credentials_form(&[]),
            &admin,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let after = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(
        after.contains("Connected") && !after.contains("Authorization needed"),
        "{after}"
    );
    let version = df_db::mcp_servers::get_mcp_server(&app.pool, server.id)
        .await
        .unwrap()
        .unwrap()
        .config_version;
    assert!(version > server.config_version);
}

/// Scenario "Client credentials edit": a new secret reference requests a token with it; a refused
/// request stores nothing.
#[tokio::test]
async fn editing_client_credentials_requests_a_token_with_the_new_secret_and_stores_nothing_on_refusal()
 {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = create(&app, &cookie, &client_credentials_form(&[])).await;

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &client_credentials_form(&[("mcp_secret_ref_rest", "agw-oauth/rotated")]),
            &cookie,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let calls = app.oauth.first_token_calls();
    assert_eq!(
        calls.last().unwrap().secret_ref.as_str(),
        "k8s://agw-oauth/rotated"
    );
    assert_eq!(
        client(&app, id).await.secret,
        StoredSecret::Reference(SecretRef::parse("k8s://agw-oauth/rotated").unwrap())
    );

    app.oauth
        .first_token_answers(Err(df_core::oauth_connect::ConnectError::Exchange(
            "The authorization server refused the client credentials (invalid_client).".into(),
        )));
    let refused = app
        .post(
            &format!("/credentials/{id}"),
            &client_credentials_form(&[("mcp_secret_ref_rest", "agw-oauth/wrong")]),
            &cookie,
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        client(&app, id).await.secret,
        StoredSecret::Reference(SecretRef::parse("k8s://agw-oauth/rotated").unwrap())
    );
    assert!(has_grant(&app, id).await);
}

/// Scenario "Alert link" for a sign-in credential keeps "Connect again".
#[tokio::test]
async fn the_board_alert_of_a_sign_in_credential_links_connect_again() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let id = create(&app, &cookie, &mcp_form(&[])).await;
    crate::testkit::mark_needs_authorization(&app.pool, id).await;

    let html = text(app.get("/tasks", &cookie).await).await;

    assert!(html.contains(">Connect again</a>"), "{html}");
}

/// Scenarios "Forgejo OAuth to MCP server OAuth" and the reverse: the kind is fixed.
#[tokio::test]
async fn an_oauth_credential_cannot_change_between_the_forgejo_and_the_mcp_kind() {
    let app = TestApp::with_forges(crate::testkit::forge_with_api(
        "forgejo",
        "git.example.org",
        "https://git.example.org",
    ))
    .await;
    let cookie = app.login().await;
    let mcp = create(&app, &cookie, &mcp_form(&[])).await;
    let forgejo = crate::testkit::forgejo_oauth_credential(
        &app.pool,
        "forgejo-app",
        "https://git.example.org",
    )
    .await;

    let to_mcp = app
        .post(
            &format!("/credentials/{forgejo}"),
            &mcp_form(&[("name", "forgejo-app")]),
            &cookie,
        )
        .await;
    let to_forgejo = app
        .post(
            &format!("/credentials/{mcp}"),
            &form(&[
                ("name", "linear-oauth"),
                ("kind", "oauth"),
                ("forgejo_url", "https://git.example.org"),
                ("client_id", "abc"),
            ]),
            &cookie,
        )
        .await;

    for response in [to_mcp, to_forgejo] {
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            text(response)
                .await
                .contains("Create a new credential reference for another kind.")
        );
    }
    assert_eq!(client(&app, mcp).await.resource.as_deref(), Some(URL));
}
