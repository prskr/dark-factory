//! The MCP server form with "OAuth" (`specs/mcp-servers`, `specs/oauth-connect`): the fields, the
//! save with discovery, registration and the first token, the owned credential reference and the
//! connection state with its buttons.

use axum::http::StatusCode;
use df_core::AuthorizationNeededReason;
use df_core::SecretRef;
use df_core::oauth_connect::{
    ConnectError, Discovered, DiscoveryFailure, DiscoveryField, Registered, SecretAuth,
};
use df_db::oauth_clients::{StoredSecret, TokenEndpointAuth};
use uuid::Uuid;

use super::{PAGE, credential};
use crate::testkit::{
    TestApp, forgejo_oauth_credential, form, mark_needs_authorization, mcp_oauth_credential,
    owned_mcp_server, owned_mcp_server_with, text,
};

const URL: &str = "https://mcp.example.com/mcp";
const AUTH: &str = "https://auth.example.com";

fn callback(id: Uuid) -> String {
    format!("https://factory.test/oauth/callback/{id}")
}

/// The form of "OAuth" with "Register Dark Factory automatically" for a server `name`; `extra`
/// overrides fields.
fn oauth_form(name: &str, id: Uuid, extra: &[(&str, &str)]) -> String {
    let id = id.to_string();
    let mut pairs = vec![
        ("name", name),
        ("url", URL),
        ("auth", "oauth"),
        ("credential_id", id.as_str()),
        ("client_choice", "register"),
    ];
    for (field, value) in extra {
        pairs.retain(|(existing, _)| existing != field);
        pairs.push((field, value));
    }
    form(&pairs)
}

fn registered_form(name: &str, id: Uuid, extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("client_choice", "registered"),
        ("authorization_server", AUTH),
        ("mcp_client_id", "df-prod"),
        ("client_auth", "client_secret_basic"),
        ("mcp_secret_ref_rest", "linear-oauth/client-secret"),
    ];
    pairs.extend_from_slice(extra);
    oauth_form(name, id, &pairs)
}

fn client_credentials_form(name: &str, id: Uuid, extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("client_choice", "client_credentials"),
        ("authorization_server", AUTH),
        ("mcp_client_id", "dark-factory"),
        ("client_auth", "client_secret_basic"),
        ("mcp_secret_ref_rest", "agw-oauth/secret"),
        ("mcp_scopes", "tools:call"),
    ];
    pairs.extend_from_slice(extra);
    oauth_form(name, id, &pairs)
}

fn failure(field: DiscoveryField, message: &str) -> DiscoveryFailure {
    DiscoveryFailure {
        field,
        message: message.into(),
    }
}

async fn count(app: &TestApp, table: &str) -> i64 {
    let sql: &'static str = match table {
        "mcp_servers" => "SELECT count(*) FROM mcp_servers",
        "credential_refs" => "SELECT count(*) FROM credential_refs",
        _ => "SELECT count(*) FROM oauth_clients",
    };
    sqlx::query_scalar(sql).fetch_one(&app.pool).await.unwrap()
}

async fn has_grant(app: &TestApp, credential: Uuid) -> bool {
    sqlx::query_scalar(
        "SELECT count(*) > 0 FROM oauth_grants g JOIN oauth_clients c ON c.id = g.oauth_client_id
         WHERE c.credential_ref_id = $1",
    )
    .bind(credential)
    .fetch_one(&app.pool)
    .await
    .unwrap()
}

async fn client(app: &TestApp, credential: Uuid) -> df_db::oauth_clients::Client {
    df_db::oauth_clients::get_by_credential(&app.pool, credential)
        .await
        .unwrap()
        .expect("a client")
}

