//! A GitHub App against the real GitHub. Ignored by default; run with
//! `cargo test -p df-plugins --test github_app_live -- --ignored` and these variables:
//!
//! - `DF_TEST_GITHUB_APP_ID` (required): the App ID
//! - `DF_TEST_GITHUB_INSTALLATION_ID` (required): the installation ID of the App on the repository
//! - `DF_TEST_GITHUB_APP_KEY_FILE` (required): path of the App's private key (PEM); never printed
//! - `DF_TEST_GITHUB_REPO_URL` (required): `https://github.com/<owner>/<repo>.git` of a scratch
//!   repository the App is installed on (Pull requests read, Metadata read)

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::var;
use df_core::config::{HostRoute, HostWithApiUrl};
use df_core::routing::RoutingTable;
use df_core::testing::FakeSecretStore;
use df_core::{
    ApiUrl, CredentialKind, CredentialRef, CredentialRefId, CredentialTokens, ForgeClient,
    PluginConfig, ProjectId, PullRequestFilter, SecretRef,
};
use df_plugins::{ForgeRouter, HostCredentialTokens, PluginEngine, PluginForgeClient, PluginHost};
use secrecy::ExposeSecret;

const API_URL: &str = "https://api.github.com";

#[tokio::test]
#[ignore = "needs github.com and a test App, see the module docs"]
async fn app_token_reads_the_pull_request_list_and_whoami_is_the_bot() -> anyhow::Result<()> {
    let key = std::fs::read_to_string(var("DF_TEST_GITHUB_APP_KEY_FILE")?)?;
    let secret_ref = SecretRef::parse("k8s://gh-app/private-key")?;
    let secrets = FakeSecretStore::new();
    secrets.insert(&secret_ref, key);
    let credential = CredentialRef {
        id: CredentialRefId::new(),
        name: "gh-app".into(),
        kind: CredentialKind::GitHubApp {
            secret_ref,
            app_id: var("DF_TEST_GITHUB_APP_ID")?.parse()?,
            installation_id: var("DF_TEST_GITHUB_INSTALLATION_ID")?.parse()?,
            api_url: ApiUrl::parse(API_URL)?,
        },
    };
    let mut config = PluginConfig::new("/github.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: "github.com".into(),
        api_url: API_URL.into(),
    })];
    config.auth_scheme = df_core::AuthScheme::Bearer.into();
    let table = RoutingTable::from_plugins(&BTreeMap::from([("github".to_string(), config)]))?;
    let tokens = Arc::new(HostCredentialTokens::new(Arc::new(secrets), table.clone())?);

    let token = tokens.token(&credential).await?;
    assert!(!token.value.expose_secret().is_empty());
    assert_eq!(token.git_username, Some("x-access-token"));
    let bot = token.bot_login.expect("an App token has a bot login");
    assert!(bot.ends_with("[bot]"), "{bot}");

    let host = PluginHost::from_bytes(
        &PluginEngine::new()?,
        "github",
        &common::github(),
        std::time::Duration::from_secs(30),
        64 * 1024 * 1024,
    )?;
    let client = PluginForgeClient::new(host, tokens, BTreeMap::new());
    let router = ForgeRouter::new(
        Arc::new(common::CredentialDirectory {
            repo_url: var("DF_TEST_GITHUB_REPO_URL")?,
            credential,
        }),
        table,
        BTreeMap::from([("github".to_string(), client)]),
    );
    let project = ProjectId::new();

    router
        .list_pull_requests(&project, &PullRequestFilter::default())
        .await?;
    assert_eq!(router.whoami(&project).await?, bot);
    Ok(())
}
