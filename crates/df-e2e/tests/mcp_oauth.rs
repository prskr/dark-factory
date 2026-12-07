//! OAuth MCP servers through the gateway (`just e2e-local`; `mcp-oauth-servers`,
//! `mcp-oauth-server-form`): an admin creates the MCP server with "OAuth" in the server form and
//! connects it from the server list, the server uses its credential, and a run calls its tool
//! through the gateway. The fake MCP server (`fake-acp-agent --serve-fake-mcp`) is its own
//! authorization server under `/mcp/oauth-<name>`; `oauth-noiss-<name>` has one that sends no RFC
//! 9207 `iss`. Needs the environment of `E2eEnv`, so the tests are ignored by default.

use anyhow::{Context, Result};
use df_core::mcp::McpCallOutcome;
use df_e2e::browser::{assert_no_sideways_scroll, button, button_in};
use df_e2e::fixture::World;
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db, fixture};
use playwright_rs::protocol::{AriaRole, Locator};
use playwright_rs::{Viewport, expect};

/// The tests of this binary share one board session, which holds one started connect.
static CONNECT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The server name of a test: the fake serves OAuth only under `/mcp/oauth-<name>` and answers
/// with that path's last segment, which is the name.
fn server_name(world: &World) -> String {
    world.unique("oauth-m")
}

/// Opens "New MCP server" with the name and URL of the fake's server `server`, "OAuth" and
/// "Private network" (the fake runs on a cluster address).
async fn open_form(world: &World, server: &str) -> Result<Locator> {
    let page = &world.session.page;
    page.goto(&format!("{}/mcp-servers", world.env.base_url), None)
        .await?;
    // The empty list offers the button a second time, below the header's.
    button_in(&page.locator("header"), "New MCP server")
        .click(None)
        .await
        .context("open the New MCP server dialog")?;
    let dialog = page.get_by_role(AriaRole::Dialog, None);
    dialog.get_by_label("Name", true).fill(server, None).await?;
    dialog
        .locator("#url")
        .fill(&data::fake_mcp_url(server), None)
        .await?;
    dialog.get_by_label("OAuth", true).check(None).await?;
    dialog.locator("#private_network").check(None).await?;
    Ok(dialog)
}

