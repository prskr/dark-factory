//! Forgejo OAuth applications in the credential form, the credentials list, the credential's page
//! and the pickers (`specs/configuration-management`, `specs/forgejo-integration`).

use axum::http::StatusCode;
use df_core::config::HostRoute;
use df_core::routing::{ForgeRoutes, RoutingTable};
use df_core::{CredentialKind, PluginConfig, SecretRef};
use df_db::catalog::{Actor, CredentialRefInput, save_credential_ref};
use uuid::Uuid;

use super::{assert_saved, audit};
use crate::testkit::{
    TestApp, actor, forge_with_api, forgejo_oauth_credential, forgejo_oauth_credential_with, form,
    header_str, mark_needs_authorization, text,
};

const GIT: &str = "https://git.example.org";

async fn app() -> (TestApp, String) {
    let app = TestApp::with_forges(forge_with_api("forgejo", "git.example.org", GIT)).await;
    let cookie = app.login().await;
    (app, cookie)
}

/// The routes of two Forgejo instances.
fn two_forgejos() -> ForgeRoutes {
    let mut config = PluginConfig::new("/plugins/forgejo.wasm");
    config.hosts = ["git.example.org", "codeberg.org"]
        .into_iter()
        .map(|host| HostRoute::Host(host.to_owned()))
        .collect();
    let table = RoutingTable::from_plugins(&std::collections::BTreeMap::from([(
        "forgejo".into(),
        config,
    )]))
    .unwrap();
    ForgeRoutes::new(table, ["forgejo".to_string()])
}

/// The form of a Forgejo OAuth application, `extra` overriding fields.
fn oauth_form(extra: &[(&str, &str)]) -> String {
    let id = Uuid::now_v7().to_string();
    let mut pairs = vec![
        ("credential_id", id.as_str()),
        ("name", "forgejo-app"),
        ("kind", "oauth"),
        ("forgejo_url", GIT),
        ("client_id", "abc"),
        ("secret_ref_rest", "forgejo-oauth/secret"),
    ];
    for (name, value) in extra {
        pairs.retain(|(existing, _)| existing != name);
        pairs.push((name, value));
    }
    form(&pairs)
}

async fn stored_kind(app: &TestApp, id: Uuid) -> String {
    sqlx::query_scalar("SELECT kind FROM credential_refs WHERE id = $1")
        .bind(id)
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

// -- the form ------------------------------------------------------------------------------------

/// Scenario "Fields".
#[tokio::test]
async fn the_form_of_a_forgejo_oauth_application_has_its_fields_in_order_with_their_hints() {
    let (app, cookie) = app().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle} in {html}"))
    };
    let order = [
        "value=\"oauth\"",
        ">Forgejo<",
        "Board members' browsers must reach this Forgejo URL.",
        ">Client ID<",
        "Client secret (optional)",
        "Leave empty for a public client; PKCE protects it.",
        ">Redirect URI<",
        "id=\"redirect-uri\"",
        "Register this URI in the Forgejo application.",
        ">Scopes<",
        "read:user write:repository write:issue",
        "Forgejo limits the token to these scopes.",
    ];
    let positions: Vec<usize> = order.iter().map(|needle| at(needle)).collect();
    assert!(positions.windows(2).all(|w| w[0] < w[1]), "{positions:?}");
    // The redirect URI names the ID the form posts back, in full and wrapping in its field.
    let hidden = crate::testkit::tag_around(&html, "name=\"credential_id\"");
    let id = crate::testkit::attribute_value(hidden, "value").expect("the ID");
    let uri = &html[html.find("id=\"redirect-uri\"").unwrap()..];
    assert!(
        uri.contains(&format!(">https://factory.test/oauth/callback/{id}</div>"))
            && uri[..uri.find("</div>").unwrap()].contains("break-all"),
        "{uri}"
    );
    assert!(html.contains("Forgejo OAuth application"), "{html}");
    assert!(!html.contains("ENABLE_ADDITIONAL_GRANT_SCOPES"), "{html}");
}

