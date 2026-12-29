//! Dark Factory control plane, database migration, and egress gateway binary.

#![cfg_attr(
    test,
    expect(
        clippy::disallowed_methods,
        reason = "test fixtures read and seed the database directly (AGENTS.md, \"Database access\")"
    )
)]

use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use df_agent_channel::{ChannelConfig, ChannelContext};
use df_core::InstanceConfig;
use df_core::config::DEFAULT_CONFIG_PATH;
use df_core::public_address::ProjectTargets;
use df_core::secrets::SecretRules;
use df_core::stop::stop_requested;
use df_db::PgPool;
use df_gateway::git::policy_checks::PolicyChecks;
use df_gateway::git::upstream::ForgeUpstream;
use df_orchestrator::{OrchestratorConfig, OrchestratorContext, Scheduler};
use df_telemetry::logging;
use df_telemetry::otel as telemetry;
use df_tls::TlsReloader;
use kube::Client;
use policy_watch::{PolicyWatchContext, serve_policy_watch};
#[cfg(any(test, feature = "dev-tools"))]
use sandbox::UnconfiguredBackend;
use sandbox::{KubernetesBackend, RelayFlows, SandboxBackend, SandboxWiring};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing::{error, info, warn};

mod credential_tokens;
#[cfg(feature = "dev-tools")]
mod demo_flows;
mod forge;
mod lifecycle_events;
mod minion;
mod oauth_connect;
mod outbox;
mod policy_watch;
mod sandbox;
mod secret_store;
#[cfg(any(test, feature = "dev-tools"))]
mod unconfigured;

/// Time the control plane's listeners get to finish their work after a shutdown signal.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(30);
/// Time the gateway gets to store queued push records after its Git port stopped.
const RECORD_DRAIN_GRACE: Duration = Duration::from_secs(5);

/// When the shutdown signal arrived, set by the command that waited for it; the grace period
/// counts from there.
type Signalled = Arc<OnceLock<Instant>>;

#[derive(Debug, Parser)]
#[command(
    name = "dark-factory",
    version,
    about = "Dark Factory control plane and gateway"
)]
pub struct Cli {
    /// Path to the instance configuration YAML file.
    #[arg(
        long,
        short = 'c',
        global = true,
        env = "DARK_FACTORY_CONFIG",
        default_value = DEFAULT_CONFIG_PATH
    )]
    pub config: PathBuf,

    /// Log output format.
    #[arg(
        long,
        global = true,
        env = "DF_LOG_FORMAT",
        value_name = "DF_LOG_FORMAT",
        value_enum,
        default_value = "text"
    )]
    pub log_format: logging::LogFormat,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum Command {
    /// Run the Dark Factory control plane server.
    Serve {
        #[command(flatten)]
        dev: DevOptions,
    },
    /// Apply embedded PostgreSQL migrations, optional application role management, and grants.
    Migrate,
    /// Run the Dark Factory sandbox egress gateway.
    Gateway,
}

/// Switches for local debugging, present only in a build with the feature `dev-tools`
/// (`just serve-local`); a default build has no such flags.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, clap::Args)]
pub struct DevOptions {
    /// Run without a Kubernetes cluster. The UI works; every sandbox operation (starting a run)
    /// fails.
    #[cfg(feature = "dev-tools")]
    #[arg(long)]
    no_cluster: bool,
    /// Fill the network traffic page with scripted events instead of the gateway pods' (needs
    /// `--no-cluster`): `script` is a mix of allowed, denied and open connections, `bulk` has
    /// 10,000 events.
    #[cfg(feature = "dev-tools")]
    #[arg(
        long,
        value_enum,
        num_args = 0..=1,
        default_missing_value = "script",
        requires = "no_cluster"
    )]
    demo_flows: Option<demo_flows::DemoMode>,
    /// Let project subscriptions use plain `http` and internal addresses (loopback, private,
    /// cluster services): the UI accepts them and the delivery connects to them. For a local
    /// receiver and the e2e suite.
    #[cfg(feature = "dev-tools")]
    #[arg(long)]
    unrestricted_project_subscriptions: bool,
}

impl DevOptions {
    /// Which targets project subscriptions may use; unrestricted only with
    /// `--unrestricted-project-subscriptions`.
    #[cfg(feature = "dev-tools")]
    fn project_targets(self) -> ProjectTargets {
        if self.unrestricted_project_subscriptions {
            ProjectTargets::Unrestricted
        } else {
            ProjectTargets::PublicHttps
        }
    }

