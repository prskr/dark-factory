use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn config_with_dark_theme(name: &str) -> InstanceConfig {
    let yaml = format!(
        "{}web:\n  codeTheme:\n    dark: {name}\n",
        df_core::testing::MINIMAL_CONFIG_YAML
    );
    InstanceConfig::from_yaml_str(&yaml).unwrap()
}

#[test]
fn the_session_drain_ends_before_the_shutdown_grace() {
    assert!(df_agent_channel::SESSION_DRAIN < SHUTDOWN_GRACE);
}

#[test]
fn an_unknown_code_theme_fails_startup_naming_the_option() {
    let cfg = config_with_dark_theme("Monokai");
    let err = format!("{:#}", web_code_theme(&cfg).unwrap_err());
    assert!(
        err.contains("web.codeTheme.dark") && err.contains("Monokai"),
        "{err}"
    );
}

#[test]
fn a_bundled_code_theme_name_is_accepted() {
    let cfg = config_with_dark_theme("Solarized (dark)");
    assert!(web_code_theme(&cfg).is_ok());
}

#[test]
fn parses_subcommands() {
    let cli = Cli::try_parse_from(["dark-factory", "-c", "/tmp/cfg.yaml", "serve"]).unwrap();
    assert_eq!(
        cli.command,
        Command::Serve {
            dev: DevOptions::default()
        }
    );
    assert_eq!(cli.config, PathBuf::from("/tmp/cfg.yaml"));
}

#[cfg(not(feature = "dev-tools"))]
#[test]
fn development_flags_do_not_exist_without_the_dev_tools_feature() {
    for flag in [
        "--no-cluster",
        "--demo-flows",
        "--unrestricted-project-subscriptions",
    ] {
        let err = Cli::try_parse_from(["dark-factory", "serve", flag]).unwrap_err();
        assert_eq!(
            err.kind(),
            clap::error::ErrorKind::UnknownArgument,
            "{flag}"
        );
    }
    assert!(DevOptions::default().demo_flows().is_none());
    assert_eq!(
        DevOptions::default().project_targets(),
        ProjectTargets::PublicHttps
    );
}

#[cfg(feature = "dev-tools")]
fn dev_options(args: &[&str]) -> DevOptions {
    let cli = Cli::try_parse_from(
        ["dark-factory", "serve"]
            .into_iter()
            .chain(args.iter().copied()),
    )
    .unwrap();
    match cli.command {
        Command::Serve { dev } => dev,
        other => panic!("`serve` parsed as {other:?}"),
    }
}

#[cfg(feature = "dev-tools")]
#[test]
fn development_flags_parse_with_the_dev_tools_feature() {
    let dev = dev_options(&["--no-cluster"]);
    assert!(dev.no_cluster && dev.demo_flows.is_none() && dev.demo_flows().is_none());

    let dev = dev_options(&["--no-cluster", "--demo-flows"]);
    assert_eq!(dev.demo_flows, Some(demo_flows::DemoMode::Script));
    // The flag fills the event source of the web state.
    assert!(dev.demo_flows().is_some());

    let dev = dev_options(&["--no-cluster", "--demo-flows=bulk"]);
    assert_eq!(dev.demo_flows, Some(demo_flows::DemoMode::Bulk));

    // Scripted events without the cluster stub would pretend to be a real gateway.
    assert!(Cli::try_parse_from(["dark-factory", "serve", "--demo-flows"]).is_err());

    assert_eq!(
        dev_options(&[]).project_targets(),
        ProjectTargets::PublicHttps
    );
    // Works with a cluster too: the e2e suite runs it in kind.
    let dev = dev_options(&["--unrestricted-project-subscriptions"]);
    assert_eq!(dev.project_targets(), ProjectTargets::Unrestricted);
}

#[test]
fn log_format_defaults_to_text_and_rejects_unknown_values() {
    let cli = Cli::try_parse_from(["dark-factory", "serve"]).unwrap();
    assert_eq!(cli.log_format, logging::LogFormat::Text);
    let cli = Cli::try_parse_from(["dark-factory", "--log-format", "json", "serve"]).unwrap();
    assert_eq!(cli.log_format, logging::LogFormat::Json);
    let err = Cli::try_parse_from(["dark-factory", "--log-format", "logfmt", "serve"])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("DF_LOG_FORMAT") && err.contains("text") && err.contains("json"),
        "{err}"
    );
}

