//! Shared fixtures: plugin components, fake project directory and a client wired to them.

#![expect(dead_code, reason = "each test binary uses a subset")]
#![expect(
    clippy::panic,
    reason = "a missing plugin build is a setup error of the test"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use df_core::config::{HostRoute, HostWithApiUrl};
use df_core::routing::RoutingTable;
use df_core::testing::FakeSecretStore;
use df_core::{
    AuthScheme, CredentialKind, CredentialRef, CredentialRefId, CredentialTokens, IntegrationError,
    PluginConfig, ProjectId, SecretRef,
};
use df_plugins::{
    Clock, ForgeRouter, ForgeTarget, HostCredentialTokens, PluginEngine, PluginForgeClient,
    PluginHost, ProjectDirectory, Sleeper,
};

pub(crate) const TOKEN: &str = "s3cret-token";

/// The environment variable `name`, or an error naming it.
pub(crate) fn var(name: &str) -> anyhow::Result<String> {
    std::env::var(name).map_err(|_not_set| anyhow::anyhow!("{name} is not set"))
}

/// The environment variable `name`, or `default` when it is not set.
pub(crate) fn var_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_not_set| default.into())
}

/// A prebuilt plugin component: `env_var` (set by Bazel), else the output of
/// `cargo build --target wasm32-wasip2 -p forgejo-plugin -p test-probe-plugin -p github-plugin`.
/// The tests don't build components themselves, see the README.
pub(crate) fn component(env_var: &str, file: &str) -> Vec<u8> {
    let path = std::env::var_os(env_var).map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/wasm32-wasip2/debug")
                .join(file)
        },
        PathBuf::from,
    );
    std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "reading {}: {e}; run `cargo build --target wasm32-wasip2 -p forgejo-plugin -p test-probe-plugin -p github-plugin` first",
            path.display()
        )
    })
}

pub(crate) fn forgejo() -> Vec<u8> {
    component("FORGEJO_PLUGIN_WASM", "forgejo_plugin.wasm")
}

pub(crate) fn github() -> Vec<u8> {
    component("GITHUB_PLUGIN_WASM", "github_plugin.wasm")
}

pub(crate) fn openbao() -> Vec<u8> {
    component("OPENBAO_PLUGIN_WASM", "openbao_plugin.wasm")
}

pub(crate) fn test_secret_store() -> Vec<u8> {
    component("TEST_SECRET_STORE_WASM", "test_secret_store_plugin.wasm")
}

pub(crate) fn probe() -> Vec<u8> {
    component("TEST_PROBE_WASM", "test_probe_plugin.wasm")
}

/// The probe without the optional exports `ci` and `contents`. Bazel sets
/// `TEST_PROBE_CORE_WASM`; cargo builds it into its own target directory (README).
pub(crate) fn probe_core() -> Vec<u8> {
    probe_variant(
        "TEST_PROBE_CORE_WASM",
        "probe-core",
        "--no-default-features",
    )
}

/// The probe exporting only `contents`, which is no forge. Bazel sets
/// `TEST_PROBE_CONTENTS_ONLY_WASM`; cargo builds it into its own target directory (README).
pub(crate) fn probe_contents_only() -> Vec<u8> {
    probe_variant(
        "TEST_PROBE_CONTENTS_ONLY_WASM",
        "probe-contents-only",
        "--no-default-features --features contents-only",
    )
}

fn probe_variant(env_var: &str, target_dir: &str, flags: &str) -> Vec<u8> {
    let path = std::env::var_os(env_var).map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target")
                .join(target_dir)
                .join("wasm32-wasip2/debug/test_probe_plugin.wasm")
        },
        PathBuf::from,
    );
    std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "reading {}: {e}; run `cargo build --target wasm32-wasip2 {flags} -p test-probe-plugin --target-dir target/{target_dir}` first",
            path.display()
        )
    })
}

/// The secret reference of the forge token of `FixedDirectory`.
fn forge_token_ref() -> SecretRef {
    SecretRef::parse("k8s://forge-token/token").expect("a valid secret reference")
}

pub(crate) struct FixedDirectory {
    pub repo_url: String,
}

