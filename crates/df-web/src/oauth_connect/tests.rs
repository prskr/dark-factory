//! The connect routes (`specs/oauth-connect`, `specs/forgejo-integration`): the checks of the
//! callback, the pages and the audit.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use df_core::oauth_connect::ConnectError;
use uuid::Uuid;

use super::AccountError;
use crate::testkit::{
    TestApp, forge_with_api, forgejo_oauth_credential, header_str, mark_needs_authorization,
    mcp_oauth_credential, owned_mcp_server, text,
};

const GIT: &str = "https://git.example.org";
/// The redirect URI of credential reference `id` (ADR-0071).
fn callback(id: Uuid) -> String {
    format!("https://factory.test/oauth/callback/{id}")
}

async fn app() -> TestApp {
    TestApp::with_forges(forge_with_api("forgejo", "git.example.org", GIT)).await
}

/// Starts the connect of `id` and returns the `state` of the authorization URL.
async fn start(app: &TestApp, cookie: &str, id: Uuid) -> String {
    let (_url, state) = start_with_url(app, cookie, id).await;
    state
}

async fn start_with_url(app: &TestApp, cookie: &str, id: Uuid) -> (url::Url, String) {
    let response = app
        .post(&format!("/credentials/{id}/connect"), "", cookie)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let location = header_str(&response, "hx-redirect").to_owned();
    let url = url::Url::parse(&location).expect("an authorization URL");
    let state = state_of(&url);
    (url, state)
}

/// The `state` of an authorization URL.
fn state_of(url: &url::Url) -> String {
    url.query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .expect("state")
}

fn callback_uri(id: Uuid, query: &[(&str, &str)]) -> String {
    let pairs: Vec<String> = query
        .iter()
        .map(|(k, v)| {
            format!(
                "{k}={}",
                url::form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>()
            )
        })
        .collect();
    format!("/oauth/callback/{id}?{}", pairs.join("&"))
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

async fn account(app: &TestApp, id: Uuid) -> Option<String> {
    sqlx::query_scalar(
        "SELECT g.account FROM oauth_grants g JOIN oauth_clients c ON c.id = g.oauth_client_id
         WHERE c.credential_ref_id = $1",
    )
    .bind(id)
    .fetch_one(&app.pool)
    .await
    .unwrap()
}

/// A page's text with the status.
async fn page(response: axum::http::Response<Body>) -> (StatusCode, String) {
    (response.status(), text(response).await)
}

// -- start ---------------------------------------------------------------------------------------

/// Scenarios "Start" and "Consent page on the route URL".
#[tokio::test]
async fn connect_sends_the_browser_to_the_authorization_endpoint_of_the_route() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;

    let (url, state) = start_with_url(&app, &cookie, id).await;

    assert_eq!(
        format!("{}{}", url.origin().ascii_serialization(), url.path()),
        "https://git.example.org/login/oauth/authorize"
    );
    let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "abc");
    assert_eq!(q["redirect_uri"], callback(id));
    assert_eq!(q["scope"], "read:user write:repository write:issue");
    assert_eq!(q["state"], state);
}

/// Scenario "Plain-HTTP authorization endpoint" (web side).
#[tokio::test]
async fn connect_to_a_plain_http_endpoint_is_refused_naming_the_setting_without_a_redirect() {
    let app = TestApp::with_forges(forge_with_api(
        "forgejo",
        "git.example.org",
        "https://git.example.org",
    ))
    .await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    sqlx::query("UPDATE oauth_clients SET authorization_endpoint = 'http://git.example.org/login/oauth/authorize'")
        .execute(&app.pool)
        .await
        .unwrap();

    let response = app
        .post(&format!("/credentials/{id}/connect"), "", &cookie)
        .await;

    assert!(response.headers().get("hx-redirect").is_none());
    let (status, body) = page(response).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains("network.allowPlainHttp"), "{body}");
    assert!(
        !body.contains("<html"),
        "the text only, shown in place: {body}"
    );
    assert!(
        body.contains("role=\"alert\""),
        "announced as an alert: {body}"
    );
}