async fn ui_response(router: axum::Router, request: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve_http(listener, router, "UI"));
    let mut client = TcpStream::connect(addr).await.unwrap();
    client.write_all(request.as_bytes()).await.unwrap();
    let mut buf = vec![0_u8; 4096];
    let n = client.read(&mut buf).await.unwrap();
    String::from_utf8_lossy(&buf[..n]).to_lowercase()
}

#[tokio::test]
async fn ui_port_requires_login_when_auth_is_configured() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("oidc-secret"), "s3cret\n")?;
    let mut cfg = serve_config(&pool, dir.path(), None);
    cfg.public_url = Some("https://factory.example.org".parse()?);
    cfg.auth = Some(df_core::AuthConfig {
        issuer_url: "https://idp.example.org/realms/df".into(),
        client_id: "dark-factory".into(),
        client_secret_file: dir.path().join("oidc-secret"),
        roles_claim: "roles".into(),
        extra_scopes: Vec::new(),
    });
    let notifier = Arc::new(df_db::Notifier::start(&pool).await?);
    let (router, _) = web_router(
        &cfg,
        &pool,
        &notifier,
        fake_backends(&pool),
        EgressDeps::default(),
        df_db::requests::ApprovalTypes::default(),
        &lifecycle_events::Delivery::default(),
    )?;

    let tasks = ui_response(router.clone(), "GET /tasks HTTP/1.1\r\nHost: x\r\n\r\n").await;
    assert!(tasks.starts_with("http/1.1 303"), "{tasks}");
    assert!(tasks.contains("location: /login?next=%2ftasks"), "{tasks}");
    let webhook = ui_response(router.clone(), WEBHOOK_DELIVERY).await;
    assert!(webhook.starts_with("http/1.1 202"), "{webhook}");
    let asset = ui_response(
        router.clone(),
        "GET /assets/logo.svg HTTP/1.1\r\nHost: x\r\n\r\n",
    )
    .await;
    assert!(asset.starts_with("http/1.1 200"), "{asset}");
    assert_no_probes(router).await;
    let health = ui_response(
        df_web::health_router(pool),
        "GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n",
    )
    .await;
    assert!(health.starts_with("http/1.1 200"), "{health}");
    Ok(())
}

async fn assert_no_probes(router: axum::Router) {
    for path in ["/healthz", "/readyz"] {
        let response = ui_response(
            router.clone(),
            &format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n"),
        )
        .await;
        assert!(response.starts_with("http/1.1 404"), "{path}: {response}");
    }
}

#[tokio::test]
async fn ui_is_disabled_without_auth_but_public_routes_stay_up() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let dir = tempfile::tempdir()?;
    let cfg = serve_config(&pool, dir.path(), None);
    let notifier = Arc::new(df_db::Notifier::start(&pool).await?);
    let (router, _) = web_router(
        &cfg,
        &pool,
        &notifier,
        fake_backends(&pool),
        EgressDeps::default(),
        df_db::requests::ApprovalTypes::default(),
        &lifecycle_events::Delivery::default(),
    )?;
    let tasks = ui_response(router.clone(), "GET /tasks HTTP/1.1\r\nHost: x\r\n\r\n").await;
    assert!(tasks.starts_with("http/1.1 404"), "{tasks}");
    let webhook = ui_response(router.clone(), WEBHOOK_DELIVERY).await;
    assert!(webhook.starts_with("http/1.1 202"), "{webhook}");
    let asset = ui_response(
        router.clone(),
        "GET /assets/logo.svg HTTP/1.1\r\nHost: x\r\n\r\n",
    )
    .await;
    assert!(asset.starts_with("http/1.1 200"), "{asset}");
    assert_no_probes(router).await;
    let ready = ui_response(
        df_web::health_router(pool),
        "GET /readyz HTTP/1.1\r\nHost: x\r\n\r\n",
    )
    .await;
    assert!(ready.starts_with("http/1.1 200"), "{ready}");
    Ok(())
}