/// Saves the form and waits for the server's row in the list.
async fn save_form(world: &World, server: &str) -> Result<Locator> {
    let page = &world.session.page;
    button(page, "Create MCP server")
        .click(None)
        .await
        .context("save the server")?;
    let row = row_of(world, server);
    expect(row.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text(server)
        .await
        .context("the server's row")?;
    Ok(row)
}

/// The row of `server` in the list.
fn row_of(world: &World, server: &str) -> Locator {
    world
        .session
        .page
        .locator(format!("tr:has-text(\"{server}\")"))
}

/// Creates the server `server` with "OAuth" and automatic registration and connects it from the
/// list: the browser follows the fake's authorization endpoint (it approves at once) back to the
/// callback, which returns to the list. One connect at a time (see [`CONNECT`]).
async fn create_and_connect(world: &World, server: &str) -> Result<()> {
    let _one_connect_at_a_time = CONNECT.lock().await;
    open_form(world, server).await?;
    let row = save_form(world, server).await?;
    expect(row.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Not connected")
        .await
        .context("a new server is not connected")?;
    button_in(&row, "Connect")
        .click(None)
        .await
        .context("start the connect")?;
    expect(row_of(world, server))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Connected")
        .await
        .context("the list after the callback shows the server connected")
}

/// A task of the MCP project that calls the tool of `server` twice.
async fn run_task(world: &World, server: &str) -> Result<String> {
    world
        .session
        .create_task(
            &world.env,
            data::MCP_PROJECT_KEY,
            &format!("[mcp] [docs={server}] [other={server}] Use the MCP servers."),
            None,
        )
        .await
}

/// The call records of `key` once there are `count`.
async fn calls(
    world: &World,
    key: &str,
    count: usize,
) -> Result<Vec<(String, String, McpCallOutcome)>> {
    eventually("the MCP call records", RUN_TIMEOUT, || async {
        Ok(Some(db::mcp_calls(&world.pool, key).await?).filter(|calls| calls.len() >= count))
    })
    .await
}

/// Removes what a test created: the server, which takes its credential reference with it.
async fn clean_up(world: &World, server: &str) -> Result<()> {
    db::remove_oauth_mcp_server(&world.pool, server).await
}

async fn transcript_has(world: &World, key: &str, what: &str, text: &str) -> Result<()> {
    eventually(&format!("{what} in the transcript"), UI_TIMEOUT, || async {
        let found = db::transcript_events_containing(&world.pool, key, text).await?;
        Ok((found >= 1).then_some(()))
    })
    .await
}

/// oauth-connect "Connect an MCP credential", mcp-endpoint "Call with OAuth": an admin creates the
/// server with "OAuth", automatic registration and "Private network" on and connects it from the
/// list; the server is enabled for the project in the database, and a run calls its tool through
/// the gateway; the token never reaches the transcript.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_mcp_oauth_server_created_in_the_form_and_connected_serves_a_tool_call() -> Result<()> {
    fixture::run(
        "an_mcp_oauth_server_created_in_the_form_and_connected_serves_a_tool_call",
        |world| async move {
            let server = server_name(&world);
            let result = async {
                create_and_connect(&world, &server).await?;
                db::enable_mcp_server_by_name(&world.pool, &server, data::MCP_PROJECT_KEY).await?;
                let key = run_task(&world, &server).await?;

                let calls = calls(&world, &key, 2).await?;
                assert!(
                    calls.iter().all(|(s, tool, outcome)| s == &server
                        && tool == "whoami"
                        && *outcome == McpCallOutcome::Ok),
                    "{calls:?}"
                );
                let answered =
                    format!("{server} reached; credential line: Authorization: Bearer [redacted]");
                transcript_has(&world, &key, "the answer of the OAuth server", &answered).await?;
                let name = df_db::catalog::owned_credential_name(&server);
                let token = db::oauth_access_token(&world.env, &world.pool, &name).await?;
                assert_eq!(
                    db::transcript_events_containing(&world.pool, &key, &token).await?,
                    0,
                    "the access token never reaches the transcript"
                );
                Ok(())
            }
            .await;
            clean_up(&world, &server).await?;
            result
        },
    )
    .await
}

/// oauth-connect "No issuer in answers" and "No iss parameter from another server": the
/// authorization server of the server sends no `iss` (like Kaneo's), the admin creates the server
/// with "OAuth", connects it from the list, the list returns showing "Connected", and a run calls
/// its tool.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_mcp_server_whose_authorization_server_sends_no_iss_connects() -> Result<()> {
    fixture::run(
        "an_mcp_server_whose_authorization_server_sends_no_iss_connects",
        |world| async move {
            let server = world.unique("oauth-noiss");
            let result = async {
                create_and_connect(&world, &server).await?;
                db::enable_mcp_server_by_name(&world.pool, &server, data::MCP_PROJECT_KEY).await?;
                let key = run_task(&world, &server).await?;

                let calls = calls(&world, &key, 2).await?;
                assert!(
                    calls
                        .iter()
                        .all(|(s, _, outcome)| s == &server && *outcome == McpCallOutcome::Ok),
                    "{calls:?}"
                );
                Ok(())
            }
            .await;
            clean_up(&world, &server).await?;
            result
        },
    )
    .await
}