#[async_trait]
impl ProjectDirectory for FixedDirectory {
    async fn forge_target(&self, _: &ProjectId) -> Result<ForgeTarget, IntegrationError> {
        Ok(ForgeTarget {
            repo_url: self.repo_url.clone(),
            credential: Some(CredentialRef {
                id: CredentialRefId::new(),
                name: "forge".into(),
                kind: CredentialKind::Token {
                    secret_ref: forge_token_ref(),
                },
            }),
        })
    }
}

pub(crate) type Client = ForgeRouter;

/// Projects on different repository URLs, all acting with the same forge credential.
pub(crate) struct ProjectRepos(pub Vec<(ProjectId, String)>);

#[async_trait]
impl ProjectDirectory for ProjectRepos {
    async fn forge_target(&self, project: &ProjectId) -> Result<ForgeTarget, IntegrationError> {
        let (_, repo_url) = self
            .0
            .iter()
            .find(|(id, _)| id == project)
            .ok_or_else(|| IntegrationError::Config(format!("unknown project {project}")))?;
        FixedDirectory {
            repo_url: repo_url.clone(),
        }
        .forge_target(project)
        .await
    }
}

pub(crate) fn client(
    component: &[u8],
    repo_url: &str,
    timeout: Duration,
    memory_limit: usize,
) -> anyhow::Result<Client> {
    client_with_token(component, repo_url, TOKEN, timeout, memory_limit)
}

pub(crate) fn client_with_token(
    component: &[u8],
    repo_url: &str,
    token: &str,
    timeout: Duration,
    memory_limit: usize,
) -> anyhow::Result<Client> {
    client_on(
        &PluginEngine::new()?,
        component,
        repo_url,
        token,
        timeout,
        memory_limit,
    )
}

/// Like [`client`], but the secret store has no forge token, so every token lookup fails.
pub(crate) fn client_without_token(component: &[u8], repo_url: &str) -> anyhow::Result<Client> {
    let tokens =
        HostCredentialTokens::new(Arc::new(FakeSecretStore::new()), RoutingTable::default())?;
    let plugin = PluginForgeClient::new(
        PluginHost::from_bytes(
            &PluginEngine::new()?,
            "forgejo",
            component,
            Duration::from_secs(30),
            64 * 1024 * 1024,
        )?,
        Arc::new(tokens),
        BTreeMap::default(),
    );
    router(plugin, repo_url)
}

/// Like [`client_with_token`], on a shared engine.
pub(crate) fn client_on(
    engine: &PluginEngine,
    component: &[u8],
    repo_url: &str,
    token: &str,
    timeout: Duration,
    memory_limit: usize,
) -> anyhow::Result<Client> {
    router(
        plugin_client(engine, component, token, timeout, memory_limit)?,
        repo_url,
    )
}

/// The `forgejo` plugin client reading `token` as forge credential.
pub(crate) fn plugin_client(
    engine: &PluginEngine,
    component: &[u8],
    token: &str,
    timeout: Duration,
    memory_limit: usize,
) -> anyhow::Result<PluginForgeClient> {
    named_plugin_client(
        engine,
        "forgejo",
        component,
        token,
        timeout,
        memory_limit,
        BTreeMap::default(),
    )
}

/// The test probe declaring the signature scheme `scheme` (setting `probe-signature-scheme`).
pub(crate) fn probe_client(scheme: &str) -> anyhow::Result<PluginForgeClient> {
    named_plugin_client(
        &PluginEngine::new()?,
        "probe",
        &probe(),
        TOKEN,
        Duration::from_secs(30),
        64 << 20,
        BTreeMap::from([("probe-signature-scheme".to_string(), scheme.to_string())]),
    )
}

/// The plugin `github` reading `token` as forge credential, and its entry under `plugins`, which
/// routes `host` to the API at `api_url` with bearer authentication.
pub(crate) fn github_client(
    token: &str,
    host: &str,
    api_url: &str,
    settings: &[(&str, &str)],
) -> anyhow::Result<(PluginForgeClient, PluginConfig)> {
    let plugin = named_plugin_client(
        &PluginEngine::new()?,
        "github",
        &github(),
        token,
        Duration::from_secs(30),
        64 * 1024 * 1024,
        settings
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    )?;
    let mut config = PluginConfig::new("/github.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: host.into(),
        api_url: api_url.into(),
    })];
    config.auth_scheme = AuthScheme::Bearer.into();
    Ok((plugin, config))
}