#[test]
fn the_flush_gets_what_is_left_of_the_grace_period() {
    let start = Instant::now();
    let grace = Duration::from_secs(30);
    assert_eq!(flush_budget(None, start, grace), grace);
    assert_eq!(flush_budget(Some(start), start, grace), grace);
    let later = start + Duration::from_secs(25);
    assert_eq!(
        flush_budget(Some(start), later, grace),
        Duration::from_secs(5)
    );
    let over = start + Duration::from_secs(40);
    assert_eq!(flush_budget(Some(start), over, grace), Duration::ZERO);
}

#[tokio::test]
async fn a_webhook_receiver_without_leader_election_is_warned_about() -> anyhow::Result<()> {
    let (logs, _guard) = df_telemetry::testing::capture("warn");
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = df_orchestrator::testing::Env::new(pool.clone()).await;
    let dir = tempfile::tempdir()?;
    let cfg = serve_config(&pool, dir.path(), None);
    let backends = fake_backends(&pool);
    let oauth = oauth_grants(&cfg, &pool, &backends.secrets).await?;
    let receiver = webhook_link::Link::new(
        &serde_json::from_value(serde_json::json!({
            "address": "https://receiver.test:8443",
            "id": "df",
        }))?,
        "test-instance",
        &webhook_link::generate()?,
        Vec::new(),
        backends.webhooks,
        pool.clone(),
    )?;
    let mut listeners = JoinSet::new();

    let wiring = SandboxWiring {
        provider: backends.provider.clone(),
        kubernetes_secrets: Arc::new(df_core::testing::FakeSecretStore::new()),
        tasks: Vec::new(),
        services: None,
        is_leader: None,
        builds: None,
    };

    spawn_leader_tasks(
        &mut listeners,
        &env.ctx,
        &wiring,
        &watch::channel(false).1,
        (
            lifecycle_events::Delivery::default(),
            oauth.refresh_sweep,
            backends.minion,
            Some(receiver),
        ),
    )?;

    assert!(
        logs.text().contains("has no leader election"),
        "{}",
        logs.text()
    );
    assert!(listeners.is_empty(), "nothing dials the receiver");
    Ok(())
}

#[tokio::test]
async fn supervise_listeners_detects_exited_listener_task() {
    let mut set = JoinSet::new();
    // Spawn a task that exits immediately
    set.spawn(async {});
    let res = supervise_listeners("test", set, std::future::pending(), Duration::ZERO).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("exited unexpectedly"));
}

#[tokio::test]
async fn supervise_listeners_terminates_cleanly_on_shutdown_signal() {
    let mut set = JoinSet::new();
    set.spawn(async {
        tokio::time::sleep(Duration::from_secs(60)).await;
    });
    let res = supervise_listeners("test", set, async {}, Duration::ZERO).await;
    assert!(res.is_ok());
}

#[tokio::test]
async fn supervise_listeners_lets_listeners_finish_within_the_grace_period() {
    let (stop_tx, mut stop_rx) = watch::channel(false);
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let mut set = JoinSet::new();
    set.spawn(async move {
        stop_requested(&mut stop_rx).await;
        // Work that outlasts the shutdown signal.
        tokio::time::sleep(Duration::from_millis(50)).await;
        done_tx.send(()).ok();
    });

    let shutdown = async move {
        stop_tx.send_replace(true);
    };
    supervise_listeners("test", set, shutdown, Duration::from_secs(10))
        .await
        .unwrap();

    assert!(done_rx.await.is_ok(), "the listener was aborted");
}

/// The prebuilt Forgejo component: `FORGEJO_PLUGIN_WASM` (set by Bazel), else the output of
/// `cargo build --target wasm32-wasip2 -p forgejo-plugin`. Tests don't build it themselves, see
/// `docs/development.md`.
pub(crate) fn forgejo_component() -> PathBuf {
    let path = std::env::var_os("FORGEJO_PLUGIN_WASM").map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/wasm32-wasip2/debug/forgejo_plugin.wasm")
        },
        PathBuf::from,
    );
    assert!(
        path.exists(),
        "missing {}: run `cargo build --target wasm32-wasip2 -p forgejo-plugin` first",
        path.display()
    );
    path
}

