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
use df_db::PgPool;
use df_gateway::git::policy_checks::PolicyChecks;
use df_gateway::git::secret_rules::SecretRules;
use df_gateway::git::upstream::ForgeUpstream;
use df_orchestrator::{OrchestratorConfig, OrchestratorContext, Scheduler};
use df_telemetry::logging;
use df_telemetry::otel as telemetry;
use df_tls::TlsReloader;
use kube::Client;
#[cfg(any(test, feature = "dev-tools"))]
use sandbox::UnconfiguredBackend;
use sandbox::{KubernetesBackend, RelayFlows, SandboxBackend, SandboxWiring};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing::{error, info, warn};

#[cfg(feature = "dev-tools")]
mod demo_flows;
mod forge;
mod lifecycle_events;
mod outbox;
mod sandbox;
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
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();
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
            let layer = telemetry
                .as_ref()
                .and_then(telemetry::Telemetry::trace_layer);
            logging::init_tracing(cli.log_format, layer);
            if let Some(addr) = telemetry
                .as_ref()
                .and_then(telemetry::Telemetry::metrics_addr)
            {
                info!(%addr, "serving Prometheus metrics");
            }
            telemetry
        }
        Err(err) => {
            logging::init_tracing(cli.log_format, None);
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

async fn bind_listener(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await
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
    let http_listener = bind_listener(cfg.server.http_port).await?;
    let agent_listener = bind_listener(cfg.server.agent_port).await?;
    let internal_listener = bind_listener(cfg.server.internal_grpc_port).await?;
    #[cfg(feature = "dev-tools")]
    if dev.no_cluster {
        tracing::warn!("running without a Kubernetes cluster; sandbox operations fail");
        return serve(
            cfg,
            UnconfiguredBackend,
            http_listener,
            agent_listener,
            internal_listener,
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
        http_listener,
        agent_listener,
        internal_listener,
        dev,
        wait_for_shutdown_signal(signalled),
    )
    .await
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

/// Runs the control plane on the given listeners until `shutdown` resolves: UI/health port, the
/// mTLS agent port with its run scheduler, and the internal gRPC port.
async fn serve<B, F>(
    cfg: InstanceConfig,
    backend: B,
    http_listener: TcpListener,
    agent_listener: TcpListener,
    internal_listener: TcpListener,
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
    let notifier = Arc::new(df_db::Notifier::start(&pool).await?);

    let (stop_tx, stop_rx) = watch::channel(false);

    let SandboxWiring {
        provider,
        secrets,
        tasks: sandbox_tasks,
        services,
        is_leader,
    } = backend
        .start(&cfg, &pool, &notifier, stop_rx.clone())
        .await?;

    forge_plugins
        .resolve_webhook_secrets(secrets.as_ref())
        .await?;
    let forge_routes = forge_plugins.forge_routes();
    let forge = forge::forge_client(forge_plugins, pool.clone(), secrets.clone());
    let flows = dev
        .demo_flows()
        .or_else(|| egress_log_relay(&cfg, tls_config));
    // One registry for the UI (deciding) and the agent channel (raising).
    let approval_types = df_db::requests::ApprovalTypes::builtin();
    let web = web_router(
        &cfg,
        &pool,
        &notifier,
        WebBackends {
            forges: forge_routes,
            forge: forge.clone(),
            provider: provider.clone(),
            webhooks: forge::webhooks(&forge, &pool),
            secrets: secrets.clone(),
        },
        EgressDeps { flows, services },
        approval_types.clone(),
        &delivery,
    )?;
    let metrics: Arc<df_agent_channel::Metrics> = Arc::default();
    let ctx_policy = PolicySources::new(&cfg, &pool, &notifier, &secrets, &metrics);
    let orch = OrchestratorContext {
        notifier,
        pool,
        provider,
        forge,
        secrets,
        config: Arc::new(OrchestratorConfig::from(&cfg)),
    };
    let ctx = channel_context(&cfg, orch.clone(), metrics, approval_types);

    let http_port = http_listener.local_addr()?.port();
    let agent_port = agent_listener.local_addr()?.port();
    let internal_port = internal_listener.local_addr()?.port();
    info!(
        instance = %cfg.instance_name,
        http_port,
        agent_port,
        internal_grpc_port = internal_port,
        "starting control plane listeners"
    );

    let shutdown = async move {
        shutdown.await;
        stop_tx.send_replace(true);
    };

    let mut listeners = JoinSet::new();
    listeners.spawn(until_stopped(stop_rx.clone(), serve_ui(http_listener, web)));
    let agent_ctx = ctx.clone();
    let agent_stop = stop_rx.clone();
    listeners.spawn(async move {
        if let Err(err) =
            df_agent_channel::serve(agent_ctx, agent_listener, tls, stopped(agent_stop)).await
        {
            error!(error = %err, "agent port failed");
        }
    });
    let scheduler_stop = stop_rx.clone();
    if let Some(is_leader) = is_leader {
        spawn_leader_tasks(&mut listeners, &orch, is_leader, &stop_rx, delivery)?;
    }
    listeners.spawn(async move { Scheduler::new(orch).run(stopped(scheduler_stop)).await });
    listeners.spawn(serve_policy_watch(
        cfg.gateway.identity_name(&cfg.instance_name),
        ctx_policy,
        df_tls::mtls_incoming(internal_listener, internal_tls),
        stop_rx.clone(),
    ));
    for task in sandbox_tasks {
        listeners.spawn(task);
    }

    supervise_listeners("control plane", listeners, shutdown, SHUTDOWN_GRACE).await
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

/// Background work only the leader replica does: retention and the outbox dispatcher. Each task
/// waits for `is_leader` itself.
fn spawn_leader_tasks(
    listeners: &mut JoinSet<()>,
    ctx: &OrchestratorContext,
    is_leader: watch::Receiver<bool>,
    stop: &watch::Receiver<bool>,
    delivery: lifecycle_events::Delivery,
) -> anyhow::Result<()> {
    let meter = opentelemetry::global::meter("dark-factory");
    let dispatcher = outbox::dispatcher(
        &ctx.pool,
        &ctx.notifier,
        delivery,
        ctx.forge.clone(),
        &ctx.config.scheduling,
        &meter,
    )?;
    let (dispatcher_leader, dispatcher_stop) = (is_leader.clone(), stop.clone());
    listeners.spawn(async move { dispatcher.run(dispatcher_leader, dispatcher_stop).await });
    let retention = df_orchestrator::Retention::new(ctx.clone());
    let retention_stop = stop.clone();
    listeners.spawn(async move { retention.run(is_leader, retention_stop).await });
    Ok(())
}

/// Resolves once `stop` was set.
async fn stopped(mut stop: watch::Receiver<bool>) {
    // An error means the sender is gone, which is a stop as well.
    stop.wait_for(|stop| *stop).await.ok();
}

pub(crate) async fn until_stopped(
    stop: watch::Receiver<bool>,
    task: impl std::future::Future<Output = ()>,
) {
    tokio::select! {
        () = task => {}
        () = stopped(stop) => {}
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
    let health_listener = bind_listener(cfg.gateway.health_port).await?;
    let proxy_listener = bind_listener(cfg.gateway.proxy_port).await?;
    let internal_listener = bind_listener(cfg.gateway.internal_grpc_port).await?;
    let git_listener = bind_listener(cfg.gateway.git_port).await?;
    let git_tls =
        df_gateway::git::server::ServerTls::new(tls.cert_file.clone(), tls.key_file.clone());
    // Fails at startup instead of on the first connection.
    git_tls.acceptor().await?;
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
    let outside = df_gateway::gateway::Outside {
        connector: Arc::new(df_gateway::link::MtlsConnector::new(
            tls_paths(&tls),
            control_plane_name,
        )),
        resolver: Arc::new(df_gateway::resolve::SystemResolver::new()?),
        dialer: Arc::new(df_gateway::proxy::TcpDialer),
    };
    let tail = df_tls::mtls_incoming(
        internal_listener,
        TlsReloader::load(&tls_paths(&tls)).await?,
    );

    let shutdown = tokio_util::sync::CancellationToken::new();
    let signal = shutdown.clone();
    let signals = tokio::spawn(async move {
        wait_for_shutdown_signal(signalled).await;
        info!("received shutdown signal; stopping the gateway");
        signal.cancel();
    });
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
    let (inference, usage) = inference_endpoint(&outside, &settings, upstream_connector.clone());
    let (mcp, calls) = df_gateway::mcp::start(&outside, &settings, upstream_connector)
        .context("invalid `gateway.blockedCidrs`")?;
    let janitor = tokio::spawn(mcp.clone().run_janitor(policy_rx.clone(), shutdown.clone()));
    let git = Arc::new(
        df_gateway::git::server::GitEndpoint::new(policy_rx, Arc::new(upstream), Arc::new(push))
            .with_inference(inference)
            .with_mcp(mcp),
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
    janitor.abort();
    signals.abort();
    Ok(result?)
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
        retry: df_gateway::watch::RETRY_INTERVAL,
        control_plane_name: Some(control_plane_name.to_owned()),
        metrics: Arc::default(),
    }
}

/// The inference endpoint of a gateway pod and the reporter that sends its usage records.
fn inference_endpoint(
    outside: &df_gateway::gateway::Outside,
    settings: &df_gateway::gateway::Settings,
    connector: df_gateway::upstream::UpstreamConnector,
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
            info!("received shutdown signal; terminating {component} listeners");
            if !grace.is_zero() {
                let finished = async { while listeners.join_next().await.is_some() {} };
                if tokio::time::timeout(grace, finished).await.is_err() {
                    error!("{component} listeners still running after the grace period");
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

/// The router of the UI port: the full UI if `auth` is configured, otherwise only health checks
/// and assets. The webhook route is on it either way.
fn web_router(
    cfg: &InstanceConfig,
    pool: &PgPool,
    notifier: &Arc<df_db::Notifier>,
    backends: WebBackends,
    egress: EgressDeps,
    approval_types: df_db::requests::ApprovalTypes,
    delivery: &lifecycle_events::Delivery,
) -> anyhow::Result<axum::Router> {
    // Checked even without `auth`: a typo in a theme name fails startup.
    let code_theme = web_code_theme(cfg)?;
    let lifecycle_public_key = delivery
        .signing_key
        .as_ref()
        .map(|key| Arc::from(key.public_key()));
    let webhook_receiver = backends.webhooks.receiver();
    let webhooks = df_web::webhooks::routes(backends.webhooks);
    let Some(auth) = &cfg.auth else {
        tracing::warn!("`auth` is not configured; the web UI is disabled");
        return Ok(df_web::base_router(pool.clone(), lifecycle_public_key).merge(webhooks));
    };
    // `InstanceConfig::from_yaml_str` guarantees `publicUrl` next to `auth`.
    let public_url = cfg
        .public_url
        .clone()
        .context("`publicUrl` is required when `auth` is set")?;
    let oidc = df_web::auth::OidcClient::new(auth, public_url.as_str())
        .context("invalid `auth` configuration")?;
    Ok(df_web::router(df_web::WebState {
        pool: pool.clone(),
        notifier: notifier.clone(),
        oidc: Arc::new(oidc),
        forges: backends.forges,
        forge: backends.forge,
        provider: backends.provider,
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
    })
    .merge(webhooks))
}

/// The code theme stylesheet of `web.codeTheme`; an unknown theme name is an error.
fn web_code_theme(cfg: &InstanceConfig) -> anyhow::Result<df_web::markdown::CodeTheme> {
    df_web::markdown::CodeTheme::new(&cfg.web.code_theme.light, &cfg.web.code_theme.dark)
        .context("invalid `web.codeTheme`")
}

/// The forges and the sandbox provider the task pages act on, the Secret store of the persona
/// signing keys and the webhook receiver.
struct WebBackends {
    forges: df_core::routing::ForgeRoutes,
    forge: Arc<dyn df_core::ForgeClient>,
    provider: Arc<dyn df_core::SandboxProvider>,
    webhooks: df_web::webhooks::Webhooks,
    secrets: Arc<dyn df_core::SecretStore>,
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

/// What `PolicyWatch` builds its snapshots from.
struct PolicySources {
    pool: PgPool,
    notifier: Arc<df_db::Notifier>,
    secrets: Arc<dyn df_core::SecretStore>,
    git: df_gateway_control::snapshot::GitSettings,
    metrics: Arc<df_agent_channel::Metrics>,
}

/// Records the tokens of stored gateway usage records as `df.agent.tokens`.
struct AgentTokens(Arc<df_agent_channel::Metrics>);

impl df_gateway_control::TokenCounter for AgentTokens {
    fn record_tokens(&self, model: &str, counts: [(&'static str, u64); 4]) {
        self.0.record_tokens(model, counts);
    }
}

impl PolicySources {
    fn new(
        cfg: &InstanceConfig,
        pool: &PgPool,
        notifier: &Arc<df_db::Notifier>,
        secrets: &Arc<dyn df_core::SecretStore>,
        metrics: &Arc<df_agent_channel::Metrics>,
    ) -> Self {
        Self {
            pool: pool.clone(),
            notifier: notifier.clone(),
            secrets: secrets.clone(),
            git: df_gateway_control::snapshot::GitSettings::from_config(&cfg.agent, &cfg.network),
            metrics: metrics.clone(),
        }
    }
}

/// Serves `PolicyWatch` to the gateway pods on the internal port until `stop` is set.
async fn serve_policy_watch(
    gateway: String,
    sources: PolicySources,
    incoming: df_tls::MtlsIncoming,
    stop: watch::Receiver<bool>,
) {
    let token = tokio_util::sync::CancellationToken::new();
    let service = df_gateway_control::PolicyService::new(
        sources.pool,
        sources.notifier,
        sources.secrets,
        sources.git,
        token.clone(),
    );
    let cancel = token.clone();
    let canceller = async move {
        stopped(stop).await;
        cancel.cancel();
    };
    let (served, ()) = tokio::join!(
        df_gateway_control::serve_internal(
            service,
            Arc::new(AgentTokens(sources.metrics)),
            incoming,
            Some(gateway),
            token
        ),
        canceller
    );
    if let Err(err) = served {
        error!(error = %err, "policy watch server failed");
    }
}

async fn serve_ui(listener: TcpListener, router: axum::Router) {
    let router = router.layer(axum::middleware::from_fn(df_telemetry::http::request_span));
    if let Err(err) = axum::serve(listener, router).await {
        error!(error = %err, "UI listener failed");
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
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    fn config_with_dark_theme(name: &str) -> InstanceConfig {
        let yaml = format!(
            "database:\n  host: pg\n  database: d\n  user: u\n  passwordFile: /p\nweb:\n  codeTheme:\n    dark: {name}\n"
        );
        InstanceConfig::from_yaml_str(&yaml).unwrap()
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
        tokio::spawn(serve_ui(listener, router));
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
        let router = web_router(
            &cfg,
            &pool,
            &notifier,
            fake_backends(),
            EgressDeps::default(),
            df_db::requests::ApprovalTypes::default(),
            &lifecycle_events::Delivery::default(),
        )?;

        let tasks = ui_response(router.clone(), "GET /tasks HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(tasks.starts_with("http/1.1 303"), "{tasks}");
        assert!(tasks.contains("location: /login?next=%2ftasks"), "{tasks}");
        let webhook = ui_response(router.clone(), WEBHOOK_DELIVERY).await;
        assert!(webhook.starts_with("http/1.1 202"), "{webhook}");
        let health = ui_response(router, "GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(health.starts_with("http/1.1 200"), "{health}");
        Ok(())
    }

    #[tokio::test]
    async fn ui_is_disabled_without_auth_but_health_stays_up() -> anyhow::Result<()> {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let dir = tempfile::tempdir()?;
        let cfg = serve_config(&pool, dir.path(), None);
        let notifier = Arc::new(df_db::Notifier::start(&pool).await?);
        let router = web_router(
            &cfg,
            &pool,
            &notifier,
            fake_backends(),
            EgressDeps::default(),
            df_db::requests::ApprovalTypes::default(),
            &lifecycle_events::Delivery::default(),
        )?;
        let tasks = ui_response(router.clone(), "GET /tasks HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(tasks.starts_with("http/1.1 404"), "{tasks}");
        let webhook = ui_response(router.clone(), WEBHOOK_DELIVERY).await;
        assert!(webhook.starts_with("http/1.1 202"), "{webhook}");
        let ready = ui_response(router, "GET /readyz HTTP/1.1\r\nHost: x\r\n\r\n").await;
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
        let (stop_tx, stop_rx) = watch::channel(false);
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let mut set = JoinSet::new();
        set.spawn(async move {
            stopped(stop_rx).await;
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

    /// The prebuilt test probe that exports `issues` only: `TEST_PROBE_ISSUES_ONLY_WASM` (set by
    /// Bazel), else the output of `cargo build --target wasm32-wasip2 --no-default-features
    /// --features issues-only -p test-probe-plugin --target-dir target/probe-issues-only`.
    pub(crate) fn issues_only_component() -> PathBuf {
        let path = std::env::var_os("TEST_PROBE_ISSUES_ONLY_WASM").map_or_else(
            || {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
                    "../../target/probe-issues-only/wasm32-wasip2/debug/test_probe_plugin.wasm",
                )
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

    fn fake_backends() -> WebBackends {
        WebBackends {
            forges: df_core::routing::ForgeRoutes::default(),
            forge: Arc::new(df_core::testing::FakeForgeClient::new()),
            provider: Arc::new(df_core::testing::FakeSandboxProvider::new()),
            webhooks: df_web::webhooks::Webhooks::new(
                Arc::new(AcceptingWebhooks),
                &opentelemetry::global::meter("test"),
            ),
            secrets: Arc::new(df_core::testing::FakeSecretStore::new()),
        }
    }

    /// Has an endpoint for `forgejo` and accepts every delivery.
    struct AcceptingWebhooks;

    #[async_trait::async_trait]
    impl df_web::webhooks::WebhookReceiver for AcceptingWebhooks {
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

        async fn receive(
            &self,
            _plugin: &str,
            _headers: &[(String, String)],
            _body: &[u8],
        ) -> Result<(), df_web::webhooks::WebhookRejection> {
            Ok(())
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
            "plugins:\n  forgejo:\n    path: {}\ndatabase:\n  host: {}\n  port: {}\n  database: {}\n  user: {}\n  passwordFile: {}/db-password\n  schema: public\n{tls}",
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

        let http = TcpListener::bind("127.0.0.1:0").await?;
        let agent = TcpListener::bind("127.0.0.1:0").await?;
        let internal = TcpListener::bind("127.0.0.1:0").await?;
        let (http_addr, agent_addr) = (http.local_addr()?, agent.local_addr()?);
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let control_plane = tokio::spawn(serve(
            cfg,
            UnconfiguredBackend,
            http,
            agent,
            internal,
            DevOptions::default(),
            async {
                stopped.await.ok();
            },
        ));

        // UI port answers.
        let mut ui = TcpStream::connect(http_addr).await?;
        ui.write_all(b"GET /healthz HTTP/1.1\r\n\r\n").await?;
        let mut buf = [0_u8; 64];
        let n = ui.read(&mut buf).await?;
        assert!(std::str::from_utf8(&buf[..n])?.starts_with("HTTP/1.1 200 OK"));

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
        let listeners = [
            TcpListener::bind("127.0.0.1:0").await?,
            TcpListener::bind("127.0.0.1:0").await?,
            TcpListener::bind("127.0.0.1:0").await?,
        ];
        let [http, agent, internal] = listeners;
        let err = serve(
            cfg,
            UnconfiguredBackend,
            http,
            agent,
            internal,
            DevOptions::default(),
            std::future::pending(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("agent.tls"), "{err}");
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

        let [http, agent, internal] = bind_three().await?;
        let err = serve(
            cfg,
            KubernetesBackend {
                client: sa_client,
                log_format: logging::LogFormat::Text,
            },
            http,
            agent,
            internal,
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

        let [http, agent, internal] = bind_three().await?;
        let http_addr = http.local_addr()?;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let control_plane = tokio::spawn(serve(
            cfg,
            KubernetesBackend {
                client: sa_client,
                log_format: logging::LogFormat::Text,
            },
            http,
            agent,
            internal,
            DevOptions::default(),
            async {
                stopped.await.ok();
            },
        ));

        // The health port answers only once `serve` got past the startup check; if `serve` had
        // failed, the task would already have finished with an error.
        let mut ui = TcpStream::connect(http_addr).await?;
        ui.write_all(b"GET /healthz HTTP/1.1\r\n\r\n").await?;
        let mut buf = [0_u8; 64];
        let n = ui.read(&mut buf).await?;
        assert!(std::str::from_utf8(&buf[..n])?.starts_with("HTTP/1.1 200 OK"));
        assert!(!control_plane.is_finished(), "serve ended early");

        stop.send(()).ok();
        control_plane.await??;
        Ok(())
    }

    async fn bind_three() -> anyhow::Result<[TcpListener; 3]> {
        Ok([
            TcpListener::bind("127.0.0.1:0").await?,
            TcpListener::bind("127.0.0.1:0").await?,
            TcpListener::bind("127.0.0.1:0").await?,
        ])
    }

    fn agent_tls_yaml(
        pki: &df_tls::testing::TestPki,
        dir: &std::path::Path,
    ) -> anyhow::Result<String> {
        let files = pki.write_server_tls(dir)?;
        Ok(format!(
            "agent:\n  tls:\n    certFile: {}\n    keyFile: {}\n    clientCaFile: {}\n",
            files.cert_file.display(),
            files.key_file.display(),
            files.client_ca_file.display(),
        ))
    }
}