/// Scenario "Forge route removed".
#[tokio::test]
async fn connect_after_the_forgejo_route_was_removed_is_refused() {
    let app = TestApp::with_forges(forge_with_api(
        "forgejo",
        "other.example.org",
        "https://other.example.org",
    ))
    .await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;

    let response = app
        .post(&format!("/credentials/{id}/connect"), "", &cookie)
        .await;

    assert!(response.headers().get("hx-redirect").is_none());
    let (_status, body) = page(response).await;
    assert!(
        body.contains("No Forgejo route has this URL any more."),
        "{body}"
    );
}

// -- callback ------------------------------------------------------------------------------------

/// Scenario "Callback without a session".
#[tokio::test]
async fn a_callback_without_a_session_goes_to_the_login_and_makes_no_token_request() {
    let app = app().await;
    let id = Uuid::now_v7();

    let response = app
        .send(
            Request::get(callback_uri(id, &[("code", "x"), ("state", "y")]))
                .body(Body::empty())
                .unwrap(),
        )
        .await;

    assert!(response.status().is_redirection());
    assert!(header_str(&response, "location").starts_with("/login"));
    assert!(app.oauth.exchange_calls().is_empty());
}

/// Scenarios "Successful exchange", "Bot account" and "Audit of a connect".
#[tokio::test]
async fn a_valid_callback_stores_the_grant_with_the_account_and_returns_to_the_credential() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    mark_needs_authorization(&app.pool, id).await;
    let state = start(&app, &cookie, id).await;

    let response = app
        .get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        header_str(&response, "location"),
        format!("/credentials/{id}")
    );
    assert!(has_grant(&app, id).await);
    assert_eq!(account(&app, id).await.as_deref(), Some("df-bot"));
    let call = &app.oauth.exchange_calls()[0];
    assert_eq!(
        (call.code.as_str(), call.redirect_uri.as_str()),
        ("good", callback(id).as_str())
    );
    assert_eq!(
        app.oauth.account_calls(),
        ["gto_access"],
        "the account step uses the new token"
    );
    let marked: bool = sqlx::query_scalar(
        "SELECT authorization_needed_since IS NOT NULL FROM credential_refs WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(!marked, "connected again clears the mark");
    let (action, resource, details): (String, String, serde_json::Value) = sqlx::query_as(
        "SELECT action, resource_id, details FROM audit_log WHERE action = 'credential_ref.connect'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(
        (action.as_str(), resource.as_str()),
        ("credential_ref.connect", "forgejo-app")
    );
    assert_eq!(details["account"], "df-bot");
    let details = details.to_string();
    for secret in ["gto_access", "refresh-1", "good", state.as_str()] {
        assert!(!details.contains(secret), "{details}");
    }

    // Following the redirect: the credential's page names the bot, and the toast region says it once.
    let location = header_str(&response, "location").to_owned();
    let page = text(app.get(&location, &cookie).await).await;
    let toasts = &page[page.find("id=\"toasts\"").expect("toast region")..];
    assert!(
        toasts.contains("Connected as df-bot"),
        "toast in the toast region: {toasts}"
    );
    assert!(
        page.contains("<span class=\"font-mono\">df-bot</span>"),
        "the state line names the bot"
    );
    let again = text(app.get(&location, &cookie).await).await;
    let toasts = &again[again.find("id=\"toasts\"").expect("toast region")..];
    assert!(
        !toasts.contains("Connected as df-bot"),
        "the toast shows once"
    );
}

/// Scenarios "Connect from the server list", "Connect from the credential page" and "Forged
/// return path": the grant is stored and the browser returns to a local starting page only.
#[tokio::test]
async fn a_connect_returns_to_the_local_page_it_started_from() {
    let app = app().await;
    let cookie = app.login().await;
    let id = mcp_oauth_credential(&app.pool, "sentry-oauth", MCP_AUTH, MCP).await;
    for (return_to, expected) in [
        ("return_to=%2Fmcp-servers", "/mcp-servers".to_owned()),
        ("", format!("/credentials/{id}")),
        (
            "return_to=https%3A%2F%2Fevil.example%2F",
            format!("/credentials/{id}"),
        ),
        (
            "return_to=%2F%2Fevil.example%2F",
            format!("/credentials/{id}"),
        ),
        ("return_to=%2F%5Cevil.example", format!("/credentials/{id}")),
    ] {
        let response = app
            .post(&format!("/credentials/{id}/connect"), return_to, &cookie)
            .await;
        let url = url::Url::parse(header_str(&response, "hx-redirect")).unwrap();
        let state = url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.into_owned())
            .unwrap();

        let response = app
            .get(
                &callback_uri(id, &[("code", "good"), ("state", &state)]),
                &cookie,
            )
            .await;

        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{return_to}");
        assert_eq!(header_str(&response, "location"), expected, "{return_to}");
    }
}