/// The prebuilt test probe: `TEST_PROBE_WASM` (set by Bazel), else the output of
/// `cargo build --target wasm32-wasip2 -p test-probe-plugin`.
pub(crate) fn probe_component() -> PathBuf {
    let path = std::env::var_os("TEST_PROBE_WASM").map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/wasm32-wasip2/debug/test_probe_plugin.wasm")
        },
        PathBuf::from,
    );
    assert!(
        path.exists(),
        "missing {}: run `cargo build --target wasm32-wasip2 -p test-probe-plugin` first",
        path.display()
    );
    path
}

/// The prebuilt test probe that exports `issues` only: `TEST_PROBE_ISSUES_ONLY_WASM` (set by
/// Bazel), else the output of `cargo build --target wasm32-wasip2 --no-default-features
/// --features issues-only -p test-probe-plugin --target-dir target/probe-issues-only`.
pub(crate) fn issues_only_component() -> PathBuf {
    let path = std::env::var_os("TEST_PROBE_ISSUES_ONLY_WASM").map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/probe-issues-only/wasm32-wasip2/debug/test_probe_plugin.wasm")
        },
        PathBuf::from,
    );
    assert!(
        path.exists(),
        "missing {}: run `cargo build --target wasm32-wasip2 --no-default-features --features issues-only -p test-probe-plugin --target-dir target/probe-issues-only` first",
        path.display()
    );
    path
}

/// The prebuilt test secret store plugin: `TEST_SECRET_STORE_WASM` (set by Bazel), else the
/// output of `cargo build --target wasm32-wasip2 -p test-secret-store-plugin`.
pub(crate) fn test_secret_store_component() -> PathBuf {
    let path = std::env::var_os("TEST_SECRET_STORE_WASM").map_or_else(
        || {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/wasm32-wasip2/debug/test_secret_store_plugin.wasm")
        },
        PathBuf::from,
    );
    assert!(
        path.exists(),
        "missing {}: run `cargo build --target wasm32-wasip2 -p test-secret-store-plugin` first",
        path.display()
    );
    path
}

fn fake_backends(pool: &PgPool) -> WebBackends {
    WebBackends {
        receiver: None,
        forges: df_core::routing::ForgeRoutes::default(),
        forge: Arc::new(df_core::testing::FakeForgeClient::new()),
        provider: Arc::new(df_core::testing::FakeSandboxProvider::new()),
        webhooks: df_web::webhooks::Webhooks::new(
            Arc::new(AcceptingWebhooks),
            &opentelemetry::global::meter("test"),
        ),
        secrets: df_core::SecretStores::new(
            df_core::SecretStoreRouter::new(Arc::new(df_core::testing::FakeSecretStore::new())),
            Duration::ZERO,
            df_core::GeneratedSecrets::Kubernetes,
        ),
        oauth: Arc::new(UnusedConnector),
        data_keys: Arc::new(df_db::data_keys::DataKeys::new(
            pool.clone(),
            df_core::DefaultSecretStore::for_tests(
                Arc::new(df_core::testing::FakeSecretStore::new()),
                df_core::GeneratedSecrets::Kubernetes,
            ),
            df_core::config::DataKeyConfig::default(),
        )),
        minion: Arc::new(df_minion::Minion::new(
            Arc::new(minion::NoGatewayService),
            pool.clone(),
            df_minion::Metrics::default(),
        )),
    }
}

/// The UI of these tests connects no credential.
struct UnusedConnector;