    #[cfg(not(feature = "dev-tools"))]
    #[expect(
        clippy::unused_self,
        reason = "same signature as the dev-tools variant"
    )]
    fn project_targets(self) -> ProjectTargets {
        ProjectTargets::PublicHttps
    }

    /// The scripted event source if `--demo-flows` is given.
    #[cfg(feature = "dev-tools")]
    fn demo_flows(self) -> Option<Arc<dyn df_web::egress::FlowSource>> {
        self.demo_flows
            .map(|mode| Arc::new(demo_flows::DemoFlows::new(mode)) as _)
    }

    #[cfg(not(feature = "dev-tools"))]
    #[expect(
        clippy::unused_self,
        reason = "same signature as the dev-tools variant"
    )]
    fn demo_flows(self) -> Option<Arc<dyn df_web::egress::FlowSource>> {
        None
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    // Ignored on purpose: an already installed provider is fine.
    df_tls::ring_provider().install_default().ok();
    let cli = Cli::parse();
    // `migrate` is a short-lived job: no telemetry.
    let component = match cli.command {
        Command::Serve { .. } => Some(telemetry::Component::ControlPlane),
        Command::Gateway => Some(telemetry::Component::Gateway),
        Command::Migrate => None,
    };
    let signalled = Signalled::default();
    let telemetry = match component {
        Some(component) => telemetry::Telemetry::start(component)
            .await
            .map(Some)
            // anyhow renders the cause chain with `{:#}`.
            .map_err(anyhow::Error::from),
        None => Ok(None),
    };
    let telemetry = match telemetry {
        Ok(telemetry) => {
            let mut extra = logging::ExtraLayers::default();
            extra.rust_log.extend(
                telemetry
                    .as_ref()
                    .and_then(telemetry::Telemetry::trace_layer),
            );
            extra.rust_log.extend(
                telemetry
                    .as_ref()
                    .and_then(telemetry::Telemetry::logs_layer),
            );
            extra.own_filter.extend(
                telemetry
                    .as_ref()
                    .and_then(telemetry::Telemetry::queries_layer),
            );
            logging::init_tracing(cli.log_format, extra);
            if let Some(addr) = telemetry
                .as_ref()
                .and_then(telemetry::Telemetry::metrics_addr)
            {
                info!(%addr, "serving Prometheus metrics");
            }
            telemetry
        }
        Err(err) => {
            logging::init_tracing(cli.log_format, logging::ExtraLayers::default());
            error!(
                error = format!("{err:#}"),
                "invalid telemetry configuration"
            );
            return ExitCode::from(1);
        }
    };

    let code = match cli.command {
        Command::Serve { dev } => {
            match run_serve_command(&cli.config, dev, cli.log_format, signalled.clone()).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    error!(error = format!("{err:#}"), "control plane server failed");
                    ExitCode::from(1)
                }
            }
        }
        Command::Migrate => match run_migrate_command(&cli.config).await {
            Ok(()) => {
                info!("database migration completed successfully");
                ExitCode::SUCCESS
            }
            Err(err) => {
                error!(error = format!("{err:#}"), "database migration failed");
                ExitCode::from(1)
            }
        },
        Command::Gateway => match run_gateway_command(&cli.config, signalled.clone()).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                error!(error = format!("{err:#}"), "egress gateway failed");
                ExitCode::from(1)
            }
        },
    };
    if let Some(telemetry) = telemetry {
        let budget = flush_budget(signalled.get().copied(), Instant::now(), SHUTDOWN_GRACE);
        telemetry.shutdown(budget).await;
    }
    code
}

/// Binds `port` on every address; the error names the config `key`, so a port in use is found.
async fn bind_listener(key: &str, port: u16) -> anyhow::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port)))
        .await
        .with_context(|| format!("failed to bind {key} {port}"))
}

/// The listeners of the control plane.
struct ControlPlaneListeners {
    /// The UI, the webhooks and the assets.
    http: TcpListener,
    /// The probes of the kubelet, on a port no Service names.
    health: TcpListener,
    /// The mTLS port of the agents.
    agent: TcpListener,
    /// The mTLS port of the gateways.
    internal: TcpListener,
}

impl ControlPlaneListeners {
    async fn bind(cfg: &InstanceConfig) -> anyhow::Result<Self> {
        Ok(Self {
            http: bind_listener("server.httpPort", cfg.server.http_port).await?,
            health: bind_listener("server.healthPort", cfg.server.health_port).await?,
            agent: bind_listener("server.agentPort", cfg.server.agent_port).await?,
            internal: bind_listener("server.internalGrpcPort", cfg.server.internal_grpc_port)
                .await?,
        })
    }
}

async fn run_migrate_command(config_path: &std::path::Path) -> anyhow::Result<()> {
    let cfg = InstanceConfig::from_file(config_path)?;
    df_db::run_migrate(&cfg.database).await?;
    Ok(())
}

async fn run_serve_command(
    config_path: &std::path::Path,
    dev: DevOptions,
    log_format: logging::LogFormat,
    signalled: Signalled,
) -> anyhow::Result<()> {
    let cfg = InstanceConfig::from_file(config_path)?;
    if cfg.public_url_is_plain_http_remote() {
        tracing::warn!(
            public_url = cfg.public_url.as_ref().map_or("", |url| url.as_str()),
            "publicUrl is plain http on a non-loopback host: session cookies and logins travel unencrypted"
        );
    }
    let listeners = ControlPlaneListeners::bind(&cfg).await?;
    #[cfg(feature = "dev-tools")]
    if dev.no_cluster {
        tracing::warn!("running without a Kubernetes cluster; sandbox operations fail");
        return serve(
            cfg,
            UnconfiguredBackend,
            listeners,
            dev,
            wait_for_shutdown_signal(signalled),
        )
        .await;
    }
    let client = Client::try_default()
        .await
        .context("failed to initialize Kubernetes client")?;
    serve(
        cfg,
        KubernetesBackend { client, log_format },
        listeners,
        dev,
        wait_for_shutdown_signal(signalled),
    )
    .await
}

/// Logs one warning that lists the projects whose image source the instance does not offer; the
/// control plane starts anyway, the tasks of these projects stay queued.
async fn warn_about_projects_without_image(cfg: &InstanceConfig, pool: &PgPool) {
    let projects = match df_db::catalog::list_projects(pool).await {
        Ok(projects) => projects,
        Err(error) => {
            tracing::warn!(error = %error, "could not check the image sources of the projects");
            return;
        }
    };
    let listed = projects.iter().map(|p| (p.key.as_str(), &p.image));
    if let Some(listed) = cfg.image_sources().startup_warning(listed) {
        tracing::warn!(projects = %listed, "projects without a usable image source; their tasks stay queued");
    }
}

