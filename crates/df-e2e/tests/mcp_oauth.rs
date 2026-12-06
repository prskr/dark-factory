//! OAuth MCP servers through the gateway (`just e2e-local`; `mcp-oauth-servers`): a board member
//! creates the MCP server OAuth credential reference in the form and connects it in the browser,
//! the server uses it, and a run calls its tool through the gateway. The fake MCP server
//! (`fake-acp-agent --serve-fake-mcp`) is its own authorization server under `/mcp/oauth-<name>`.
//! Needs the environment of `E2eEnv`, so the tests are ignored by default.

use anyhow::{Context, Result};
use df_core::mcp::McpCallOutcome;
use df_e2e::browser::{button, button_in};
use df_e2e::fixture::World;
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db, fixture};
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, SelectOption};

/// The tests of this binary share one board session, which holds one started connect.
static CONNECT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The server name of a test: the fake serves OAuth only under `/mcp/oauth-<name>` and answers
/// with that path's last segment, which is the name.
fn server_name(world: &World) -> String {
    world.unique("oauth-m")
}

/// Opens "New credential reference" with the kind "MCP server OAuth" and the name and URL of the
/// fake's server `server`.
async fn open_form(
    world: &World,
    name: &str,
    server: &str,
) -> Result<playwright_rs::protocol::Locator> {
    let page = &world.session.page;
    page.goto(&format!("{}/credentials", world.env.base_url), None)
        .await?;
    button(page, "New credential reference")
        .click(None)
        .await
        .context("open the New credential reference dialog")?;
    let dialog = page.get_by_role(AriaRole::Dialog, None);
    dialog
        .get_by_label("Kind", true)
        .select_option(SelectOption::Label("MCP server OAuth".into()), None)
        .await?;
    dialog.get_by_label("Name", true).fill(name, None).await?;
    dialog
        .locator("#mcp_url")
        .fill(&data::fake_mcp_url(server), None)
        .await?;
    // The fake runs on a cluster address: only an admin (the e2e user) may allow it.
    dialog.locator("#private_network").check(None).await?;
    Ok(dialog)
}

/// Saves the form and waits for the credential's page.
async fn save_form(world: &World) -> Result<()> {
    let page = &world.session.page;
    button(page, "Create credential reference")
        .click(None)
        .await
        .context("save the credential")?;
    expect(page.locator("main"))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("MCP server OAuth")
        .await
        .context("the new credential's page")
}

/// Creates the credential `name` for the fake's server `server` with automatic registration, and
/// connects it: the browser follows the fake's authorization endpoint (it approves at once) back to
/// the callback. One connect at a time (see [`CONNECT`]).
async fn create_and_connect(world: &World, name: &str, server: &str) -> Result<()> {
    let _one_connect_at_a_time = CONNECT.lock().await;
    open_form(world, name, server).await?;
    save_form(world).await?;
    let page = &world.session.page;
    expect(page.locator("main"))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Not connected")
        .await
        .context("a new credential is not connected")?;
    button(page, "Connect")
        .click(None)
        .await
        .context("start the connect")?;
    expect(page.locator("main"))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Connected")
        .await
        .context("the credential's page after the callback")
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

/// Removes what a test created: the credential, and the server that uses it first.
async fn clean_up(world: &World, name: &str, server: &str) -> Result<()> {
    db::remove_oauth_mcp_server(&world.pool, server).await?;
    if let Ok(id) = db::credential_id(&world.pool, name).await {
        db::delete_credential(&world.pool, id).await?;
    }
    Ok(())
}

async fn transcript_has(world: &World, key: &str, what: &str, text: &str) -> Result<()> {
    eventually(&format!("{what} in the transcript"), UI_TIMEOUT, || async {
        let found = db::transcript_events_containing(&world.pool, key, text).await?;
        Ok((found >= 1).then_some(()))
    })
    .await
}

/// oauth-connect "Connect an MCP credential", mcp-endpoint "Call with OAuth": an admin creates the
/// credential in the form with automatic registration and "Private network" on and connects it;
/// the server is registered with it and enabled for the project in the database (the server form
/// is covered by the router tests), and a run calls its tool through the gateway; the token never
/// reaches the transcript.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_mcp_oauth_credential_registered_and_connected_serves_a_tool_call() -> Result<()> {
    fixture::run(
        "an_mcp_oauth_credential_registered_and_connected_serves_a_tool_call",
        |world| async move {
            let (name, server) = (world.unique("mcp-oauth"), server_name(&world));
            let result = async {
                create_and_connect(&world, &name, &server).await?;
                db::register_oauth_mcp_server(&world.pool, &server, &name, data::MCP_PROJECT_KEY)
                    .await?;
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
                let token = db::oauth_access_token(&world.env, &world.pool, &name).await?;
                assert_eq!(
                    db::transcript_events_containing(&world.pool, &key, &token).await?,
                    0,
                    "the access token never reaches the transcript"
                );
                Ok(())
            }
            .await;
            clean_up(&world, &name, &server).await?;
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
            let (name, server) = (world.unique("mcp-oauth"), server_name(&world));
            let result = async {
                create_and_connect(&world, &name, &server).await?;
                db::register_oauth_mcp_server(&world.pool, &server, &name, data::MCP_PROJECT_KEY)
                    .await?;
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
            clean_up(&world, &name, &server).await?;
            result
        },
    )
    .await
}

/// mcp-servers "Server not connected during a run": a board member disconnects the credential, a
/// run's call is answered without reaching the upstream, the transcript says a board member must
/// connect it again, and the run view shows `not-authorized`.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_disconnected_mcp_oauth_credential_shows_not_authorized_in_the_run_view() -> Result<()> {
    fixture::run(
        "a_disconnected_mcp_oauth_credential_shows_not_authorized_in_the_run_view",
        |world| async move {
            let (name, server) = (world.unique("mcp-oauth"), server_name(&world));
            let result = async {
                create_and_connect(&world, &name, &server).await?;
                db::register_oauth_mcp_server(&world.pool, &server, &name, data::MCP_PROJECT_KEY)
                    .await?;
                let page = &world.session.page;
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
            clean_up(&world, &name, &server).await?;
            result
        },
    )
    .await
}

/// oauth-connect "Create with client credentials" and mcp-endpoint "Call with OAuth": a board
/// member saves the credential with client credentials (no sign-in), the server uses it and a run
/// calls its tool. The fake checks HTTP Basic and the `resource`.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_mcp_client_credentials_credential_serves_a_tool_call() -> Result<()> {
    fixture::run(
        "an_mcp_client_credentials_credential_serves_a_tool_call",
        |world| async move {
            let (name, server) = (world.unique("mcp-oauth"), server_name(&world));
            let result = async {
                let dialog = open_form(&world, &name, &server).await?;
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
                save_form(&world).await?;
                let page = &world.session.page;
                expect(page.locator("main"))
                    .with_timeout(UI_TIMEOUT)
                    .to_contain_text("Connected")
                    .await
                    .context("a client credentials credential is connected at once")?;
                db::register_oauth_mcp_server(&world.pool, &server, &name, data::MCP_PROJECT_KEY)
                    .await?;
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
            clean_up(&world, &name, &server).await?;
            result
        },
    )
    .await
}