#[async_trait::async_trait]
impl df_web::oauth_connect::OAuthConnector for UnusedConnector {
    async fn exchange(
        &self,
        _: &df_db::oauth_clients::Client,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<df_db::oauth_grants::TokenSet, df_core::oauth_connect::ConnectError> {
        Err(df_core::oauth_connect::ConnectError::UnusableCode)
    }

    async fn account(
        &self,
        _: &df_db::oauth_clients::Client,
        _: &df_core::CredentialRef,
        _: secrecy::SecretString,
    ) -> Result<String, df_web::oauth_connect::AccountError> {
        Err(df_web::oauth_connect::AccountError::NoAnswer)
    }

    async fn discover(
        &self,
        _: &df_core::oauth_connect::DiscoverRequest,
    ) -> Result<df_core::oauth_connect::Discovered, df_core::oauth_connect::DiscoveryFailure> {
        Err(df_core::oauth_connect::DiscoveryFailure {
            field: df_core::oauth_connect::DiscoveryField::Url,
            message: "these tests discover nothing".into(),
        })
    }

    async fn register(
        &self,
        _: &df_core::oauth_connect::RegisterRequest,
    ) -> Result<df_core::oauth_connect::Registered, df_core::oauth_connect::DiscoveryFailure> {
        Err(df_core::oauth_connect::DiscoveryFailure {
            field: df_core::oauth_connect::DiscoveryField::Client,
            message: "these tests register nothing".into(),
        })
    }

    async fn client_credentials_token(
        &self,
        _: &df_core::oauth_connect::FirstTokenRequest,
    ) -> Result<df_db::oauth_grants::TokenSet, df_core::oauth_connect::ConnectError> {
        Err(df_core::oauth_connect::ConnectError::UnusableCode)
    }
}

/// Has an endpoint for `forgejo` and accepts every delivery.
struct AcceptingWebhooks;

#[async_trait::async_trait]
impl df_web::webhooks::WebhookIngest for AcceptingWebhooks {
    fn is_loaded(&self, plugin: &str) -> bool {
        plugin == "forgejo"
    }

    fn setup(&self, plugin: &str) -> df_web::webhooks::WebhookSetup {
        if plugin == "forgejo" {
            df_web::webhooks::WebhookSetup::Ready
        } else {
            df_web::webhooks::WebhookSetup::NotLoaded
        }
    }

    fn secret(&self, _plugin: &str) -> Option<secrecy::SecretString> {
        None
    }