/// The agent port's context: the replica's orchestration context plus the port's own parts.
fn channel_context(
    cfg: &InstanceConfig,
    orch: OrchestratorContext,
    metrics: Arc<df_agent_channel::Metrics>,
    approval_types: df_db::requests::ApprovalTypes,
) -> ChannelContext {
    ChannelContext {
        orch,
        config: Arc::new(ChannelConfig::from(cfg)),
        metrics,
        approval_types,
    }
}

/// Runs the control plane on the given listeners until `shutdown` resolves: the UI port, the
/// health port, the mTLS agent port with its run scheduler, and the internal gRPC port.
async fn serve<B, F>(
    cfg: InstanceConfig,
    backend: B,
    sockets: ControlPlaneListeners,
    dev: DevOptions,
    shutdown: F,
) -> anyhow::Result<()>
where
    B: SandboxBackend,
    F: Future<Output = ()>,
{
    let tls_config = cfg
        .agent
        .tls
        .as_ref()
        .context("`agent.tls` (certFile, keyFile, clientCaFile) must be configured")?;
    let (tls, internal_tls) = load_tls_pair(tls_config).await?;
    let delivery = lifecycle_delivery(&cfg, dev.project_targets())?;
    let plugin_engine = df_plugins::PluginEngine::new()?;
    let mut forge_plugins =
        forge::load_forge_plugins(&plugin_engine, &cfg.plugins, cfg.network.allow_plain_http)?;
    let pool = df_db::connect_pool(&cfg.database).await?;
    warn_about_projects_without_image(&cfg, &pool).await;
    let notifier = Arc::new(df_db::Notifier::start(&pool).await?);
    let (stop_tx, stop_rx) = watch::channel(false);
    let wiring = backend
        .start(&cfg, &pool, &notifier, stop_rx.clone())
        .await?;
    let provider = wiring.provider.clone();
    let secrets = secret_store::build(&cfg, &plugin_engine, wiring.kubernetes_secrets.clone())?;
    let oauth = oauth_grants(&cfg, &pool, &secrets).await?;
    // Webhook secrets are generated and read at startup: never from the cache.
    forge_plugins
        .resolve_webhook_secrets(secrets.direct.as_ref())
        .await?;
    let forge_routes = forge_plugins.forge_routes();
    // One token source for the plugin host and the policy snapshot: both use the same token for a
    // credential.
    let routes = forge_plugins.routes().clone();
    let tokens = credential_tokens::build(secrets.credentials.clone(), &routes, &oauth.grants)?;
    let forge = forge::forge_client(forge_plugins, pool.clone(), tokens.clone());
    let flows = dev
        .demo_flows()
        .or_else(|| egress_log_relay(&cfg, tls_config));
    // One registry for the UI (deciding) and the agent channel (raising).
    let approval_types = df_db::requests::ApprovalTypes::builtin();
    let minion = minion::service(&cfg, tls_config, &pool);
    let (web, export_tasks) = web_router(
        &cfg,
        &pool,
        &notifier,
        WebBackends {
            forges: forge_routes,
            forge: forge.clone(),
            provider: provider.clone(),
            webhooks: forge::webhooks(&forge, &pool),
            secrets: secrets.clone(),
            oauth: oauth_connect::Connector::shared(oauth.grants, &forge, &cfg, &oauth.outbound),
            data_keys: oauth.data_keys,
            minion: minion.clone(),
        },
        EgressDeps {
            flows,
            services: wiring.services.clone(),
        },
        approval_types.clone(),
        &delivery,
    )?;
    let metrics: Arc<df_agent_channel::Metrics> = Arc::default();
    let ctx_policy = PolicyWatchContext::new(
        &cfg,
        &pool,
        &notifier,
        df_gateway_control::PolicySources::new(secrets.credentials.clone(), tokens, routes),
        &metrics,
    );
    let orch = OrchestratorContext {
        notifier,
        pool,
        provider,
        forge,
        secrets: secrets.default_store,
        config: Arc::new(OrchestratorConfig::from(&cfg)),
    };
    let ctx = channel_context(&cfg, orch.clone(), metrics, approval_types);

    log_listeners(&cfg, &sockets)?;

    let mut listeners = JoinSet::new();
    let health = (sockets.health, df_web::health_router(orch.pool.clone()));
    spawn_http_ports(&mut listeners, &stop_rx, (sockets.http, web), health);
    spawn_agent_port(&mut listeners, ctx, sockets.agent, tls, stop_rx.clone());
    spawn_leader_tasks(
        &mut listeners,
        &orch,
        &wiring,
        &stop_rx,
        (delivery, oauth.refresh_sweep, minion),
    )?;
    spawn_build_manager(&mut listeners, &cfg, &orch, wiring.builds, stop_rx.clone());
    spawn_scheduler(&mut listeners, orch, stop_rx.clone());
    listeners.spawn(serve_policy_watch(
        cfg.gateway.identity_name(&cfg.instance_name),
        ctx_policy,
        df_tls::mtls_incoming(sockets.internal, internal_tls),
        stop_rx.clone(),
    ));
    for task in wiring.tasks {
        listeners.spawn(task);
    }

    let shutdown = stop_after(shutdown, stop_tx);
    // The running exports get what the listeners leave of the grace; whatever still runs after
    // it is aborted below — its outcome is not recorded and its lease expires (design D11).
    listeners.spawn(wait_for_exports(export_tasks.clone(), stop_rx.clone()));
    let result = supervise_listeners("control plane", listeners, shutdown, SHUTDOWN_GRACE).await;
    export_tasks.abort_all();
    result
}