/// mcp-endpoint "Token revoked at the authorization server": after the fake revoked every access
/// token, the first call is refused (`401`, reported to the control plane), the grant is refreshed,
/// and a later run succeeds. The token is aged so that the control plane refreshes it
/// (`oauth-grants`, "Rejected right after it was obtained").
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_revoked_mcp_oauth_token_is_refreshed_after_the_upstream_rejects_it() -> Result<()> {
    fixture::run(
        "a_revoked_mcp_oauth_token_is_refreshed_after_the_upstream_rejects_it",
        |world| async move {
            let server = server_name(&world);
            let name = df_db::catalog::owned_credential_name(&server);
            let result = async {
                create_and_connect(&world, &server).await?;
                db::enable_mcp_server_by_name(&world.pool, &server, data::MCP_PROJECT_KEY).await?;
                let before = db::oauth_access_token(&world.env, &world.pool, &name).await?;
                db::age_oauth_grant(&world.pool, &name).await?;
                // The browser runs in the cluster: it reaches the fake's `/revoke-all`.
                world
                    .session
                    .evaluate(
                        "revoke every access token of the fake",
                        &format!(
                            "(async () => {{ await fetch('{}/revoke-all', {{ method: 'POST', mode: 'no-cors' }}); return 'sent'; }})()",
                            data::fake_mcp_origin()
                        ),
                    )
                    .await?;

                let first = run_task(&world, &server).await?;
                let first_calls = calls(&world, &first, 1).await?;
                assert_eq!(
                    first_calls[0].2,
                    McpCallOutcome::UpstreamError,
                    "the revoked token is refused: {first_calls:?}"
                );
                transcript_has(
                    &world,
                    &first,
                    "the refusal of the credential",
                    "upstream refused the credential (401); Dark Factory renews it if it can, call again in a minute",
                )
                .await?;
                eventually("a refreshed access token", RUN_TIMEOUT, || async {
                    let now = db::oauth_access_token(&world.env, &world.pool, &name).await?;
                    Ok((now != before).then_some(()))
                })
                .await?;

                let second = run_task(&world, &server).await?;
                let second_calls = calls(&world, &second, 2).await?;
                assert!(
                    second_calls
                        .iter()
                        .all(|(_, _, outcome)| *outcome == McpCallOutcome::Ok),
                    "a later run uses the new token: {second_calls:?}"
                );
                Ok(())
            }
            .await;
            clean_up(&world, &server).await?;
            result
        },
    )
    .await
}

/// mcp-servers "Server not connected during a run": a board member disconnects the credential on
/// its page, a run's call is answered without reaching the upstream, the transcript says a board
/// member must connect it again, and the run view shows `not-authorized`.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_disconnected_mcp_oauth_credential_shows_not_authorized_in_the_run_view() -> Result<()> {
    fixture::run(
        "a_disconnected_mcp_oauth_credential_shows_not_authorized_in_the_run_view",
        |world| async move {
            let server = server_name(&world);
            let result = async {
                create_and_connect(&world, &server).await?;
                db::enable_mcp_server_by_name(&world.pool, &server, data::MCP_PROJECT_KEY).await?;
                let name = df_db::catalog::owned_credential_name(&server);
                let id = db::credential_id(&world.pool, &name).await?;
                let page = &world.session.page;
                page.goto(&format!("{}/credentials/{id}", world.env.base_url), None)
                    .await?;
                button(page, "Disconnect")
                    .click(None)
                    .await
                    .context("open the disconnect dialog")?;
                let dialog = page.get_by_role(AriaRole::Dialog, None);
                button_in(&dialog, "Disconnect")
                    .click(None)
                    .await
                    .context("confirm the disconnect")?;
                expect(page.locator("main"))
                    .with_timeout(UI_TIMEOUT)
                    .to_contain_text("Not connected")
                    .await
                    .context("the credential is not connected after the disconnect")?;

                let key = run_task(&world, &server).await?;
                let calls = calls(&world, &key, 1).await?;
                assert!(
                    calls
                        .iter()
                        .any(|(s, _, outcome)| s == &server
                            && *outcome == McpCallOutcome::NotAuthorized),
                    "{calls:?}"
                );
                transcript_has(
                    &world,
                    &key,
                    "the message about the missing connection",
                    "needs a board member to connect its credential again",
                )
                .await?;
                world.session.open_task(&world.env, &key).await?;
                world.session.open_runs().await?;
                world
                    .session
                    .expect_region_text("#runs", "not-authorized", UI_TIMEOUT)
                    .await?;
                Ok(())
            }
            .await;
            clean_up(&world, &server).await?;
            result
        },
    )
    .await
}