    async fn ingest(
        &self,
        _plugin: &str,
        _headers: &[(String, String)],
        _body: &[u8],
        _origin: &df_web::webhooks::Origin,
    ) -> df_web::webhooks::Outcome {
        df_web::webhooks::Outcome::Applied
    }
}

const WEBHOOK_DELIVERY: &str =
    "POST /webhooks/forgejo HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n{}";

fn serve_config(pool: &PgPool, dir: &std::path::Path, tls: Option<&str>) -> InstanceConfig {
    let options = pool.connect_options();
    std::fs::write(dir.join("db-password"), "postgres\n").unwrap();
    let tls = tls.unwrap_or_default();
    let plugin = forgejo_component();
    let yaml = format!(
        "plugins:\n  forgejo:\n    path: {}\ndatabase:\n  host: {}\n  port: {}\n  database: {}\n  user: {}\n  passwordFile: {}/db-password\n  schema: public\nruns:\n  chatKeepAliveSeconds: 1800\nsandbox:\n  runtimeImage: r\n  issuerName: i\n  readOnlyDataSizeLimit: 10Gi\n  gitNetworkTimeoutSeconds: 1800\n  sharedDirSizeLimit: 1Gi\n  sidecarDefaultResources: {{}}\n{tls}",
        plugin.display(),
        options.get_host(),
        options.get_port(),
        options.get_database().unwrap(),
        options.get_username(),
        dir.display(),
    );
    InstanceConfig::from_yaml_str(&yaml).unwrap()
}

#[tokio::test]
async fn serve_runs_the_agent_port_next_to_the_ui_port() -> anyhow::Result<()> {
    use df_agent_channel::testing::{POD_SAN, RuntimeClient, TestServer};
    use df_tls::testing::TestPki;

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;

    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let dir = tempfile::tempdir()?;
    let files = pki.write_server_tls(dir.path())?;
    let tls = format!(
        "agent:\n  tls:\n    certFile: {}\n    keyFile: {}\n    clientCaFile: {}\n",
        files.cert_file.display(),
        files.key_file.display(),
        files.client_ca_file.display(),
    );
    let cfg = serve_config(&pool, dir.path(), Some(&tls));

    let listeners = bind_four().await?;
    let (http_addr, health_addr, agent_addr) = (
        listeners.http.local_addr()?,
        listeners.health.local_addr()?,
        listeners.agent.local_addr()?,
    );
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let control_plane = tokio::spawn(serve(
        cfg,
        UnconfiguredBackend,
        listeners,
        DevOptions::default(),
        async {
            stopped.await.ok();
        },
    ));

    // The health port answers the probes, the UI port does not.
    assert!(
        http_status(health_addr, "/healthz")
            .await?
            .ends_with("200 OK")
    );
    assert!(
        http_status(http_addr, "/healthz")
            .await?
            .ends_with("404 Not Found")
    );

    // Agent port does mTLS and authenticates against the provider: the placeholder provider
    // knows no sandbox, so a valid client certificate is rejected as unauthenticated.
    let client = pki.pod_client(POD_SAN).map_err(anyhow::Error::from_boxed)?;
    let channel = TestServer::channel_to(agent_addr, &pki, Some(&client)).await?;
    let status = RuntimeClient::open(channel)
        .await
        .err()
        .expect("no sandbox is known");
    assert_eq!(status.code(), tonic::Code::Unauthenticated);

    stop.send(()).ok();
    control_plane.await??;
    Ok(())
}

#[tokio::test]
async fn serve_requires_agent_tls_configuration() -> anyhow::Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let dir = tempfile::tempdir()?;
    let cfg = serve_config(&pool, dir.path(), None);
    let listeners = bind_four().await?;
    let health_addr = listeners.health.local_addr()?;
    let err = serve(
        cfg,
        UnconfiguredBackend,
        listeners,
        DevOptions::default(),
        std::future::pending(),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("agent.tls"), "{err}");
    // `serve` dropped the listeners: the health port answers nothing.
    assert!(TcpStream::connect(health_addr).await.is_err());
    Ok(())
}

/// Sends `GET <path>` to `addr` and returns the status line.
async fn http_status(addr: SocketAddr, path: &str) -> anyhow::Result<String> {
    let mut client = TcpStream::connect(addr).await?;
    client
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await?;
    let mut buf = [0_u8; 64];
    let n = client.read(&mut buf).await?;
    Ok(std::str::from_utf8(&buf[..n])?
        .lines()
        .next()
        .unwrap_or_default()
        .to_string())
}

/// A config file whose ports are `0` (the OS picks one), except the two health ports.
fn ports_config(
    dir: &std::path::Path,
    server_health: u16,
    gateway_health: u16,
) -> anyhow::Result<PathBuf> {
    std::fs::write(dir.join("db-password"), "postgres\n")?;
    let path = dir.join("config.yaml");
    std::fs::write(
        &path,
        format!(
            "database:\n  host: pg\n  database: d\n  user: u\n  passwordFile: {}/db-password\nserver:\n  httpPort: 0\n  healthPort: {server_health}\n  agentPort: 0\n  internalGrpcPort: 0\ngateway:\n  healthPort: {gateway_health}\n  proxyPort: 0\n  internalGrpcPort: 0\n  gitPort: 0\nruns:\n  chatKeepAliveSeconds: 1800\nsandbox:\n  runtimeImage: r\n  issuerName: i\n  readOnlyDataSizeLimit: 10Gi\n  gitNetworkTimeoutSeconds: 1800\n  sharedDirSizeLimit: 1Gi\n  sidecarDefaultResources: {{}}\nagent:\n  tls:\n    certFile: /c\n    keyFile: /k\n    clientCaFile: /ca\n",
            dir.display(),
        ),
    )?;
    Ok(path)
}