/// Waits for `shutdown`, then tells every listener to stop.
async fn stop_after(shutdown: impl Future<Output = ()>, stop: watch::Sender<bool>) {
    shutdown.await;
    stop.send_replace(true);
}

/// The shutdown of the exports: once the stop is set, close the tracker and wait for the running
/// exports. The task rides the listeners' supervision, so their grace bounds the wait; whatever
/// still runs when it ends is aborted by the caller — the outcome of an aborted export is not
/// recorded and its lease expires (design D11).
async fn wait_for_exports(export_tasks: df_web::ExportTasks, mut stop: watch::Receiver<bool>) {
    stop_requested(&mut stop).await;
    export_tasks.close();
    export_tasks.wait().await;
}

/// Serves the UI and the health port (each a listener with its router) until `stop` is set.
fn spawn_http_ports(
    listeners: &mut JoinSet<()>,
    stop: &watch::Receiver<bool>,
    ui: (TcpListener, axum::Router),
    health: (TcpListener, axum::Router),
) {
    for ((listener, router), name) in [(ui, "UI"), (health, "health")] {
        listeners.spawn(until_stopped(
            stop.clone(),
            serve_http(listener, router, name),
        ));
    }
}

/// Serves the mTLS agent port until `stop` is set.
fn spawn_agent_port(
    listeners: &mut JoinSet<()>,
    ctx: ChannelContext,
    listener: TcpListener,
    tls: TlsReloader,
    mut stop: watch::Receiver<bool>,
) {
    listeners.spawn(async move {
        let stop = async move { stop_requested(&mut stop).await };
        if let Err(err) = df_agent_channel::serve(ctx, listener, tls, stop).await {
            error!(error = %err, "agent port failed");
        }
    });
}

/// Runs the image build manager of this replica until `stop` is set; without a build provider
/// (image builds are not enabled) nothing runs.
fn spawn_build_manager(
    listeners: &mut JoinSet<()>,
    cfg: &InstanceConfig,
    orch: &OrchestratorContext,
    builds: Option<Arc<dyn df_core::BuildProvider>>,
    mut stop: watch::Receiver<bool>,
) {
    let Some(builds) = builds else {
        return;
    };
    let manager = df_orchestrator::image_builds::BuildManager::new(
        orch.pool.clone(),
        orch.forge.clone(),
        builds,
        orch.notifier.clone(),
        Arc::new(cfg.image_build.clone()),
        cfg.scheduling.tick(),
    );
    listeners.spawn(async move {
        let stop = async move { stop_requested(&mut stop).await };
        manager.run(stop).await;
    });
}

/// Runs the scheduler until `stop` is set.
fn spawn_scheduler(
    listeners: &mut JoinSet<()>,
    orch: OrchestratorContext,
    mut stop: watch::Receiver<bool>,
) {
    listeners.spawn(async move {
        let stop = async move { stop_requested(&mut stop).await };
        Scheduler::new(orch).run(stop).await;
    });
}

/// The clients of what users or remote metadata name, refusing the built-in ranges and
/// `gateway.blockedCidrs`; an invalid CIDR stops the start.
fn outbound_clients(
    cfg: &InstanceConfig,
) -> anyhow::Result<df_orchestrator::outbound::OutboundClients> {
    let blocked = df_core::public_address::BlockedRanges::new(
        cfg.gateway.blocked_cidrs.iter().map(String::as_str),
    )
    .context("invalid `gateway.blockedCidrs`")?;
    Ok(df_orchestrator::outbound::OutboundClients::new(blocked)?)
}

/// The signing key and receiver URL rules of the lifecycle event deliveries.
fn lifecycle_delivery(
    cfg: &InstanceConfig,
    project_targets: ProjectTargets,
) -> anyhow::Result<lifecycle_events::Delivery> {
    let delivery = lifecycle_events::Delivery {
        signing_key: lifecycle_events::load_signing_key(&cfg.lifecycle_events)?,
        project_targets,
    };
    if delivery.project_targets == ProjectTargets::Unrestricted {
        warn!("project subscriptions may target plain http and internal addresses");
    }
    Ok(delivery)
}

/// Logs the ports of the UI, health, agent and internal gRPC listeners.
fn log_listeners(cfg: &InstanceConfig, listeners: &ControlPlaneListeners) -> anyhow::Result<()> {
    info!(
        instance = %cfg.instance_name,
        http_port = listeners.http.local_addr()?.port(),
        health_port = listeners.health.local_addr()?.port(),
        agent_port = listeners.agent.local_addr()?.port(),
        internal_grpc_port = listeners.internal.local_addr()?.port(),
        "starting control plane listeners"
    );
    Ok(())
}

/// What [`oauth_grants`] builds for the OAuth of MCP servers and Forgejo.
struct OAuthWiring {
    grants: Arc<df_orchestrator::oauth::OAuthGrants>,
    data_keys: Arc<df_db::data_keys::DataKeys>,
    /// The leader's sweep that keeps the access tokens refreshed.
    refresh_sweep: df_orchestrator::oauth::RefreshSweep,
    /// The clients of every OAuth request of MCP servers.
    outbound: df_orchestrator::outbound::OutboundClients,
}