/// In a form the copy button is centred on the whole field, which grows when the value wraps; on
/// the credential's page it sits in a box as high as the text line, centred on it.
#[test]
fn the_copy_button_of_a_redirect_uri_is_centred_on_the_field_or_the_text_line() {
    use crate::config_pages::credentials::{UriDisplay, redirect_uri_copy};
    let box_of_button = |display| {
        let html = redirect_uri_copy(
            Some("https://factory.test/oauth/callback/x"),
            maud::html! { span { "uri" } },
            display,
        )
        .into_string();
        let button = html.find("<button").expect("the copy button");
        let open = html[..button].rfind("<div").expect("the box of the button");
        html[open..button].to_owned()
    };

    // The button's box is the row with the field itself.
    let field = box_of_button(UriDisplay::Field);
    assert!(
        field.contains("items-center") && field.contains("<span>uri</span>"),
        "{field}"
    );
    let text = box_of_button(UriDisplay::Text);
    assert!(
        text.contains("h-5") && text.contains("items-center"),
        "{text}"
    );
}

/// Scenario "No Forgejo route".
#[tokio::test]
async fn without_a_forgejo_route_the_form_does_not_offer_the_kind() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    assert!(
        html.contains("value=\"token\"") && !html.contains("value=\"oauth\""),
        "{html}"
    );
}