/// A router with `client` as the default plugin `forgejo`, for projects on `repo_url`.
pub(crate) fn router(client: PluginForgeClient, repo_url: &str) -> anyhow::Result<Client> {
    router_with_config(client, PluginConfig::new("/forgejo.wasm"), repo_url)
}

/// Like [`router`], with `config` as the plugin's entry under `plugins`.
pub(crate) fn router_with_config(
    client: PluginForgeClient,
    config: PluginConfig,
    repo_url: &str,
) -> anyhow::Result<Client> {
    named_router("forgejo", client, config, repo_url)
}

/// Like [`router_with_config`], with `client` as the plugin `name`.
pub(crate) fn named_router(
    name: &str,
    client: PluginForgeClient,
    config: PluginConfig,
    repo_url: &str,
) -> anyhow::Result<Client> {
    let plugins = BTreeMap::from([(name.to_string(), config)]);
    let table = RoutingTable::from_plugins_allowing_plain_http(&plugins)?;
    Ok(routed(name, client, table, repo_url))
}

/// Like [`router`], with the production routing table, which rejects plain HTTP.
pub(crate) fn https_only_router(
    client: PluginForgeClient,
    repo_url: &str,
) -> anyhow::Result<Client> {
    named_https_router(
        "forgejo",
        client,
        PluginConfig::new("/forgejo.wasm"),
        repo_url,
    )
}

/// Like [`named_router`], with the production routing table, which rejects plain HTTP.
pub(crate) fn named_https_router(
    name: &str,
    client: PluginForgeClient,
    config: PluginConfig,
    repo_url: &str,
) -> anyhow::Result<Client> {
    let plugins = BTreeMap::from([(name.to_string(), config)]);
    let table = RoutingTable::from_plugins(&plugins)?;
    Ok(routed(name, client, table, repo_url))
}

/// A router sending projects on `repo_url` through `table` to `client` as the plugin `name`.
fn routed(name: &str, client: PluginForgeClient, table: RoutingTable, repo_url: &str) -> Client {
    ForgeRouter::new(
        Arc::new(FixedDirectory {
            repo_url: repo_url.into(),
        }),
        table,
        BTreeMap::from([(name.to_string(), client)]),
    )
}

/// A project directory whose project acts with `credential`.
pub(crate) struct CredentialDirectory {
    pub repo_url: String,
    pub credential: CredentialRef,
}

#[async_trait]
impl ProjectDirectory for CredentialDirectory {
    async fn forge_target(&self, _: &ProjectId) -> Result<ForgeTarget, IntegrationError> {
        Ok(ForgeTarget {
            repo_url: self.repo_url.clone(),
            credential: Some(self.credential.clone()),
        })
    }
}

/// A GitHub App credential for `api_url`.
pub(crate) fn github_app_credential(api_url: &str) -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: "gh-app".into(),
        kind: CredentialKind::GitHubApp {
            secret_ref: SecretRef::parse("k8s://gh-app/private-key").expect("a valid reference"),
            app_id: 12345,
            installation_id: 678,
            api_url: df_core::ApiUrl::parse(api_url).expect("a valid API URL"),
        },
    }
}

/// A clock the test moves.
pub(crate) struct TestClock(Mutex<jiff::Timestamp>);

impl TestClock {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(jiff::Timestamp::now())))
    }

    pub(crate) fn advance(&self, by: Duration) {
        let mut now = self.0.lock().expect("lock");
        *now = now
            .checked_add(jiff::SignedDuration::try_from(by).expect("a small duration"))
            .expect("a time in range");
    }
}

impl Clock for TestClock {
    fn now(&self) -> jiff::Timestamp {
        *self.0.lock().expect("lock")
    }
}

/// Records the waits of the retry policy and returns at once; with a clock it moves the clock by
/// each wait, so a pause measured on that clock is over after the wait.
#[derive(Default)]
pub(crate) struct RecordingSleeper {
    pub(crate) waits: Mutex<Vec<Duration>>,
    clock: Option<Arc<TestClock>>,
}