/// Scenario "Forged callback".
#[tokio::test]
async fn a_callback_with_a_state_the_session_did_not_start_is_refused_without_a_token_request() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    start(&app, &cookie, id).await;

    let (status, body) = page(
        app.get(
            &callback_uri(id, &[("code", "x"), ("state", "forged")]),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("Authorization failed"), "{body}");
    assert!(
        body.contains("The authorization state does not match. Start it again."),
        "{body}"
    );
    assert!(body.contains("href=\"/credentials\"") && body.contains("Back to credentials"));
    assert!(app.oauth.exchange_calls().is_empty());
    assert!(!has_grant(&app, id).await);
}

/// Scenario "Callback used twice".
#[tokio::test]
async fn a_callback_used_twice_says_it_was_already_used_and_keeps_the_grant() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    let uri = callback_uri(id, &[("code", "good"), ("state", &state)]);
    app.get(&uri, &cookie).await;

    let (status, body) = page(app.get(&uri, &cookie).await).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("This authorization was not started here or was already used. Start it again from the credential."),
        "{body}"
    );
    assert_eq!(app.oauth.exchange_calls().len(), 1);
    assert!(has_grant(&app, id).await);
}

/// Scenario "Two callbacks at once".
#[tokio::test]
async fn two_callbacks_at_once_make_one_token_request() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    let uri = callback_uri(id, &[("code", "good"), ("state", &state)]);

    let (first, second) = tokio::join!(app.get(&uri, &cookie), app.get(&uri, &cookie));

    let (a, b) = (page(first).await, page(second).await);
    let used: Vec<_> = [&a, &b]
        .into_iter()
        .filter(|(_, body)| body.contains("was already used"))
        .collect();
    assert_eq!(used.len(), 1, "{a:?} {b:?}");
    assert_eq!(app.oauth.exchange_calls().len(), 1);
}

/// Scenario "Too slow".
#[tokio::test]
async fn a_callback_after_ten_minutes_is_refused_without_a_token_request() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    app.clock.advance(11 * 60);

    let (status, body) = page(
        app.get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("The authorization took too long. Start it again."),
        "{body}"
    );
    assert!(app.oauth.exchange_calls().is_empty());
}

/// Scenarios "Refused" and "Unusual error code".
#[tokio::test]
async fn an_error_callback_shows_fixed_text_and_no_part_of_the_description() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    for (error, shown) in [
        (
            "access_denied",
            "Authorization was refused at the authorization server.",
        ),
        (
            "server_error",
            "The authorization server answered `server_error`.",
        ),
        (
            "Bad<b>Code",
            "The authorization server refused the request.",
        ),
    ] {
        let state = start(&app, &cookie, id).await;

        let (status, body) = page(
            app.get(
                &callback_uri(
                    id,
                    &[
                        ("error", error),
                        ("error_description", "<script>alert(1)</script>"),
                        ("state", &state),
                    ],
                ),
                &cookie,
            )
            .await,
        )
        .await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains(shown), "{body}");
        assert!(
            !body.contains("<script>alert") && !body.contains("alert(1)"),
            "{body}"
        );
    }
    assert!(app.oauth.exchange_calls().is_empty());
}

/// Scenario "Answer of another server".
#[tokio::test]
async fn a_callback_with_another_issuer_is_refused_without_a_token_request() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;

    let (_status, body) = page(
        app.get(
            &callback_uri(
                id,
                &[
                    ("code", "good"),
                    ("state", &state),
                    ("iss", "https://evil.example.com"),
                ],
            ),
            &cookie,
        )
        .await,
    )
    .await;

    assert!(
        body.contains("The answer came from another authorization server. Start it again."),
        "{body}"
    );
    assert!(app.oauth.exchange_calls().is_empty());
}