#[tokio::test]
async fn serve_names_the_health_port_when_it_is_in_use() -> anyhow::Result<()> {
    let held = bind_listener("held", 0).await?;
    let port = held.local_addr()?.port();
    let dir = tempfile::tempdir()?;
    let path = ports_config(dir.path(), port, 0)?;
    let err = run_serve_command(
        &path,
        DevOptions::default(),
        logging::LogFormat::Text,
        Signalled::default(),
    )
    .await
    .unwrap_err();
    let text = format!("{err:#}");
    assert!(
        text.contains(&format!("server.healthPort {port}")),
        "{text}"
    );
    Ok(())
}

#[tokio::test]
async fn gateway_names_the_health_port_when_it_is_in_use() -> anyhow::Result<()> {
    let held = bind_listener("held", 0).await?;
    let port = held.local_addr()?.port();
    let dir = tempfile::tempdir()?;
    let path = ports_config(dir.path(), 0, port)?;
    let err = run_gateway_command(&path, Signalled::default())
        .await
        .unwrap_err();
    let text = format!("{err:#}");
    assert!(
        text.contains(&format!("gateway.healthPort {port}")),
        "{text}"
    );
    Ok(())
}

#[tokio::test]
async fn serve_refuses_to_start_when_the_data_key_of_stored_grants_is_unreadable()
-> anyhow::Result<()> {
    use df_tls::testing::TestPki;

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let credential = df_db::catalog::save_credential_ref(
        &pool,
        df_db::catalog::Actor {
            principal: &df_core::Principal::system("test"),
            roles: &[],
        },
        None,
        &df_db::catalog::CredentialRefInput {
            name: "docs-mcp".into(),
            kind: df_core::CredentialKind::OAuth {
                issuer: None,
                resource: None,
            },
        },
    )
    .await?;
    let keys = df_db::data_keys::DataKeys::new(
        pool.clone(),
        df_core::DefaultSecretStore::for_tests(
            Arc::new(df_core::testing::FakeSecretStore::new()),
            df_core::GeneratedSecrets::Kubernetes,
        ),
        df_core::config::DataKeyConfig::default(),
    );
    let client = df_db::oauth_clients::create(
        &pool,
        &keys,
        &df_db::oauth_clients::NewClient {
            credential_ref_id: credential.id.as_uuid(),
            client_id: "c".into(),
            issuer: "https://auth.example.com".into(),
            authorization_endpoint: Some("https://auth.example.com/authorize".into()),
            token_endpoint: "https://auth.example.com/token".into(),
            resource: None,
            scopes: vec![],
            auth: df_db::oauth_clients::TokenEndpointAuth::None,
            secret: df_db::oauth_clients::ClientSecret::None,
            grant_type: df_db::oauth_clients::GrantType::AuthorizationCode,
            block_private_addresses: false,
        },
    )
    .await?;
    sqlx::query(
        "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, obtained_at, expires_at)
         VALUES (gen_random_uuid(), $1, 'instance', '$xchacha20poly1305$k=1$AAAA$AAAA', now(), now() + interval '1 hour')",
    )
    .bind(client.id)
    .execute(&pool)
    .await?;

    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let dir = tempfile::tempdir()?;
    let files = pki.write_server_tls(dir.path())?;
    let tls = format!(
        "agent:\n  tls:\n    certFile: {}\n    keyFile: {}\n    clientCaFile: {}\n",
        files.cert_file.display(),
        files.key_file.display(),
        files.client_ca_file.display(),
    );
    let cfg = serve_config(&pool, dir.path(), Some(&tls));
    let listeners = bind_four().await?;

    // The unconfigured backend has no secret store that holds `df-db-key-1`.
    let err = serve(
        cfg,
        UnconfiguredBackend,
        listeners,
        DevOptions::default(),
        std::future::pending(),
    )
    .await
    .unwrap_err();

    let text = format!("{err:#}");
    assert!(text.contains("k8s://df-db-key-1/key"), "{text}");
    Ok(())
}