impl RecordingSleeper {
    pub(crate) fn new(clock: Option<Arc<TestClock>>) -> Arc<Self> {
        Arc::new(Self {
            waits: Mutex::default(),
            clock,
        })
    }

    pub(crate) fn waits(&self) -> Vec<Duration> {
        self.waits.lock().expect("lock").clone()
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, wait: Duration) -> futures::future::BoxFuture<'_, ()> {
        self.waits.lock().expect("lock").push(wait);
        if let Some(clock) = &self.clock {
            clock.advance(wait);
        }
        Box::pin(std::future::ready(()))
    }
}

/// A router for the plugin `github`, whose host `github.example` has its API at `api_url` (bearer
/// authentication), with the tokens of `credential` coming from `tokens` and the waits of the
/// retry policy going to `sleeper`.
pub(crate) fn github_router_with_tokens(
    tokens: Arc<dyn CredentialTokens>,
    sleeper: Arc<dyn Sleeper>,
    credential: CredentialRef,
    api_url: &str,
    settings: BTreeMap<String, String>,
) -> anyhow::Result<Client> {
    let host = PluginHost::from_bytes(
        &PluginEngine::new()?,
        "github",
        &github(),
        Duration::from_secs(30),
        64 * 1024 * 1024,
    )?;
    let mut config = PluginConfig::new("/github.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: "github.example".into(),
        api_url: api_url.into(),
    })];
    config.auth_scheme = AuthScheme::Bearer.into();
    let table = RoutingTable::from_plugins_allowing_plain_http(&BTreeMap::from([(
        "github".to_string(),
        config,
    )]))?;
    Ok(ForgeRouter::new(
        Arc::new(CredentialDirectory {
            repo_url: "https://github.example/o/r.git".into(),
            credential,
        }),
        table,
        BTreeMap::from([(
            "github".to_string(),
            PluginForgeClient::new(host, tokens, settings).with_sleeper(sleeper),
        )]),
    ))
}

/// A router for the plugin `forgejo`, whose host `forgejo.example` has its API at `api_url` with
/// the route's `auth_scheme`, and the tokens of `credential` coming from `tokens`.
pub(crate) fn forgejo_router_with_tokens(
    tokens: Arc<dyn CredentialTokens>,
    credential: CredentialRef,
    api_url: &str,
    auth_scheme: AuthScheme,
) -> anyhow::Result<Client> {
    let host = PluginHost::from_bytes(
        &PluginEngine::new()?,
        "forgejo",
        &forgejo(),
        Duration::from_secs(30),
        64 * 1024 * 1024,
    )?;
    let mut config = PluginConfig::new("/forgejo.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: "forgejo.example".into(),
        api_url: api_url.into(),
    })];
    config.auth_scheme = auth_scheme.into();
    let table = RoutingTable::from_plugins_allowing_plain_http(&BTreeMap::from([(
        "forgejo".to_string(),
        config,
    )]))?;
    Ok(ForgeRouter::new(
        Arc::new(CredentialDirectory {
            repo_url: "https://forgejo.example/o/r.git".into(),
            credential,
        }),
        table,
        BTreeMap::from([(
            "forgejo".to_string(),
            PluginForgeClient::new(host, tokens, BTreeMap::new()),
        )]),
    ))
}

/// An `oauth` credential whose client has the issuer `issuer`.
pub(crate) fn oauth_credential(issuer: &str) -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: "forgejo-app".into(),
        kind: CredentialKind::OAuth {
            issuer: Some(issuer.to_owned()),
            resource: None,
        },
    }
}

/// The plugin `name` reading `token` as forge credential.
fn named_plugin_client(
    engine: &PluginEngine,
    name: &str,
    component: &[u8],
    token: &str,
    timeout: Duration,
    memory_limit: usize,
    settings: BTreeMap<String, String>,
) -> anyhow::Result<PluginForgeClient> {
    let secrets = FakeSecretStore::new();
    secrets.insert(&forge_token_ref(), token);
    let tokens = HostCredentialTokens::new(Arc::new(secrets), RoutingTable::default())?;
    Ok(PluginForgeClient::new(
        PluginHost::from_bytes_with_settings(
            engine,
            name,
            component,
            timeout,
            memory_limit,
            &settings,
        )?,
        Arc::new(tokens),
        settings,
    ))
}