async fn server_of(app: &TestApp, name: &str) -> (Uuid, Uuid, bool) {
    sqlx::query_as("SELECT id, credential_ref_id, owns_credential FROM mcp_servers WHERE name = $1")
        .bind(name)
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

// -- the form ------------------------------------------------------------------------------------

/// Scenarios "Token fields", "OAuth fields" and "Private network hint".
#[tokio::test]
async fn the_form_has_authentication_with_token_checked_and_the_oauth_fields_in_order() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;

    let html = text(app.get_htmx(&format!("{PAGE}/new"), &cookie).await).await;

    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle} in {html}"))
    };
    let order = [
        ">URL<",
        ">Authentication</legend>",
        "id=\"auth-token\"",
        "id=\"auth-oauth\"",
        ">Credential reference<",
        ">Credential scheme<",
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
        "Agents get every tool of this server, including tools that write",
        ">Private network",
        "for the gateway and for the control plane's OAuth requests (discovery, registration, tokens). Only for servers on internal names in DNS you control: it also allows localhost and the gateway's own ports.",
    ];
    let positions: Vec<usize> = order.iter().map(|needle| at(needle)).collect();
    assert!(positions.windows(2).all(|w| w[0] < w[1]), "{positions:?}");
    let token = tag_of(&html, "id=\"auth-token\"");
    assert!(token.contains("checked"), "{token}");
    assert!(!tag_of(&html, "id=\"auth-oauth\"").contains("checked"));
    // The redirect URI names the credential ID the form chose, and posts it back.
    let id = hidden_credential_id(&html);
    assert!(
        html.contains(&format!("readonly value=\"{}\"", callback(id))),
        "{html}"
    );
}

fn tag_of<'a>(html: &'a str, marker: &str) -> &'a str {
    crate::testkit::tag_around(html, marker)
}

fn hidden_credential_id(html: &str) -> Uuid {
    let tag = tag_of(html, "name=\"credential_id\"");
    crate::testkit::attribute_value(tag, "value")
        .expect("a value")
        .parse()
        .expect("a UUID")
}

/// Scenarios "Picker offers tokens only" and "Picker of an MCP server" (query part).
#[tokio::test]
async fn the_picker_offers_tokens_only() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    credential(&app, "context7-key").await;
    let (server, _) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    mcp_oauth_credential(
        &app.pool,
        "notion-oauth",
        AUTH,
        "https://mcp.notion.com/mcp",
    )
    .await;
    forgejo_oauth_credential(&app.pool, "forgejo-app", "https://git.example.org").await;

    for uri in [format!("{PAGE}/new"), format!("{PAGE}/{server}")] {
        let html = text(app.get_htmx(&uri, &cookie).await).await;
        assert!(
            html.contains(">context7-key (k8s://secret-context7-key/key)<"),
            "{html}"
        );
        for other in ["linear-oauth", "notion-oauth", "forgejo-app"] {
            assert!(!html.contains(&format!(">{other}")), "{other} in {html}");
        }
    }
}

/// Scenario "Forged MCP server submission".
#[tokio::test]
async fn a_token_submission_with_an_oauth_credential_is_refused_at_the_credential_field() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let notion = mcp_oauth_credential(
        &app.pool,
        "notion-oauth",
        AUTH,
        "https://mcp.notion.com/mcp",
    )
    .await;

    let response = app
        .post(
            PAGE,
            &form(&[
                ("name", "linear"),
                ("url", URL),
                ("credential_ref_id", &notion.to_string()),
                ("scheme", "bearer"),
            ]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("This credential reference is not a token."),
        "{html}"
    );
    assert!(html.contains("id=\"credential_ref_id-error\""), "{html}");
    assert_eq!(count(&app, "mcp_servers").await, 0);
}

/// Scenarios "Fields of a client with a secret" and "Pre-registered confidential client" (form).
#[tokio::test]
async fn the_sub_fields_of_a_client_with_a_secret_sit_below_its_option() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;

    let html = text(app.get_htmx(&format!("{PAGE}/new"), &cookie).await).await;

    let sub = html.find("id=\"mcp-sub-fields\"").expect("the sub-fields");
    let registered = html.find("id=\"slot-registered\"").unwrap();
    let credentials = html.find("id=\"slot-client-credentials\"").unwrap();
    assert!(registered < sub && sub < credentials, "{html}");
    let block = &html[sub..credentials];
    for text in [
        ">Authorization server<",
        ">Client ID<",
        ">Client authentication<",
        "Client secret (HTTP Basic)",
        "Client secret (form post)",
        "None (public client)",
        ">Client secret<",
        "Sent only to the authorization server above.",
    ] {
        assert!(block.contains(text), "{text} in {block}");
    }
    assert!(
        tag_of(&html, "id=\"mcp-sub-fields\"").contains("pl-6"),
        "indented"
    );
}