/// Checks the data keys of the stored OAuth grants, then builds the access tokens of the grants
/// and the sweep that keeps them refreshed. Call it before anything is served: a data key that
/// cannot read the stored grants stops the start (`specs/oauth-grants`, "Start-up check of data
/// keys"). The outbound clients it builds (from `gateway.blockedCidrs`) are the ones of every
/// OAuth request of MCP servers; the lifecycle event deliveries do not use them.
async fn oauth_grants(
    cfg: &InstanceConfig,
    pool: &PgPool,
    secrets: &df_core::SecretStores,
) -> anyhow::Result<OAuthWiring> {
    let outbound = outbound_clients(cfg)?;
    let data_keys = Arc::new(
        df_db::data_keys::DataKeys::check(pool, &secrets.default_store, cfg.data_key.clone())
            .await?,
    );
    let grants = Arc::new(df_orchestrator::oauth::OAuthGrants::new(
        pool.clone(),
        data_keys.clone(),
        secrets.credentials.clone(),
        Arc::new(df_orchestrator::oauth::HttpTokenEndpoint::new(
            outbound.clone(),
        )),
        cfg.network.allow_plain_http,
    ));
    let refresh_sweep = df_orchestrator::oauth::RefreshSweep::new(pool.clone(), grants.clone());
    Ok(OAuthWiring {
        grants,
        data_keys,
        refresh_sweep,
        outbound,
    })
}

/// Background work only the leader replica does: the volume, task and build retention, the
/// storage metrics, the outbox dispatcher and the OAuth refresh sweep. Each task waits for
/// `is_leader` itself; a backend without leader election (`None`) has none of them. Build
/// retention runs only while image builds are enabled: the build provider exists only then.
fn spawn_leader_tasks(
    listeners: &mut JoinSet<()>,
    ctx: &OrchestratorContext,
    wiring: &SandboxWiring,
    stop: &watch::Receiver<bool>,
    (delivery, refresh_sweep, minion): (
        lifecycle_events::Delivery,
        df_orchestrator::oauth::RefreshSweep,
        Arc<df_minion::Minion>,
    ),
) -> anyhow::Result<()> {
    let Some(is_leader) = wiring.is_leader.clone() else {
        return Ok(());
    };
    let meter = opentelemetry::global::meter("dark-factory");
    let dispatchers = outbox::dispatchers(
        &ctx.pool,
        &ctx.notifier,
        delivery,
        ctx.forge.clone(),
        df_minion::outbox::handlers(minion.clone(), ctx.pool.clone()),
        df_agent_channel::summary::handler(minion, ctx.pool.clone()),
        &ctx.config.scheduling,
        &meter,
    )?;
    for dispatcher in dispatchers {
        let (dispatcher_leader, dispatcher_stop) = (is_leader.clone(), stop.clone());
        listeners.spawn(async move { dispatcher.run(dispatcher_leader, dispatcher_stop).await });
    }
    let (sweep_leader, sweep_stop) = (is_leader.clone(), stop.clone());
    listeners.spawn(async move { refresh_sweep.run(sweep_leader, sweep_stop).await });
    let retention = df_orchestrator::Retention::new(ctx.clone());
    let retention_stop = stop.clone();
    let retention_leader = is_leader.clone();
    listeners.spawn(async move { retention.run(retention_leader, retention_stop).await });
    let storage_metrics = df_orchestrator::StorageMetrics::new(ctx, &meter);
    let storage_metrics_stop = stop.clone();
    let storage_metrics_leader = is_leader.clone();
    listeners.spawn(async move {
        storage_metrics
            .run(storage_metrics_leader, storage_metrics_stop)
            .await;
    });
    let task_retention = df_orchestrator::TaskRetention::new(ctx.clone());
    let task_retention_stop = stop.clone();
    let task_retention_leader = is_leader.clone();
    listeners.spawn(async move {
        task_retention
            .run(task_retention_leader, task_retention_stop)
            .await;
    });
    if let Some(builds) = wiring.builds.clone() {
        let registry = df_orchestrator::image_builds::registry::client::OciRegistryClient::new()
            .context("build the OCI registry client")?;
        let build_retention = df_orchestrator::BuildRetention::new(
            ctx.pool.clone(),
            builds,
            Arc::new(registry),
            Arc::new(ctx.config.image_build.clone()),
        );
        let build_retention_stop = stop.clone();
        listeners.spawn(async move {
            build_retention.run(is_leader, build_retention_stop).await;
        });
    }
    Ok(())
}

pub(crate) async fn until_stopped(
    mut stop: watch::Receiver<bool>,
    task: impl std::future::Future<Output = ()>,
) {
    tokio::select! {
        () = task => {}
        () = stop_requested(&mut stop) => {}
    }
}