/// Scenario "No iss parameter from a configured forge".
#[tokio::test]
async fn a_callback_without_iss_from_a_configured_forge_is_exchanged() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;

    let response = app
        .get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(app.oauth.exchange_calls().len(), 1);
}

/// Scenario "No iss parameter from another server": an authorization server that does not send
/// `iss` (Kaneo) is accepted; the per-credential redirect URI defends against the mix-up.
#[tokio::test]
async fn a_callback_without_iss_from_another_server_is_exchanged() {
    let app = app().await;
    let cookie = app.login().await;
    let id = mcp_oauth_credential(&app.pool, "kaneo-oauth", MCP_AUTH, MCP).await;
    let state = start(&app, &cookie, id).await;

    let response = app
        .get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(app.oauth.exchange_calls().len(), 1);
    assert!(has_grant(&app, id).await);
}

/// Scenario "Callback for another credential": the answer arrives at the redirect URI of a
/// credential whose connect the session did not start.
#[tokio::test]
async fn a_callback_at_another_credentials_uri_is_refused_without_a_token_request() {
    let app = app().await;
    let cookie = app.login().await;
    let evil = mcp_oauth_credential(&app.pool, "evil-oauth", "https://evil.example", MCP).await;
    let linear = mcp_oauth_credential(&app.pool, "linear-oauth", MCP_AUTH, MCP).await;
    let state = start(&app, &cookie, evil).await;

    let (status, body) = page(
        app.get(
            &callback_uri(linear, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("This answer belongs to another credential reference. Start it again."),
        "{body}"
    );
    assert!(app.oauth.exchange_calls().is_empty());
    assert!(!has_grant(&app, linear).await && !has_grant(&app, evil).await);
}

/// Scenario "Old callback route".
#[tokio::test]
async fn the_old_callback_route_is_gone() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;

    let response = app
        .get(&format!("/oauth/callback?code=x&state={state}"), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(app.oauth.exchange_calls().is_empty());
}

/// Scenario "Client ID changed meanwhile".
#[tokio::test]
async fn a_callback_after_the_client_id_changed_is_refused_without_a_token_request() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    sqlx::query("UPDATE oauth_clients SET client_id = 'other'")
        .execute(&app.pool)
        .await
        .unwrap();

    let (status, body) = page(
        app.get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        body.contains("The credential changed during the authorization. Start it again."),
        "{body}"
    );
    assert!(app.oauth.exchange_calls().is_empty());
}

/// Scenarios "Credential edited during the exchange" and "Disconnect during a connect" (web side).
#[tokio::test]
async fn a_disconnect_during_the_exchange_stores_no_grant_and_shows_the_409_page() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    app.oauth.disconnect_during_exchange();

    let (status, body) = page(
        app.get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        body.contains("The credential changed during the authorization. Start it again."),
        "{body}"
    );
    assert!(!has_grant(&app, id).await);
    let credential = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(credential.contains("Not connected"), "{credential}");
}

const MCP: &str = "https://mcp.example.com/mcp";
const MCP_AUTH: &str = "https://auth.mcp.example";