// -- save ----------------------------------------------------------------------------------------

/// Scenarios "Create an OAuth server", "Register an OAuth server" and "Registration".
#[tokio::test]
async fn an_oauth_server_is_stored_with_its_registered_credential_and_the_list_offers_connect() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let id = Uuid::now_v7();

    let response = app
        .post(PAGE, &oauth_form("linear", id, &[]), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let (server, credential, owns) = server_of(&app, "linear").await;
    assert!(owns);
    assert_eq!(credential, id, "the ID the form showed");
    let name: String = sqlx::query_scalar("SELECT name FROM credential_refs WHERE id = $1")
        .bind(credential)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(name, "linear-oauth");
    let stored = client(&app, credential).await;
    assert_eq!(stored.resource.as_deref(), Some(URL));
    assert_eq!(stored.issuer, AUTH);
    assert_eq!(stored.client_id, "registered-client");
    assert!(stored.block_private_addresses);
    let registration = &app.oauth.register_calls()[0];
    assert_eq!(
        registration.redirect_uri,
        callback(id),
        "the credential's own URI"
    );
    let scheme: String =
        sqlx::query_scalar("SELECT credential_scheme FROM mcp_servers WHERE id = $1")
            .bind(server)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(scheme, "bearer");
    let details: serde_json::Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'mcp_server.create'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(details["after"]["owned_credential"], "linear-oauth");
    let list = text(app.get(PAGE, &cookie).await).await;
    assert!(
        list.contains("linear-oauth") && list.contains("Not connected"),
        "{list}"
    );
    assert!(
        list.contains(&format!("hx-post=\"/credentials/{credential}/connect\"")),
        "{list}"
    );
}

/// Scenario "Name taken": no discovery request is made and nothing is stored.
#[tokio::test]
async fn a_taken_credential_name_is_refused_at_the_name_without_a_request() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    credential(&app, "linear-oauth").await;

    let response = app
        .post(PAGE, &oauth_form("linear", Uuid::now_v7(), &[]), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("A credential reference named `linear-oauth` already exists.")
            || html.contains("A credential reference named &#96;linear-oauth&#96; already exists."),
        "{html}"
    );
    assert!(html.contains("id=\"name-error\""), "{html}");
    assert!(app.oauth.discover_calls().is_empty());
    assert_eq!(count(&app, "mcp_servers").await, 0);
}

/// A credential ID that is no UUID or that a reference has is refused at the form.
#[tokio::test]
async fn an_invalid_or_taken_credential_id_is_refused_and_nothing_is_stored() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let existing = credential(&app, "key").await;

    for bad in ["not-a-uuid", "", &existing.to_string()] {
        let body = oauth_form("linear", Uuid::nil(), &[("credential_id", bad)]);
        let response = app.post(PAGE, &body, &cookie).await;

        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        assert!(
            text(response)
                .await
                .contains("Start again: open a new form."),
            "{bad}"
        );
    }
    assert_eq!(count(&app, "mcp_servers").await, 0);
    assert!(app.oauth.discover_calls().is_empty());
}