async fn run_gateway_command(
    config_path: &std::path::Path,
    signalled: Signalled,
) -> anyhow::Result<()> {
    let cfg = InstanceConfig::from_file(config_path)?;
    let tls = cfg
        .agent
        .tls
        .clone()
        .context("`agent.tls` (certFile, keyFile, clientCaFile) must be configured")?;
    let health_listener = bind_listener("gateway.healthPort", cfg.gateway.health_port).await?;
    let proxy_listener = bind_listener("gateway.proxyPort", cfg.gateway.proxy_port).await?;
    let internal_listener =
        bind_listener("gateway.internalGrpcPort", cfg.gateway.internal_grpc_port).await?;
    let git_listener = bind_listener("gateway.gitPort", cfg.gateway.git_port).await?;
    let git_tls = git_server_tls(&tls).await?;
    let control_plane_name = cfg.gateway.control_plane_name(&cfg.instance_name);
    let mirror_dir = cfg.gateway.mirror_dir.clone();
    let max_push_size = cfg.gateway.max_push_size_bytes;
    // Kubernetes sets HOSTNAME to the pod name.
    let pod = std::env::var("HOSTNAME").unwrap_or_else(|_| "gateway".to_string());

    info!(
        instance = %cfg.instance_name,
        %pod,
        health_port = cfg.gateway.health_port,
        proxy_port = cfg.gateway.proxy_port,
        internal_grpc_port = cfg.gateway.internal_grpc_port,
        git_port = cfg.gateway.git_port,
        "starting gateway listeners"
    );

    let settings = gateway_settings(&cfg, pod, &control_plane_name);
    let mut outside = df_gateway::gateway::Outside {
        connector: Arc::new(df_gateway::link::MtlsConnector::new(
            tls_paths(&tls),
            control_plane_name,
        )),
        resolver: Arc::new(df_gateway::resolve::SystemResolver::new()?),
        dialer: Arc::new(df_gateway::proxy::TcpDialer),
        complete: None,
    };
    let tail = df_tls::mtls_incoming(
        internal_listener,
        TlsReloader::load(&tls_paths(&tls)).await?,
    );

    let (shutdown, signals) = cancel_on_shutdown_signal(signalled);
    let (policy_tx, policy_rx) = watch::channel(None);
    let upstream_connector = gateway_upstream_connector(&cfg.network)?;
    let upstream = ForgeUpstream::from_connector(upstream_connector.clone());
    let mirrors =
        df_gateway::git::mirror::Mirrors::new(mirror_dir.clone(), upstream_connector.clone());
    let recorder = Arc::new(df_gateway::git::records::GrpcRecorder::new(
        outside.connector.clone(),
        settings.control_plane.clone(),
        settings.pod.clone(),
        df_gateway::git::records::RetryPolicy::default(),
    ));
    let checks = Arc::new(PolicyChecks::new(SecretRules::builtin()?));
    let push = df_gateway::git::push::Push::new(Arc::new(mirrors), &mirror_dir, max_push_size)
        .with_checks(checks)
        .with_recorder(recorder.clone());
    let (inference, usage) = inference_endpoint(
        &mut outside,
        &settings,
        upstream_connector.clone(),
        &policy_rx,
    );
    let (mcp, calls) = df_gateway::mcp::start(&outside, &settings, upstream_connector)
        .context("invalid `gateway.blockedCidrs`")?;
    let janitor = tokio::spawn(mcp.clone().run_janitor(policy_rx.clone(), shutdown.clone()));
    let git = Arc::new(
        df_gateway::git::server::GitEndpoint::new(policy_rx, Arc::new(upstream), Arc::new(push))
            .with_inference(inference)
            .with_mcp(mcp.clone()),
    );
    let git_task = tokio::spawn(git.serve(
        git_listener,
        Arc::new(git_tls),
        shutdown.clone().cancelled_owned(),
    ));
    let result = df_gateway::gateway::run(
        settings,
        policy_tx,
        outside,
        health_listener,
        proxy_listener,
        tail,
        shutdown.clone(),
    )
    .await;
    // The Git port stops with the rest of the gateway, also when that stopped on an error.
    shutdown.cancel();
    if let Err(error) = git_task.await {
        error!(%error, "git endpoint task failed");
    }
    recorder.shutdown(RECORD_DRAIN_GRACE).await;
    usage.shutdown(RECORD_DRAIN_GRACE).await;
    calls.shutdown(RECORD_DRAIN_GRACE).await;
    mcp.shutdown(RECORD_DRAIN_GRACE).await;
    janitor.abort();
    signals.abort();
    Ok(result?)
}

/// A token that is cancelled when the process is told to stop, and the task that waits for it.
fn cancel_on_shutdown_signal(
    signalled: Signalled,
) -> (
    tokio_util::sync::CancellationToken,
    tokio::task::JoinHandle<()>,
) {
    let shutdown = tokio_util::sync::CancellationToken::new();
    let signal = shutdown.clone();
    let signals = tokio::spawn(async move {
        wait_for_shutdown_signal(signalled).await;
        info!("received shutdown signal; stopping the gateway");
        signal.cancel();
    });
    (shutdown, signals)
}

/// The TLS settings of the Git port. Fails at startup instead of on the first connection.
async fn git_server_tls(
    tls: &df_core::config::AgentTlsConfig,
) -> anyhow::Result<df_gateway::git::server::ServerTls> {
    let git_tls =
        df_gateway::git::server::ServerTls::new(tls.cert_file.clone(), tls.key_file.clone());
    git_tls.acceptor().await?;
    Ok(git_tls)
}

/// The settings of a gateway pod called `pod`.
fn gateway_settings(
    cfg: &InstanceConfig,
    pod: String,
    control_plane_name: &str,
) -> df_gateway::gateway::Settings {
    df_gateway::gateway::Settings {
        pod,
        control_plane: format!("{control_plane_name}:{}", cfg.server.internal_grpc_port),
        buffer_size: cfg.gateway.buffer_size,
        buffer_max_age: cfg.gateway.buffer_max_age(),
        blocked_cidrs: cfg.gateway.blocked_cidrs.clone(),
        hold: cfg.gateway.hold(),
        retry: df_gateway::watch::RETRY_INTERVAL,
        control_plane_name: Some(control_plane_name.to_owned()),
        metrics: Arc::default(),
    }
}