/// Scenario "Create".
#[tokio::test]
async fn a_new_forgejo_oauth_application_is_stored_without_a_grant_and_audited_without_a_value() {
    let (app, cookie) = app().await;
    let chosen = Uuid::now_v7();

    let response = app
        .post(
            "/credentials",
            &oauth_form(&[("credential_id", &chosen.to_string())]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let location = header_str(&response, "hx-location").to_owned();
    let id: Uuid = location
        .strip_prefix("/credentials/")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        id, chosen,
        "stored with the ID the form's redirect URI named"
    );
    assert_eq!(stored_kind(&app, id).await, "oauth");
    assert!(!has_grant(&app, id).await);
    let page = text(app.get(&location, &cookie).await).await;
    assert!(
        page.contains("Not connected") && page.contains(">Connect<"),
        "{page}"
    );
    let entry = &audit(&app, "credential_ref.create").await[0]["after"];
    assert_eq!(entry["client_id"], "abc");
    assert_eq!(entry["client_secret_ref"], "k8s://forgejo-oauth/secret");
    assert_eq!(entry["issuer"], GIT);
    assert!(
        page.contains(&format!("https://factory.test/oauth/callback/{id}")),
        "{page}"
    );
}

/// Scenario "Create": an ID that is no UUID or that a reference has is refused at the form.
#[tokio::test]
async fn an_invalid_or_existing_credential_id_is_refused_and_nothing_is_stored() {
    let (app, cookie) = app().await;
    let existing = token_credential(&app, "claude-key").await.to_string();

    for bad in ["not-a-uuid", "", existing.as_str()] {
        let response = app
            .post(
                "/credentials",
                &oauth_form(&[("credential_id", bad)]),
                &cookie,
            )
            .await;

        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        assert!(
            text(response)
                .await
                .contains("Start again: open a new form."),
            "{bad}"
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_clients")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

/// Scenario "No OAuth kind in the form": the kind select has no "MCP server OAuth".
#[tokio::test]
async fn the_kind_select_offers_no_mcp_server_oauth() {
    let (app, cookie) = app().await;

    let html = text(app.get_htmx("/credentials/new", &cookie).await).await;

    assert!(
        !html.contains("MCP server OAuth") && !html.contains("mcp-oauth"),
        "{html}"
    );
    assert!(html.contains("Forgejo OAuth application"), "{html}");
}

/// Scenario "Forgejo OAuth to MCP server OAuth": a forged kind value of an edit is refused.
#[tokio::test]
async fn a_forged_mcp_kind_in_the_edit_of_a_forgejo_application_is_refused() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &oauth_form(&[("kind", "mcp-oauth")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Create a new credential reference for another kind."),
    );
    assert_eq!(stored_kind(&app, id).await, "oauth");
}

/// Scenario "Forgejo URL of no route".
#[tokio::test]
async fn a_forgejo_url_of_no_route_is_refused_at_the_field() {
    let (app, cookie) = app().await;

    let response = app
        .post(
            "/credentials",
            &oauth_form(&[("forgejo_url", "https://evil.example.com")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Choose one of the offered Forgejo instances.")
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM credential_refs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

/// Scenario "Missing client ID".
#[tokio::test]
async fn a_missing_client_id_is_refused_at_the_field() {
    let (app, cookie) = app().await;

    let response = app
        .post("/credentials", &oauth_form(&[("client_id", "")]), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Enter the client ID of the Forgejo application.")
    );
}

#[tokio::test]
async fn without_a_client_secret_the_client_is_public() {
    let (app, cookie) = app().await;

    app.post(
        "/credentials",
        &oauth_form(&[("secret_ref_rest", "")]),
        &cookie,
    )
    .await;

    let auth: String = sqlx::query_scalar("SELECT token_endpoint_auth FROM oauth_clients")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(auth, "none");
}

// -- editing -------------------------------------------------------------------------------------

async fn token_credential(app: &TestApp, name: &str) -> Uuid {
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
            kind: CredentialKind::Token {
                secret_ref: SecretRef::parse("k8s://forgejo/token").unwrap(),
            },
        },
    )
    .await
    .unwrap()
    .id
    .as_uuid()
}

/// Scenario "Token to OAuth".
#[tokio::test]
async fn a_token_reference_cannot_become_an_oauth_application() {
    let (app, cookie) = app().await;
    let id = token_credential(&app, "forgejo-bot").await;

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &oauth_form(&[("name", "forgejo-bot")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Create a new credential reference for another kind.")
    );
    assert_eq!(stored_kind(&app, id).await, "token");
}

#[tokio::test]
async fn an_oauth_reference_cannot_be_saved_as_another_kind() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &form(&[
                ("name", "forgejo-app"),
                ("kind", "token"),
                ("secret_ref_rest", "docs/token"),
            ]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Create a new credential reference for another kind.")
    );
    assert_eq!(stored_kind(&app, id).await, "oauth");
}

#[tokio::test]
async fn the_edit_form_of_an_oauth_application_shows_its_values_and_the_kind_as_text() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential_with(
        &app.pool,
        "forgejo-app",
        GIT,
        "abc",
        Some("k8s://forgejo-oauth/secret"),
    )
    .await;

    let html = text(
        app.get_htmx(&format!("/credentials/{id}/edit"), &cookie)
            .await,
    )
    .await;

    assert!(
        html.contains("value=\"abc\"") && html.contains("forgejo-oauth/secret"),
        "{html}"
    );
    assert!(
        html.contains("type=\"hidden\" name=\"kind\" value=\"oauth\""),
        "{html}"
    );
    assert!(!html.contains("<select id=\"kind\""), "{html}");
}

/// Scenario "New client ID".
#[tokio::test]
async fn a_new_client_id_deletes_the_grant_and_shows_not_connected_without_an_alert() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    app.oauth.connect(id, "df-bot").await;
    mark_needs_authorization(&app.pool, id).await;
    assert!(has_grant(&app, id).await);

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &oauth_form(&[("client_id", "other"), ("secret_ref_rest", "")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!has_grant(&app, id).await);
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(page.contains("Not connected"), "{page}");
    assert!(!page.contains("needs authorization"), "{page}");
}

/// Scenario "New client secret reference".
#[tokio::test]
async fn a_new_client_secret_reference_keeps_the_grant_and_the_account() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential_with(
        &app.pool,
        "forgejo-app",
        GIT,
        "abc",
        Some("k8s://forgejo-oauth/secret"),
    )
    .await;
    app.oauth.connect(id, "df-bot").await;

    app.post(
        &format!("/credentials/{id}"),
        &oauth_form(&[("secret_ref_rest", "forgejo-oauth/new")]),
        &cookie,
    )
    .await;

    assert!(has_grant(&app, id).await);
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;
    assert!(
        page.contains("Connected as") && page.contains("df-bot"),
        "{page}"
    );
}

/// Scenario "Forgejo instance change while a project uses it".
#[tokio::test]
async fn changing_the_forgejo_instance_is_refused_while_a_project_is_on_another_forge() {
    let app = TestApp::with_forges(two_forgejos()).await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", "https://git.example.org").await;
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, forge_credential_id)
         VALUES (gen_random_uuid(), 'WEB', 'web', 'https://git.example.org/o/r.git', 'img:latest', $1)",
    )
    .bind(id)
    .execute(&app.pool)
    .await
    .unwrap();

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &oauth_form(&[("forgejo_url", "https://codeberg.org")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("Project `WEB` is on another forge.")
    );
    let issuer: String = sqlx::query_scalar("SELECT issuer FROM oauth_clients")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(issuer, "https://git.example.org");
}

// -- the list and the credential's page ----------------------------------------------------------

/// Scenario "Connected row".
#[tokio::test]
async fn the_row_of_a_connected_credential_shows_the_chip_the_host_and_the_account() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    app.oauth.connect(id, "df-bot").await;

    let html = text(app.get("/credentials", &cookie).await).await;

    assert!(
        html.contains("<span class=\"min-w-0 break-words\">forgejo-app</span>"),
        "{html}"
    );
    assert!(html.contains(">OAuth</span>"), "{html}");
    assert!(html.contains("git.example.org"), "{html}");
    assert!(html.contains("Connected as df-bot"), "{html}");
    assert!(
        html.contains(&format!("href=\"/credentials/{id}\"")),
        "{html}"
    );
    assert!(!html.contains(&format!("/credentials/{id}/edit")), "{html}");
}

/// Scenario "Authorization needed row".
#[tokio::test]
async fn the_row_of_a_lost_grant_has_a_chip_in_the_failed_tone_and_its_page_the_reason() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;
    mark_needs_authorization(&app.pool, id).await;

    let list = text(app.get("/credentials", &cookie).await).await;
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;

    assert!(
        list.contains("bg-status-failed-bg text-status-failed-fg\">Authorization needed</span>"),
        "{list}"
    );
    assert!(page.contains("Authorization needed since"), "{page}");
    assert!(page.contains("the refresh token was rejected."), "{page}");
    assert!(page.contains("text-failed"), "{page}");
    assert!(
        page.contains(">Connect again</button>") && page.contains(">Disconnect</button>"),
        "{page}"
    );
}

/// Scenario "Not connected row".
#[tokio::test]
async fn the_row_and_page_of_a_credential_without_grant_say_not_connected() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-new", GIT).await;

    let list = text(app.get("/credentials", &cookie).await).await;
    let page = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;

    assert!(list.contains("Not connected"), "{list}");
    assert!(
        page.contains("Not connected") && page.contains(">Connect</button>"),
        "{page}"
    );
    assert!(
        page.contains("hx-target=\"#connect-refusal\"") && page.contains("id=\"connect-refusal\""),
        "a refused connect shows its text in place: {page}"
    );
    assert!(
        !page.contains("role=\"alert\""),
        "no empty alert region: {page}"
    );
    assert!(!page.contains("Disconnect</button>"), "{page}");
}