async fn get_dev_sa_client() -> Client {
    let token_out = std::process::Command::new("kubectl")
        .args([
            "create",
            "token",
            "dark-factory-control-plane",
            "-n",
            "dark-factory-dev",
        ])
        .output()
        .expect("kubectl create token failed");
    assert!(token_out.status.success());
    let token = String::from_utf8(token_out.stdout)
        .unwrap()
        .trim()
        .to_string();

    let mut config = kube::Config::infer().await.unwrap();
    config.auth_info.client_certificate = None;
    config.auth_info.client_certificate_data = None;
    config.auth_info.client_key = None;
    config.auth_info.client_key_data = None;
    config.auth_info.token = Some(secrecy::SecretString::from(token));
    Client::try_from(config).unwrap()
}

// Dev-cluster tests (task 4.2): ignored by default, need `kubectl`, a KUBECONFIG pointing at
// the dev cluster with the chart installed in `dark-factory-dev`, and a PostgreSQL container.

#[tokio::test]
#[ignore = "requires dev cluster with RBAC"]
async fn serve_startup_check_refuses_to_start_with_missing_role() -> anyhow::Result<()> {
    let sa_client = get_dev_sa_client().await;
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let dir = tempfile::tempdir()?;
    let pki = df_tls::testing::TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let mut cfg = serve_config(&pool, dir.path(), Some(&agent_tls_yaml(&pki, dir.path())?));
    // The chart's Roles and ClusterRoles only cover `dark-factory-dev-sandboxes`.
    cfg.sandbox.provisioning.namespace = "default".to_string();
    cfg.sandbox.provisioning.instance_namespace = "dark-factory-dev".to_string();

    let listeners = bind_four().await?;
    let err = serve(
        cfg,
        KubernetesBackend {
            client: sa_client,
            log_format: logging::LogFormat::Text,
        },
        listeners,
        DevOptions::default(),
        std::future::pending(),
    )
    .await
    .unwrap_err();

    assert!(
        matches!(
            err.downcast_ref::<df_k8s::StartupCheckError>(),
            Some(df_k8s::StartupCheckError::MissingPermissions { .. })
        ),
        "expected missing permissions, got: {err:#}"
    );
    assert!(
        format!("{err:#}").starts_with("startup check failed"),
        "{err:#}"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires dev cluster with RBAC"]
async fn serve_starts_with_the_charts_rbac() -> anyhow::Result<()> {
    let sa_client = get_dev_sa_client().await;
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let dir = tempfile::tempdir()?;
    let pki = df_tls::testing::TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let mut cfg = serve_config(&pool, dir.path(), Some(&agent_tls_yaml(&pki, dir.path())?));
    cfg.sandbox.provisioning.namespace = "dark-factory-dev-sandboxes".to_string();
    cfg.sandbox.provisioning.instance_namespace = "dark-factory-dev".to_string();

    let listeners = bind_four().await?;
    let health_addr = listeners.health.local_addr()?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let control_plane = tokio::spawn(serve(
        cfg,
        KubernetesBackend {
            client: sa_client,
            log_format: logging::LogFormat::Text,
        },
        listeners,
        DevOptions::default(),
        async {
            stopped.await.ok();
        },
    ));

    // The health port answers only once `serve` got past the startup check; if `serve` had
    // failed, the task would already have finished with an error.
    assert!(
        http_status(health_addr, "/healthz")
            .await?
            .ends_with("200 OK")
    );
    assert!(!control_plane.is_finished(), "serve ended early");

    stop.send(()).ok();
    control_plane.await??;
    Ok(())
}

async fn bind_four() -> anyhow::Result<ControlPlaneListeners> {
    Ok(ControlPlaneListeners {
        http: TcpListener::bind("127.0.0.1:0").await?,
        health: TcpListener::bind("127.0.0.1:0").await?,
        agent: TcpListener::bind("127.0.0.1:0").await?,
        internal: TcpListener::bind("127.0.0.1:0").await?,
    })
}

fn agent_tls_yaml(pki: &df_tls::testing::TestPki, dir: &std::path::Path) -> anyhow::Result<String> {
    let files = pki.write_server_tls(dir)?;
    Ok(format!(
        "agent:\n  tls:\n    certFile: {}\n    keyFile: {}\n    clientCaFile: {}\n",
        files.cert_file.display(),
        files.key_file.display(),
        files.client_ca_file.display(),
    ))
}