/// Scenarios "Discovery fails", "Authorization server error with an entered server" and
/// "...with automatic registration", and the form texts of the discovery errors: each shows at
/// its field and nothing is stored.
#[tokio::test]
async fn discovery_errors_show_at_their_field_and_store_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let pkce =
        "The authorization server does not support PKCE (S256); Dark Factory can't connect to it.";
    let cases = [
        // (form, failure, field of the error, other field without an error)
        (
            registered_form("linear", Uuid::now_v7(), &[]),
            failure(DiscoveryField::AuthorizationServer, pkce),
            "authorization_server-error",
            "url-error",
        ),
        (
            oauth_form("linear", Uuid::now_v7(), &[]),
            failure(DiscoveryField::AuthorizationServer, pkce),
            "url-error",
            "authorization_server-error",
        ),
        (
            oauth_form("linear", Uuid::now_v7(), &[]),
            failure(
                DiscoveryField::Url,
                "https://mcp.example.com/mcp did not answer within 10 seconds.",
            ),
            "url-error",
            "client_choice-error",
        ),
        (
            oauth_form("linear", Uuid::now_v7(), &[]),
            failure(
                DiscoveryField::Client,
                "The authorization server offers no client registration.",
            ),
            "client_choice-error",
            "url-error",
        ),
    ];
    for (body, failure, shown, hidden) in cases {
        let message = failure.message.clone();
        app.oauth.discover_answers(Err(failure));

        let response = app.post(PAGE, &body, &cookie).await;

        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{message}"
        );
        let html = text(response).await;
        assert!(html.contains(&message), "{html}");
        assert!(html.contains(&format!("id=\"{shown}\"")), "{shown}: {html}");
        assert!(
            !html.contains(&format!("id=\"{hidden}\"")),
            "{hidden}: {html}"
        );
    }
    assert_eq!(count(&app, "mcp_servers").await, 0);
    assert_eq!(count(&app, "credential_refs").await, 0);
}

/// Scenarios "No registration endpoint": the text names the redirect URI of the new credential.
#[tokio::test]
async fn a_server_without_a_registration_endpoint_names_the_redirect_uri_to_register() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    app.oauth.discover_answers(Ok(Discovered {
        resource: URL.into(),
        issuer: AUTH.into(),
        authorization_endpoint: Some(format!("{AUTH}/authorize")),
        token_endpoint: format!("{AUTH}/token"),
        registration_endpoint: None,
        scopes: Vec::new(),
    }));
    let id = Uuid::now_v7();

    let response = app
        .post(PAGE, &oauth_form("linear", id, &[]), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("The authorization server offers no client registration."),
        "{html}"
    );
    assert!(html.contains(&callback(id)), "{html}");
    assert!(html.contains("id=\"client_choice-error\""), "{html}");
    assert_eq!(count(&app, "mcp_servers").await, 0);
}

/// Scenario "Registration returns a client secret": stored sealed with the method of the answer.
#[tokio::test]
async fn a_client_secret_from_the_registration_is_stored_sealed() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    app.oauth.register_answers(Ok(Registered {
        client_id: "reg".into(),
        secret: Some(("s3cr3t".into(), SecretAuth::Basic)),
    }));

    app.post(PAGE, &oauth_form("linear", Uuid::now_v7(), &[]), &cookie)
        .await;

    let (_, credential, _) = server_of(&app, "linear").await;
    let stored = client(&app, credential).await;
    assert_eq!(stored.auth, TokenEndpointAuth::Basic);
    assert!(matches!(stored.secret, StoredSecret::Registered(_)));
    let audit: Vec<String> = sqlx::query_scalar("SELECT details::text FROM audit_log")
        .fetch_all(&app.pool)
        .await
        .unwrap();
    assert!(audit.iter().all(|entry| !entry.contains("s3cr3t")));
}

/// Scenario "Pre-registered confidential client": the entered server is discovered, the secret is
/// stored as its reference, and one the store cannot parse is shown at its field.
#[tokio::test]
async fn a_registered_client_stores_the_secret_reference_and_checks_it() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;

    let bad = app
        .post(
            PAGE,
            &registered_form(
                "linear",
                Uuid::now_v7(),
                &[("mcp_secret_ref_rest", "claude/../token")],
            ),
            &cookie,
        )
        .await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text(bad).await.contains("id=\"mcp_secret_ref_rest-error\""));
    assert!(app.oauth.discover_calls().is_empty());

    let ok = app
        .post(
            PAGE,
            &registered_form("linear", Uuid::now_v7(), &[]),
            &cookie,
        )
        .await;

    assert_eq!(ok.status(), StatusCode::OK);
    let (_, credential, _) = server_of(&app, "linear").await;
    let stored = client(&app, credential).await;
    assert_eq!(
        stored.secret,
        StoredSecret::Reference(SecretRef::parse("k8s://linear-oauth/client-secret").unwrap())
    );
    assert_eq!(stored.client_id, "df-prod");
    assert_eq!(
        app.oauth.discover_calls()[0]
            .authorization_server
            .as_deref(),
        Some(AUTH)
    );
    assert!(app.oauth.register_calls().is_empty());
}