/// The inference endpoint of a gateway pod and the reporter that sends its usage records. Also
/// sets the `Inference.Complete` service of `outside`, which reports through the same reporter.
fn inference_endpoint(
    outside: &mut df_gateway::gateway::Outside,
    settings: &df_gateway::gateway::Settings,
    connector: df_gateway::upstream::UpstreamConnector,
    policy: &watch::Receiver<Option<Arc<df_gateway::policy::Policy>>>,
) -> (
    Arc<df_gateway::inference::Inference>,
    Arc<df_gateway::inference::report::UsageReporter>,
) {
    let usage = Arc::new(df_gateway::inference::report::UsageReporter::new(
        outside.connector.clone(),
        settings.control_plane.clone(),
        settings.pod.clone(),
        settings.metrics.clone(),
        df_gateway::inference::report::Timing::default(),
    ));
    outside.complete = Some(df_gateway::inference::complete::CompleteService::new(
        connector.clone(),
        usage.clone(),
        settings.metrics.clone(),
        policy.clone(),
    ));
    let inference = Arc::new(df_gateway::inference::Inference::new(
        connector,
        usage.clone(),
        settings.metrics.clone(),
    ));
    (inference, usage)
}

/// The gateway's connection settings for upstreams (forges for Git, model providers for inference),
/// with a startup warning if plain HTTP is on.
fn gateway_upstream_connector(
    network: &df_core::config::NetworkConfig,
) -> anyhow::Result<df_gateway::upstream::UpstreamConnector> {
    if network.allow_plain_http {
        warn!(
            setting = "network.allowPlainHttp",
            "plain HTTP allowed for Git and inference routes: the forge and model provider credentials may travel unencrypted; use it for throwaway clusters only"
        );
    }
    Ok(df_gateway::upstream::UpstreamConnector::new()
        .context("failed to build the TLS client for upstreams")?
        .allowing_plain_http(network.allow_plain_http))
}

/// Runs until `shutdown` resolves or a listener exits. After a shutdown the listeners get `grace`
/// to finish (they must have been told to stop by then), the rest is aborted.
async fn supervise_listeners<F>(
    component: &str,
    mut listeners: JoinSet<()>,
    shutdown: F,
    grace: Duration,
) -> anyhow::Result<()>
where
    F: std::future::Future<Output = ()>,
{
    tokio::select! {
        () = shutdown => {
            info!(component, "received shutdown signal; terminating listeners");
            if !grace.is_zero() {
                let finished = async { while listeners.join_next().await.is_some() {} };
                if tokio::time::timeout(grace, finished).await.is_err() {
                    error!(component, "listeners still running after the grace period");
                }
            }
            listeners.abort_all();
            Ok(())
        }
        Some(res) = listeners.join_next() => {
            listeners.abort_all();
            match res {
                Ok(()) => Err(anyhow::anyhow!("a {component} listener exited unexpectedly")),
                Err(err) => Err(anyhow::anyhow!("a {component} listener panicked or failed: {err}")),
            }
        }
    }
}

/// The router of the UI port: the full UI if `auth` is configured, otherwise only the assets and
/// `/lifecycle-events/public-key`. The webhook route is on it either way. The probes are on the
/// health port, not here. Returns the export tracker of the router's state next to the router:
/// one tracker owns every export of this replica, and the server's shutdown closes it and waits
/// for the running exports within the grace (`CODING_STANDARDS.md`, "Concurrency").
fn web_router(
    cfg: &InstanceConfig,
    pool: &PgPool,
    notifier: &Arc<df_db::Notifier>,
    backends: WebBackends,
    egress: EgressDeps,
    approval_types: df_db::requests::ApprovalTypes,
    delivery: &lifecycle_events::Delivery,
) -> anyhow::Result<(axum::Router, df_web::ExportTasks)> {
    // Checked even without `auth`: a typo in a theme name or a language name fails startup.
    let code_theme = web_code_theme(cfg)?;
    web_preload_code_languages(cfg)?;
    let lifecycle_public_key = delivery
        .signing_key
        .as_ref()
        .map(|key| Arc::from(key.public_key()));
    let webhook_receiver = backends.webhooks.receiver();
    let webhooks = df_web::webhooks::routes(backends.webhooks);
    let Some(auth) = &cfg.auth else {
        tracing::warn!("`auth` is not configured; the web UI is disabled");
        return Ok((
            df_web::base_router(lifecycle_public_key).merge(webhooks),
            df_web::ExportTasks::default(),
        ));
    };
    // `InstanceConfig::from_yaml_str` guarantees `publicUrl` next to `auth`.
    let public_url = cfg
        .public_url
        .clone()
        .context("`publicUrl` is required when `auth` is set")?;
    let oidc = df_web::auth::OidcClient::new(auth, public_url.as_str())
        .context("invalid `auth` configuration")?;
    let export_tasks = df_web::ExportTasks::default();
    Ok((
        df_web::router(df_web::WebState {
            image_sources: cfg.image_sources(),
            pool: pool.clone(),
            notifier: notifier.clone(),
            oidc: Arc::new(oidc),
            forges: backends.forges,
            forge: backends.forge,
            provider: backends.provider,
            sidecar_defaults: cfg
                .sandbox
                .provisioning
                .sidecar_default_resources
                .clone()
                .unwrap_or_default(),
            flows: egress.flows,
            services: egress.services,
            show_hidden_blocks: cfg.web.show_hidden_blocks,
            code_theme,
            allow_plain_http: cfg.network.allow_plain_http,
            max_auto_resumes: cfg.runs.max_auto_resumes,
            approval_types,
            version: df_telemetry::VERSION.to_string(),
            clock: Arc::new(df_web::auth::SystemClock),
            events: df_db::lifecycle_events::EventSinks::new(&cfg.lifecycle_events),
            lifecycle_public_key,
            project_targets: delivery.project_targets,
            public_url: Some(public_url),
            webhooks: webhook_receiver,
            secrets: backends.secrets,
            oauth: backends.oauth,
            data_keys: backends.data_keys,
            minion: backends.minion,
            export_permits: df_web::export_permits(),
            export_timing: df_web::ExportTiming::default(),
            export_tasks: export_tasks.clone(),
        })
        .merge(webhooks),
        export_tasks,
    ))
}

