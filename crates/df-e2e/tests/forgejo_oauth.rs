//! Forgejo OAuth credentials against the e2e Forgejo (`oauth-connect`, `forgejo-integration`,
//! `just e2e-local`): a board member connects the bot's OAuth application in a real browser.
//! Needs the environment of `E2eEnv`, so the tests are ignored by default.

use anyhow::{Context, Result};
use df_e2e::browser::button;
use df_e2e::fixture::World;
use df_e2e::forgejo::Forgejo;
use df_e2e::kube_secrets::KubectlSecrets;
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db, fixture};
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, SelectOption};

/// The tests of this binary share one board session (the login of the binary), and a session
/// holds one started connect: a second `Connect` would replace the first one's state.
static CONNECT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Creates a Forgejo OAuth credential of the bot's application through the form, connects it
/// through Forgejo's consent page (the browser is signed in to Forgejo as the bot) and returns
/// its name once its page says "Connected as <bot>". One connect at a time (see [`CONNECT`]).
async fn connect_new_credential(world: &World) -> Result<String> {
    let _one_connect_at_a_time = CONNECT.lock().await;
    let page = &world.session.page;
    // Forgejo authorizes the account that is signed in in this browser: the bot.
    world
        .session
        .forgejo_login(
            &data::forgejo_web_url(),
            data::FORGE_OWNER,
            data::FORGE_OWNER_PASSWORD,
        )
        .await?;
    page.goto(&format!("{}/credentials", world.env.base_url), None)
        .await?;
    button(page, "New credential reference")
        .click(None)
        .await
        .context("open the New credential reference dialog")?;
    let dialog = page.get_by_role(AriaRole::Dialog, None);
    dialog
        .get_by_label("Kind", true)
        .select_option(
            SelectOption::Label("Forgejo OAuth application".into()),
            None,
        )
        .await?;
    let name = world.unique("forgejo-oauth");
    dialog.get_by_label("Name", true).fill(&name, None).await?;
    // The redirect URI names the ID of the new credential, so the bot's application for it is
    // registered after the form was opened and before it is saved. (Forgejo's API generates a new
    // client secret for every change of an application, so the test registers an application of
    // its own with a Secret of its own instead of changing the one of the setup.)
    let redirect_uri = dialog.locator("#redirect-uri").inner_text().await?;
    let app = Forgejo::with_password(
        &world.env.forgejo_url,
        data::FORGE_OWNER,
        data::FORGE_OWNER_PASSWORD,
    )?
    .create_oauth_application(
        &world.unique(data::OAUTH_APP_NAME),
        redirect_uri.trim(),
        true,
    )
    .await
    .context("register the application with the redirect URI of the form in Forgejo")?;
    let secret = world.unique(data::OAUTH_SECRET_NAME);
    KubectlSecrets {
        context: world.env.kube_context.clone(),
        namespace: world.env.namespace.clone(),
    }
    .create(&secret, "secret", &app.client_secret)
    .await
    .context("store the client secret of the application")?;
    dialog
        .get_by_label("Client ID", true)
        .fill(&app.client_id, None)
        .await?;
    dialog
        .get_by_label("Client secret (optional)", true)
        .fill(&format!("{secret}/secret"), None)
        .await?;
    button(page, "Create credential reference")
        .click(None)
        .await
        .context("save the Forgejo OAuth application")?;
    expect(page.locator("main"))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Not connected")
        .await
        .context("the new credential's page says it is not connected")?;

    button(page, "Connect")
        .click(None)
        .await
        .context("start the connect")?;
    // Forgejo's consent page (as the bot, already signed in). Forgejo keeps the authorization per
    // user and application, so a later test is sent straight back without the page.
    let authorize = page.locator("#authorize-app");
    let connected = format!("Connected as {}", data::FORGE_OWNER);
    let consent_needed = eventually(
        "the consent page or the connected credential",
        UI_TIMEOUT,
        || async {
            if authorize.is_visible().await? {
                return Ok(Some(true));
            }
            let main = page.locator("main").inner_text().await?;
            Ok(main.contains(&connected).then_some(false))
        },
    )
    .await?;
    if consent_needed {
        authorize
            .click(None)
            .await
            .context("authorize the application in Forgejo")?;
    }

    expect(page.locator("main"))
        .with_timeout(UI_TIMEOUT)
        .to_contain_text(&connected)
        .await
        .context("the credential's page names the bot after the callback")?;
    Ok(name)
}

/// Scenarios "Start", "Successful exchange" and "Bot account" of `oauth-connect`: the credential
/// of the bot's application is created in the form, connected through Forgejo's consent page, and
/// its page names the bot.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn oauth_connect_shows_the_bot() -> Result<()> {
    fixture::run("oauth_connect_shows_the_bot", |world| async move {
        connect_new_credential(&world).await.map(drop)
    })
    .await
}

/// Scenario "Scoped token on the e2e Forgejo": a project that uses the connected credential has
/// its task's branch pushed through the Git proxy and its pull request opened by the plugin.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn forgejo_oauth_credential_serves_a_task() -> Result<()> {
    fixture::run(
        "forgejo_oauth_credential_serves_a_task",
        |world| async move {
            let name = connect_new_credential(&world).await?;
            db::use_credential_for_project(&world.pool, data::OAUTH_PROJECT_KEY, &name).await?;

            let key = world
                .session
                .create_task(
                    &world.env,
                    data::OAUTH_PROJECT_KEY,
                    "Add a greeting file",
                    None,
                )
                .await?;
            let branch = format!("factory/task/{key}");

            // The scripted agent pushes and then waits for the board member (the task stays
            // `waiting`): what counts is the push through the Git proxy and the pull request the
            // plugin opens with the token of the credential.
            eventually("the pull request of the task", RUN_TIMEOUT, || async {
                Ok(world
                    .forgejo
                    .pull_of(data::BASE_BRANCH, &branch)
                    .await?
                    .and_then(|pr| pr["number"].as_u64()))
            })
            .await
            .context("the task's pull request, opened with the OAuth credential")
            .map(drop)
        },
    )
    .await
}

/// Scenario "Scopes enforced on the e2e Forgejo": the access token reads the account
/// (`read:user`), but Forgejo refuses an API that needs `read:notification`.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn forgejo_oauth_token_is_scoped() -> Result<()> {
    fixture::run("forgejo_oauth_token_is_scoped", |world| async move {
        let name = connect_new_credential(&world).await?;
        let token = db::oauth_access_token(&world.env, &world.pool, &name).await?;
        let forgejo = Forgejo::with_bearer(&world.env.forgejo_url, &token)?;

        assert_eq!(
            forgejo.status_of("user").await?,
            200,
            "the token reads the account"
        );
        let refused = forgejo.status_of("notifications").await?;
        assert!(
            matches!(refused, 401 | 403),
            "notifications need read:notification, got HTTP {refused}"
        );
        Ok(())
    })
    .await
}