/// Scenarios "Internal OAuth server" and "Internal OAuth server without the switch": the
/// server's switch is the one of every OAuth request.
#[tokio::test]
async fn private_network_of_the_server_decides_the_oauth_requests() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;

    app.post(
        PAGE,
        &oauth_form("wiki", Uuid::now_v7(), &[("private_network", "on")]),
        &cookie,
    )
    .await;
    app.oauth.discover_answers(Err(failure(
        DiscoveryField::Url,
        "https://mcp.example.com/mcp resolves to 10.0.0.5, which is not allowed.",
    )));
    let refused = app
        .post(PAGE, &oauth_form("wiki2", Uuid::now_v7(), &[]), &cookie)
        .await;

    let calls = app.oauth.discover_calls();
    assert!(calls[0].private_network && !calls[1].private_network);
    assert!(app.oauth.register_calls()[0].private_network);
    let (_, credential, _) = server_of(&app, "wiki").await;
    assert!(!client(&app, credential).await.block_private_addresses);
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text(refused).await.contains("id=\"url-error\""));
    assert_eq!(count(&app, "mcp_servers").await, 1);
}

// -- edit ----------------------------------------------------------------------------------------

/// Scenarios "Other scopes" and "New host": discovery runs again, the client is replaced and the
/// grant is deleted.
#[tokio::test]
async fn other_scopes_or_another_host_run_discovery_again_and_delete_the_grant() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    app.oauth.connect_without_account(credential).await;
    assert!(has_grant(&app, credential).await);

    let response = app
        .post(
            &format!("{PAGE}/{server}"),
            &oauth_form("linear", credential, &[("mcp_scopes", "read write")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(app.oauth.discover_calls().len(), 1);
    assert!(!has_grant(&app, credential).await);
    assert_eq!(client(&app, credential).await.scopes, ["read", "write"]);
    assert!(
        !text(app.get("/tasks", &cookie).await)
            .await
            .contains("role=\"alert\"")
    );

    let new_url = "https://mcp2.example.com/mcp";
    app.oauth.discover_answers(Ok(Discovered {
        resource: new_url.into(),
        issuer: AUTH.into(),
        authorization_endpoint: Some(format!("{AUTH}/authorize")),
        token_endpoint: format!("{AUTH}/token"),
        registration_endpoint: Some(format!("{AUTH}/register")),
        scopes: Vec::new(),
    }));
    app.oauth.connect_without_account(credential).await;
    app.post(
        &format!("{PAGE}/{server}"),
        &oauth_form("linear", credential, &[("url", new_url)]),
        &cookie,
    )
    .await;

    assert_eq!(app.oauth.discover_calls().len(), 2);
    assert_eq!(
        client(&app, credential).await.resource.as_deref(),
        Some(new_url)
    );
    assert!(!has_grant(&app, credential).await);
}

/// Scenarios "Query parameter added" and "Only the client secret reference": no discovery, the
/// grant stays; the switch is written to the client.
#[tokio::test]
async fn a_query_a_secret_reference_or_the_switch_make_no_request_and_keep_the_grant() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server_with(&app, "linear", URL, AUTH, |client| {
        client.registered_automatically = false;
        client.auth = TokenEndpointAuth::Basic;
        client.secret = df_db::catalog::McpClientSecret::Reference(
            SecretRef::parse("k8s://old/secret").unwrap(),
        );
        client.client_id = "df-prod".into();
    })
    .await;
    app.oauth.connect_without_account(credential).await;
    let generation = client(&app, credential).await.generation;
    let with_query = format!("{URL}?team=core");

    let response = app
        .post(
            &format!("{PAGE}/{server}"),
            &registered_form(
                "linear",
                credential,
                &[
                    ("url", &with_query),
                    ("mcp_secret_ref_rest", "new/secret"),
                    ("private_network", "on"),
                ],
            ),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.oauth.discover_calls().is_empty());
    assert!(has_grant(&app, credential).await);
    let stored = client(&app, credential).await;
    assert_eq!(stored.generation, generation);
    assert_eq!(
        stored.secret,
        StoredSecret::Reference(SecretRef::parse("k8s://new/secret").unwrap())
    );
    assert!(
        !stored.block_private_addresses,
        "the switch covers the OAuth requests"
    );
    let url: String = sqlx::query_scalar("SELECT url FROM mcp_servers WHERE name = 'linear'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(url, with_query);
}

/// Scenario "Client missing": a save without a change discovers and registers.
#[tokio::test]
async fn a_server_whose_credential_has_no_client_discovers_on_the_next_save() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    sqlx::query("DELETE FROM oauth_clients")
        .execute(&app.pool)
        .await
        .unwrap();

    let response = app
        .post(
            &format!("{PAGE}/{server}"),
            &oauth_form("linear", credential, &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(app.oauth.discover_calls().len(), 1);
    assert_eq!(app.oauth.register_calls().len(), 1);
    assert_eq!(
        client(&app, credential).await.client_id,
        "registered-client"
    );
}

/// Scenarios "Switch to a token" and "Delete an OAuth server" through the pages.
#[tokio::test]
async fn switching_to_a_token_or_deleting_the_server_deletes_the_owned_credential() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let key = credential(&app, "linear-key").await;
    let (server, credential_id) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    app.oauth.connect_without_account(credential_id).await;

    let switched = app
        .post(
            &format!("{PAGE}/{server}"),
            &form(&[
                ("name", "linear"),
                ("url", URL),
                ("auth", "token"),
                ("credential_ref_id", &key.to_string()),
                ("scheme", "bearer"),
            ]),
            &cookie,
        )
        .await;

    assert_eq!(switched.status(), StatusCode::OK);
    assert_eq!(count(&app, "oauth_clients").await, 0);
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM credential_refs")
        .fetch_all(&app.pool)
        .await
        .unwrap();
    assert_eq!(names, ["linear-key"]);

    let (other, other_credential) = owned_mcp_server(&app, "notion", URL, AUTH).await;
    let deleted = app.delete(&format!("{PAGE}/{other}"), &cookie).await;
    assert_eq!(deleted.status(), StatusCode::OK);
    let exists: bool = sqlx::query_scalar("SELECT count(*) > 0 FROM credential_refs WHERE id = $1")
        .bind(other_credential)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(!exists);
}

// -- client credentials --------------------------------------------------------------------------

/// Scenarios "Create with client credentials" and "No sign-in requirements": the first token is
/// requested with the entered client, and the credential shows "Connected".
#[tokio::test]
async fn a_client_credentials_save_requests_a_token_and_stores_the_grant() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    app.oauth.discover_answers(Ok(Discovered {
        resource: URL.into(),
        issuer: AUTH.into(),
        authorization_endpoint: None,
        token_endpoint: format!("{AUTH}/token"),
        registration_endpoint: None,
        scopes: vec!["tools:call".into()],
    }));

    let response = app
        .post(
            PAGE,
            &client_credentials_form("agw", Uuid::now_v7(), &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let call = &app.oauth.first_token_calls()[0];
    assert_eq!(
        (call.client_id.as_str(), call.auth, call.resource.as_str()),
        ("dark-factory", SecretAuth::Basic, URL)
    );
    assert_eq!(call.scopes, ["tools:call"]);
    let (_, credential, _) = server_of(&app, "agw").await;
    assert!(has_grant(&app, credential).await);
    let page = text(
        app.get(&format!("/credentials/{credential}"), &cookie)
            .await,
    )
    .await;
    assert!(page.contains("Connected"), "{page}");
    assert!(
        !page.contains(">Connect<") && !page.contains("Disconnect"),
        "{page}"
    );
}

/// Scenario "First token refused": shown once below the client fields, nothing stored.
#[tokio::test]
async fn a_refused_first_token_is_shown_once_with_the_border_on_both_fields() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    app.oauth.first_token_answers(Err(ConnectError::Exchange(
        "The authorization server refused the client credentials (invalid_client).".into(),
    )));

    let response = app
        .post(
            PAGE,
            &client_credentials_form("agw", Uuid::now_v7(), &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert_eq!(
        html.matches("refused the client credentials (invalid_client)")
            .count(),
        1,
        "{html}"
    );
    assert!(
        tag_of(&html, "id=\"mcp_client_id\"").contains("aria-invalid=\"true\""),
        "{html}"
    );
    assert!(
        tag_of(&html, "id=\"mcp_secret_ref_rest\"").contains("aria-invalid=\"true\""),
        "{html}"
    );
    assert_eq!(count(&app, "mcp_servers").await, 0);
}

/// Scenarios "Save again after a refusal", "Page after a refusal" and "Alert link".
#[tokio::test]
async fn saving_a_refused_client_credentials_server_again_clears_the_mark_and_the_page_offers_the_edit()
 {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server_with(&app, "agw", URL, AUTH, |client| {
        client.authorization_endpoint = None;
        client.grant_type = df_db::oauth_clients::GrantType::ClientCredentials;
        client.auth = TokenEndpointAuth::Basic;
        client.secret = df_db::catalog::McpClientSecret::Reference(
            SecretRef::parse("k8s://agw-oauth/secret").unwrap(),
        );
        client.registered_automatically = false;
        client.client_id = "dark-factory".into();
        client.scopes = vec!["tools:call".into()];
    })
    .await;
    let mut conn = app.pool.acquire().await.unwrap();
    df_db::catalog::mark_authorization_needed(
        &mut conn,
        credential,
        AuthorizationNeededReason::ClientRejected,
        jiff::Timestamp::now(),
    )
    .await
    .unwrap();
    drop(conn);
    let page = text(
        app.get(&format!("/credentials/{credential}"), &cookie)
            .await,
    )
    .await;
    assert!(
        page.contains("Edit and save the MCP server to request a new token"),
        "{page}"
    );
    assert!(
        page.contains(">Edit MCP server<") || page.contains("Edit MCP server</span>"),
        "{page}"
    );
    for absent in ["Connect again", ">Disconnect<", ">Redirect URI<"] {
        assert!(!page.contains(absent), "{absent} in {page}");
    }
    let board = text(app.get("/tasks", &cookie).await).await;
    assert!(
        board.contains("agw-oauth") && board.contains("Open credential"),
        "{board}"
    );
    let version: i64 = sqlx::query_scalar("SELECT config_version FROM mcp_servers WHERE id = $1")
        .bind(server)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let response = app
        .post(
            &format!("{PAGE}/{server}"),
            &client_credentials_form("agw", credential, &[]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(has_grant(&app, credential).await);
    let marked: bool = sqlx::query_scalar(
        "SELECT authorization_needed_since IS NOT NULL FROM credential_refs WHERE id = $1",
    )
    .bind(credential)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(!marked);
    let after: i64 = sqlx::query_scalar("SELECT config_version FROM mcp_servers WHERE id = $1")
        .bind(server)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(after > version);
}

// -- connection state ----------------------------------------------------------------------------

/// Scenarios "Authorization needed" and "Connected and not connected rows": the buttons post to
/// the connect with the page as `return_to`.
#[tokio::test]
async fn the_list_shows_the_state_of_each_credential_with_connect_buttons_that_return_to_the_list()
{
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (_, linear) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    let (_, notion) = owned_mcp_server(&app, "notion", URL, AUTH).await;
    let (_, sentry) = owned_mcp_server(&app, "sentry", URL, AUTH).await;
    app.oauth.connect_without_account(linear).await;
    mark_needs_authorization(&app.pool, linear).await;
    app.oauth.connect_without_account(notion).await;

    let html = text(app.get(PAGE, &cookie).await).await;

    let row = |name: &str| {
        let from = html.find(&format!("Edit MCP server {name}")).unwrap();
        let rest = &html[from..];
        rest[..rest.find("</tr>").unwrap()].to_owned()
    };
    let linear_row = row("linear");
    assert!(
        linear_row.contains(">Authorization needed<"),
        "{linear_row}"
    );
    assert!(
        linear_row.contains(&format!("hx-post=\"/credentials/{linear}/connect\""))
            && linear_row.contains("hx-vals=\"{&quot;return_to&quot;:&quot;/mcp-servers&quot;}\"")
            && linear_row.contains(">Connect again</button>"),
        "{linear_row}"
    );
    let notion_row = row("notion");
    assert!(
        notion_row.contains(">Connected<")
            && !notion_row.contains("<button type=\"button\" hx-post"),
        "{notion_row}"
    );
    let sentry_row = row("sentry");
    assert!(
        sentry_row.contains(">Not connected<")
            && sentry_row.contains(&format!("hx-post=\"/credentials/{sentry}/connect\""))
            && sentry_row.contains(">Connect</button>"),
        "{sentry_row}"
    );
}

/// Scenarios "State in the server form" and "Other states in the server form".
#[tokio::test]
async fn the_server_form_shows_the_state_below_authentication() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server(&app, "linear", URL, AUTH).await;
    let form_at = || format!("{PAGE}/{server}");
    let state_of = |html: &str| {
        let state = &html[html.find("id=\"credential-state\"").unwrap()..];
        state[..state.find("</p>").unwrap()].to_owned()
    };

    let not_connected = state_of(&text(app.get_htmx(&form_at(), &cookie).await).await);
    assert!(
        not_connected.contains("Not connected")
            && not_connected.contains(&format!("hx-post=\"/credentials/{credential}/connect\""))
            && not_connected.contains("&quot;return_to&quot;:&quot;/mcp-servers&quot;"),
        "the form's connect returns to the list: {not_connected}"
    );
    let html = text(app.get_htmx(&form_at(), &cookie).await).await;
    let radios = html.find(">Authentication</legend>").unwrap();
    assert!(radios < html.find("id=\"credential-state\"").unwrap());

    app.oauth.connect_without_account(credential).await;
    let connected = state_of(&text(app.get_htmx(&form_at(), &cookie).await).await);
    assert!(
        connected.contains("Connected")
            && connected.contains(&format!("href=\"/credentials/{credential}\"")),
        "{connected}"
    );

    mark_needs_authorization(&app.pool, credential).await;
    let needed = state_of(&text(app.get_htmx(&form_at(), &cookie).await).await);
    assert!(
        needed.contains(">Authorization needed<") && needed.contains(">Connect again</button>"),
        "{needed}"
    );
}

/// "Other states in the server form": client credentials link "Open credential".
#[tokio::test]
async fn a_refused_client_credentials_server_links_open_credential_in_the_list_and_the_form() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let (server, credential) = owned_mcp_server_with(&app, "agw", URL, AUTH, |client| {
        client.authorization_endpoint = None;
        client.grant_type = df_db::oauth_clients::GrantType::ClientCredentials;
        client.auth = TokenEndpointAuth::Basic;
        client.secret =
            df_db::catalog::McpClientSecret::Reference(SecretRef::parse("k8s://a/b").unwrap());
    })
    .await;
    mark_needs_authorization(&app.pool, credential).await;

    let form_html = text(app.get_htmx(&format!("{PAGE}/{server}"), &cookie).await).await;
    let list = text(app.get(PAGE, &cookie).await).await;

    for html in [form_html, list] {
        assert!(html.contains(">Authorization needed<"), "{html}");
        assert!(html.contains(">Open credential</a>"), "{html}");
        assert!(!html.contains(">Connect again</button>"), "{html}");
    }
}