/// The code theme of `web.codeTheme`; an unknown theme name is an error. With the default
/// themes (`Dark Factory`) there is no override stylesheet.
fn web_code_theme(cfg: &InstanceConfig) -> anyhow::Result<df_web::markdown::CodeTheme> {
    df_web::markdown::CodeTheme::new(&cfg.web.code_theme.light, &cfg.web.code_theme.dark)
        .context("invalid `web.codeTheme`")
}

/// The preloaded code languages of `web.preloadCodeLanguages` (D5); an unknown name is an error
/// that names the option and the valid names. Called before the listeners serve, so the grammars
/// compile before the first request.
fn web_preload_code_languages(cfg: &InstanceConfig) -> anyhow::Result<()> {
    Ok(df_web::highlight::preload(&cfg.web.preload_code_languages)?)
}

/// The forges and the sandbox provider the task pages act on, the Secret store of the persona
/// signing keys and the webhook receiver.
struct WebBackends {
    forges: df_core::routing::ForgeRoutes,
    forge: Arc<dyn df_core::ForgeClient>,
    provider: Arc<dyn df_core::SandboxProvider>,
    webhooks: df_web::webhooks::Webhooks,
    secrets: df_core::SecretStores,
    /// Connects `oauth` credential references.
    oauth: Arc<dyn df_web::oauth_connect::OAuthConnector>,
    /// Seals the grants a connect stores.
    data_keys: Arc<df_db::data_keys::DataKeys>,
    /// The factory minion of the 🪄 buttons.
    minion: Arc<df_minion::Minion>,
}

/// What the egress pages need from the outside.
#[derive(Default)]
struct EgressDeps {
    flows: Option<Arc<dyn df_web::egress::FlowSource>>,
    services: Option<Arc<dyn df_web::egress::ServiceLookup>>,
}

/// The PEM files of `agent.tls`, as `df-tls` takes them.
fn tls_paths(config: &df_core::config::AgentTlsConfig) -> df_tls::TlsPaths {
    df_tls::TlsPaths {
        cert_file: config.cert_file.clone(),
        key_file: config.key_file.clone(),
        client_ca_file: config.client_ca_file.clone(),
    }
}

/// Two reloaders over the PEM files of `agent.tls`: one for the agent port, one for the internal
/// port.
async fn load_tls_pair(
    config: &df_core::config::AgentTlsConfig,
) -> Result<(TlsReloader, TlsReloader), df_tls::TlsError> {
    let paths = tls_paths(config);
    Ok((
        TlsReloader::load(&paths).await?,
        TlsReloader::load(&paths).await?,
    ))
}

/// The relay to the gateway pods; none without `gateway.headlessService`.
fn egress_log_relay(
    cfg: &InstanceConfig,
    tls: &df_core::config::AgentTlsConfig,
) -> Option<Arc<dyn df_web::egress::FlowSource>> {
    let service = cfg.gateway.headless_service.as_deref()?;
    let connector = df_gateway::link::MtlsConnector::new(
        tls_paths(tls),
        cfg.gateway.identity_name(&cfg.instance_name),
    );
    let directory = df_gateway_control::DnsDirectory::new(
        service,
        cfg.gateway.internal_grpc_port,
        Arc::new(connector),
    );
    let relay = df_gateway_control::Relay::new(
        Arc::new(directory),
        df_gateway_control::relay::DISCOVERY_INTERVAL,
    )
    .with_max_age(cfg.gateway.buffer_max_age());
    Some(Arc::new(RelayFlows(relay)))
}

/// Serves `router` with a span per request until the listener fails.
async fn serve_http(listener: TcpListener, router: axum::Router, name: &str) {
    // The body span inside the request span: a child of `http.request` that stays open while
    // the response body streams, outside the compression layer of the UI router.
    let router = router
        .layer(axum::middleware::from_fn(
            df_telemetry::http::response_body_span,
        ))
        .layer(axum::middleware::from_fn(df_telemetry::http::request_span));
    if let Err(err) = axum::serve(listener, router).await {
        error!(error = %err, listener = name, "listener failed");
    }
}

/// What is left of `grace` for the telemetry flush: listeners and flush share one deadline, so
/// the process never outlives the grace period of the platform. No signal: the whole grace.
fn flush_budget(signalled: Option<Instant>, now: Instant, grace: Duration) -> Duration {
    signalled.map_or(grace, |at| {
        grace.saturating_sub(now.saturating_duration_since(at))
    })
}

/// Resolves on the shutdown signal and records when it arrived.
async fn wait_for_shutdown_signal(signalled: Signalled) {
    wait_for_signal().await;
    // Ignored on purpose: only the first signal starts the clock.
    signalled.set(Instant::now()).ok();
}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        // Both outcomes (signal, handler error) mean: shut down.
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests;