/// Scenario "Connect an MCP credential": no forge route, no account, audited.
#[tokio::test]
async fn an_mcp_credential_connects_without_route_or_account() {
    let app = app().await;
    let cookie = app.login().await;
    let id = mcp_oauth_credential(&app.pool, "linear-oauth", MCP_AUTH, MCP).await;
    let (url, state) = start_with_url(&app, &cookie, id).await;
    assert_eq!(url.path(), "/authorize");
    assert_eq!(
        url.query_pairs()
            .find(|(k, _)| k == "resource")
            .map(|(_, v)| v.into_owned()),
        Some(MCP.to_owned())
    );

    let response = app
        .get(
            &callback_uri(
                id,
                &[("code", "good"), ("state", &state), ("iss", MCP_AUTH)],
            ),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(has_grant(&app, id).await);
    assert_eq!(account(&app, id).await, None);
    assert!(app.oauth.account_calls().is_empty(), "no account step");
    let resource = &app.oauth.exchange_calls().len();
    assert_eq!(*resource, 1);
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'credential_ref.connect' AND resource_id = 'linear-oauth'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(audited, 1);
}

/// Scenario "MCP code exchange": the token request carries the resource next to the code and the
/// verifier; scenario "Connect an MCP credential": the toast says "Connected".
#[tokio::test]
async fn the_code_exchange_of_an_mcp_credential_carries_its_resource_and_the_toast_says_connected()
{
    let app = app().await;
    let cookie = app.login().await;
    let id = mcp_oauth_credential(&app.pool, "linear-oauth", MCP_AUTH, MCP).await;
    let (_url, state) = start_with_url(&app, &cookie, id).await;

    let response = app
        .get(
            &callback_uri(
                id,
                &[("code", "good"), ("state", &state), ("iss", MCP_AUTH)],
            ),
            &cookie,
        )
        .await;

    let calls = app.oauth.exchange_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].resource.as_deref(), Some(MCP));
    assert_eq!(calls[0].code, "good");
    assert!(!calls[0].verifier.is_empty());
    let location = header_str(&response, "location").to_owned();
    let page = text(app.get(&location, &cookie).await).await;
    let toasts = &page[page.find("id=\"toasts\"").expect("toast region")..];
    assert!(toasts.contains("Connected"), "{toasts}");
    assert!(!toasts.contains("Connected as"), "{toasts}");
}

/// Scenario "Reconnect with more scopes": the connect raises the `config_version` of the server
/// that uses the credential, so every gateway opens a new upstream session.
#[tokio::test]
async fn connecting_again_raises_the_config_version_of_the_servers_using_the_credential() {
    let app = app().await;
    let cookie = app.login().await;
    let (server_id, id) = owned_mcp_server(&app, "linear", MCP, MCP_AUTH).await;
    let server = df_db::mcp_servers::get_mcp_server(&app.pool, server_id)
        .await
        .unwrap()
        .unwrap();
    let (_url, state) = start_with_url(&app, &cookie, id).await;

    app.get(
        &callback_uri(
            id,
            &[("code", "good"), ("state", &state), ("iss", MCP_AUTH)],
        ),
        &cookie,
    )
    .await;

    let after = df_db::mcp_servers::get_mcp_server(&app.pool, server.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.config_version, server.config_version + 1);
}

/// Scenario "No iss parameter for an MCP credential on a forge host".
#[tokio::test]
async fn an_mcp_credential_without_iss_is_exchanged_at_a_forge_host() {
    let app = app().await;
    let cookie = app.login().await;
    let id = mcp_oauth_credential(&app.pool, "forgejo-mcp-oauth", GIT, MCP).await;
    let state = start(&app, &cookie, id).await;

    let response = app
        .get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(app.oauth.exchange_calls().len(), 1);
    assert!(has_grant(&app, id).await);
}