/// Scenario "Connected page" and "Disconnect confirmation".
#[tokio::test]
async fn the_page_of_a_connected_credential_has_the_connection_and_its_settings() {
    let (app, cookie) = app().await;
    let id = forgejo_oauth_credential_with(
        &app.pool,
        "forgejo-app",
        GIT,
        "abc",
        Some("k8s://forgejo-oauth/secret"),
    )
    .await;
    app.oauth.connect(id, "df-bot").await;

    let html = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;

    for expected in [
        "Forgejo OAuth application",
        ">Edit<",
        "Connection",
        "Connected as ",
        "df-bot",
        " · token valid until ",
        ">Connect again</button>",
        ">Disconnect</button>",
        "Settings",
        ">Forgejo<",
        ">Client ID<",
        "k8s://forgejo-oauth/secret",
        "https://factory.test/oauth/callback",
        "read:user write:repository write:issue",
        "Disconnect forgejo-app?",
        "Dark Factory forgets the token. Projects that use forgejo-app cannot reach Forgejo until someone connects it again.",
        "To revoke it, remove the application under Settings → Applications of the account in Forgejo.",
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    // The expiry names the day as well, so a token valid for days is not read as today.
    let until =
        &html[html.find(" · token valid until ").unwrap() + " · token valid until ".len()..];
    let until = &until[..until.find('<').unwrap()];
    assert!(
        jiff::fmt::strtime::BrokenDownTime::parse("%d %b, %H:%M", until).is_ok(),
        "{until}"
    );
    assert!(
        !html.contains("gto_connected") && !html.contains("$xchacha20poly1305$"),
        "{html}"
    );
}

#[tokio::test]
async fn the_page_of_a_token_reference_shows_its_values_and_the_edit_button() {
    let (app, cookie) = app().await;
    let id = token_credential(&app, "forgejo-bot").await;

    let html = text(app.get(&format!("/credentials/{id}"), &cookie).await).await;

    assert!(
        html.contains("forgejo-bot") && html.contains("k8s://forgejo/token"),
        "{html}"
    );
    assert!(html.contains(">Edit<"), "{html}");
    assert!(!html.contains("Connection"), "{html}");
}

#[tokio::test]
async fn the_page_of_a_missing_credential_is_not_found() {
    let (app, cookie) = app().await;

    let response = app
        .get(&format!("/credentials/{}", Uuid::now_v7()), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// A save from the list closes the modal with the list; kept for token references.
#[tokio::test]
async fn saving_a_token_reference_from_the_list_still_answers_with_the_list() {
    let (app, cookie) = app().await;
    let id = token_credential(&app, "forgejo-bot").await;

    let response = app
        .post(
            &format!("/credentials/{id}"),
            &form(&[
                ("name", "forgejo-bot"),
                ("kind", "token"),
                ("secret_ref_rest", "forgejo/token"),
            ]),
            &cookie,
        )
        .await;

    assert_saved(&response);
}

// -- the pickers ---------------------------------------------------------------------------------

/// A new-project form for `repo` with forge credential `credential`.
fn project_with_credential(repo: &str, credential: Uuid) -> String {
    form(&[
        ("key", "WEB"),
        ("name", "web"),
        ("repo_url", repo),
        ("issue_tracker_url", ""),
        ("image", "ghcr.io/example/sandbox:1"),
        ("base_branch", "main"),
        ("adapter_command", ""),
        ("forge_credential_id", &credential.to_string()),
        ("webhook_wake", "members"),
    ])
}

/// Scenario "Picker on the matching forge".
#[tokio::test]
async fn the_forge_credential_picker_offers_an_oauth_reference_on_the_matching_forge_only() {
    let app = TestApp::with_forges(two_forgejos()).await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", "https://git.example.org").await;
    let created = app
        .post(
            "/projects",
            &project_with_credential("https://git.example.org/o/r.git", id),
            &cookie,
        )
        .await;
    assert_eq!(created.status(), StatusCode::OK);

    let own = text(app.get("/projects/WEB", &cookie).await).await;
    sqlx::query(
        "UPDATE projects SET repo_url = 'https://codeberg.org/o/r.git', forge_credential_id = NULL",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    let other = text(app.get("/projects/WEB", &cookie).await).await;

    assert!(own.contains(">forgejo-app</option>"), "{own}");
    assert!(!other.contains(">forgejo-app</option>"), "{other}");
}

/// Scenario "Forged submission for another forge".
#[tokio::test]
async fn a_project_on_another_forge_cannot_use_an_oauth_reference() {
    let app = TestApp::with_forges(two_forgejos()).await;
    let cookie = app.login().await;
    let id = forgejo_oauth_credential(&app.pool, "forgejo-app", "https://git.example.org").await;

    let response = app
        .post(
            "/projects",
            &project_with_credential("https://codeberg.org/o/r.git", id),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("This credential belongs to another forge.")
    );
    let projects: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(projects, 0);
}

/// Scenario "MCP credential as forge credential": an MCP server OAuth credential whose
/// authorization server is the API URL of the project's Forgejo route is not a forge credential.
#[tokio::test]
async fn a_project_cannot_use_an_mcp_server_oauth_credential_as_its_forge_credential() {
    let app = TestApp::with_forges(two_forgejos()).await;
    let cookie = app.login().await;
    let id = crate::testkit::mcp_oauth_credential(
        &app.pool,
        "forgejo-mcp-oauth",
        "https://git.example.org",
        "https://mcp.example.com/mcp",
    )
    .await;

    let response = app
        .post(
            "/projects",
            &project_with_credential("https://git.example.org/o/r.git", id),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        text(response)
            .await
            .contains("This credential belongs to another forge.")
    );
    let projects: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(projects, 0);
}

/// Scenario "Not for model providers" and MCP servers.
#[tokio::test]
async fn model_provider_and_mcp_server_pickers_do_not_offer_an_oauth_reference() {
    let (app, cookie) = app().await;
    forgejo_oauth_credential(&app.pool, "forgejo-app", GIT).await;

    for uri in ["/model-providers/new", "/mcp-servers/new"] {
        let html = text(app.get_htmx(uri, &cookie).await).await;
        assert!(!html.contains("forgejo-app"), "{uri}: {html}");
    }
}