/// oauth-connect "Create with client credentials" and mcp-endpoint "Call with OAuth": an admin
/// saves the server with client credentials (no sign-in), which is connected at once, and a run
/// calls its tool. The fake checks HTTP Basic and the `resource`.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_mcp_client_credentials_server_serves_a_tool_call() -> Result<()> {
    fixture::run(
        "an_mcp_client_credentials_server_serves_a_tool_call",
        |world| async move {
            let server = server_name(&world);
            let result = async {
                let dialog = open_form(&world, &server).await?;
                dialog
                    .get_by_label("Client credentials (no sign-in)", true)
                    .check(None)
                    .await?;
                dialog
                    .locator("#authorization_server")
                    .fill(&data::fake_mcp_origin(), None)
                    .await?;
                dialog
                    .locator("#mcp_client_id")
                    .fill(data::MCP_OAUTH_CLIENT_ID, None)
                    .await?;
                dialog
                    .locator("#mcp_secret_ref_rest")
                    .fill(&format!("{}/secret", data::MCP_OAUTH_SECRET_NAME), None)
                    .await?;
                let row = save_form(&world, &server).await?;
                expect(row)
                    .with_timeout(UI_TIMEOUT)
                    .to_contain_text("Connected")
                    .await
                    .context("a client credentials server is connected at once")?;
                db::enable_mcp_server_by_name(&world.pool, &server, data::MCP_PROJECT_KEY).await?;
                let key = run_task(&world, &server).await?;

                let calls = calls(&world, &key, 2).await?;
                assert!(
                    calls
                        .iter()
                        .all(|(s, _, outcome)| s == &server && *outcome == McpCallOutcome::Ok),
                    "{calls:?}"
                );
                Ok(())
            }
            .await;
            clean_up(&world, &server).await?;
            result
        },
    )
    .await
}

/// mcp-servers "Form on a phone": at 390 px the form with "OAuth" is a full-height sheet whose
/// sub-fields of the chosen client are indented below it, and the page does not scroll sideways.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_oauth_mcp_server_form_on_a_phone_is_a_full_height_sheet() -> Result<()> {
    fixture::run(
        "an_oauth_mcp_server_form_on_a_phone_is_a_full_height_sheet",
        |world| async move {
            let page = &world.session.page;
            page.set_viewport_size(Viewport {
                width: 390,
                height: 844,
            })
            .await?;
            let result = async {
                let dialog = open_form(&world, &world.unique("oauth-phone")).await?;
                dialog
                    .get_by_label("Use a registered client", true)
                    .check(None)
                    .await?;
                let sheet = dialog
                    .bounding_box()
                    .await?
                    .context("the sheet has a box")?;
                assert!(
                    sheet.width >= 389.0 && sheet.height >= 843.0,
                    "a full-height sheet: {sheet:?}"
                );
                expect(dialog.locator("#mcp-sub-fields"))
                    .with_timeout(UI_TIMEOUT)
                    .to_be_visible()
                    .await
                    .context("the sub-fields of the chosen client show")?;
                let sub = dialog
                    .locator("#authorization_server")
                    .bounding_box()
                    .await?
                    .context("the first sub-field has a box")?;
                let radio = dialog
                    .get_by_label("Use a registered client", true)
                    .bounding_box()
                    .await?
                    .context("the radio button has a box")?;
                assert!(
                    sub.x >= radio.x + 24.0,
                    "the sub-fields are indented 24 px below the radio button: {sub:?} {radio:?}"
                );
                assert_no_sideways_scroll(page, "at 390 px").await
            }
            .await;
            page.set_viewport_size(Viewport {
                width: 1440,
                height: 900,
            })
            .await?;
            result
        },
    )
    .await
}