/// Scenario "Mix-up through a malicious MCP server": the honest server answers at the redirect URI
/// of its own credential while the session's connect is `evil-oauth`'s.
#[tokio::test]
async fn an_honest_servers_answer_at_its_own_credentials_uri_reaches_no_token_endpoint() {
    let app = app().await;
    let cookie = app.login().await;
    let evil = mcp_oauth_credential(&app.pool, "evil-oauth", "https://evil.example", MCP).await;
    let linear = mcp_oauth_credential(&app.pool, "linear-oauth", MCP_AUTH, MCP).await;
    let state = start(&app, &cookie, evil).await;

    let (status, body) = page(
        app.get(
            &callback_uri(
                linear,
                &[("code", "honest"), ("state", &state), ("iss", MCP_AUTH)],
            ),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("This answer belongs to another credential reference. Start it again."),
        "{body}"
    );
    assert!(app.oauth.exchange_calls().is_empty(), "no token request");
    assert!(!has_grant(&app, evil).await && !has_grant(&app, linear).await);
}

/// Scenario "Connect from the server list": the toast says "Connected" on the list the browser
/// lands on, once, and a later credential page does not show it.
#[tokio::test]
async fn the_connected_toast_shows_on_the_server_list_and_not_on_a_later_credential_page() {
    let app = app().await;
    let cookie = app.login_admin().await;
    let (_, id) = owned_mcp_server(&app, "sentry", MCP, MCP_AUTH).await;
    let response = app
        .post(
            &format!("/credentials/{id}/connect"),
            "return_to=%2Fmcp-servers",
            &cookie,
        )
        .await;
    let state = state_of(&url::Url::parse(header_str(&response, "hx-redirect")).unwrap());

    let landed = app
        .get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await;
    assert_eq!(header_str(&landed, "location"), "/mcp-servers");

    let list = text(app.get("/mcp-servers", &cookie).await).await;
    let toasts = &list[list.find("id=\"toasts\"").expect("toast region")..];
    assert!(toasts.contains("Connected"), "{toasts}");
    let credential = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    let toasts = &credential[credential.find("id=\"toasts\"").expect("toast region")..];
    assert!(!toasts.contains("Connected"), "{toasts}");
}

/// Scenario "Issuer with trailing slash" (callback part): `iss` is compared as stored.
#[tokio::test]
async fn an_issuer_with_a_trailing_slash_passes_the_callback_as_written() {
    let app = app().await;
    let cookie = app.login().await;
    let slashed = "https://tenant.idp.example/";
    let id = mcp_oauth_credential(&app.pool, "tenant-oauth", slashed, MCP).await;
    let state = start(&app, &cookie, id).await;

    let response = app
        .get(
            &callback_uri(id, &[("code", "good"), ("state", &state), ("iss", slashed)]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(has_grant(&app, id).await);
}

/// Scenario "Token endpoint refuses the code" (page).
#[tokio::test]
async fn a_refused_code_names_the_status_and_the_error_code() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    app.oauth.exchange_answers(Err(ConnectError::Exchange(
        "the token endpoint answered HTTP 400 (invalid_grant)".into(),
    )));

    let (status, body) = page(
        app.get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("HTTP 400") && body.contains("invalid_grant"),
        "{body}"
    );
    assert!(!has_grant(&app, id).await);
}

/// Scenario "Oversized code" (page text; the protocol refuses it before any request).
#[tokio::test]
async fn an_unusable_code_gets_its_page_text() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    app.oauth.exchange_answers(Err(ConnectError::UnusableCode));

    let (_status, body) = page(
        app.get(
            &callback_uri(id, &[("code", &"x".repeat(5000)), ("state", &state)]),
            &cookie,
        )
        .await,
    )
    .await;

    assert!(
        body.contains("The authorization server sent no usable code."),
        "{body}"
    );
}

/// Scenario "Account not readable".
#[tokio::test]
async fn an_unreadable_account_stores_no_grant_and_shows_the_status_without_forge_text() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    let state = start(&app, &cookie, id).await;
    app.oauth.account_answers(Err(AccountError::Status(403)));

    let (status, body) = page(
        app.get(
            &callback_uri(id, &[("code", "good"), ("state", &state)]),
            &cookie,
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("Dark Factory could not read the account with the new token (HTTP 403). Check that the Forgejo application grants `read:user`, then start again."),
        "{}",
        body.replace("&#96;", "`")
    );
    assert!(!has_grant(&app, id).await);
}

// -- disconnect ----------------------------------------------------------------------------------

/// Scenarios "Disconnect" and "Disconnect ends the alert".
#[tokio::test]
async fn disconnect_deletes_the_grant_and_ends_the_alert() {
    let app = app().await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-old", GIT).await;
    let state = start(&app, &cookie, id).await;
    app.get(
        &callback_uri(id, &[("code", "good"), ("state", &state)]),
        &cookie,
    )
    .await;
    mark_needs_authorization(&app.pool, id).await;

    let response = app
        .post(&format!("/credentials/{id}/disconnect"), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!has_grant(&app, id).await);
    let html = text(app.get("/tasks", &cookie).await).await;
    assert!(!html.contains("role=\"alert\""), "{html}");
    let credential = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(credential.contains("Not connected"), "{credential}");
    assert!(!credential.contains("Authorization needed"), "{credential}");
}
