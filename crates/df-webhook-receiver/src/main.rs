//! The `df-webhook-receiver` binary: configuration, logging, telemetry, then run until a signal.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use clap::Parser;
use df_telemetry::logging::{self, LogFormat};
use df_telemetry::otel::{Component, Telemetry};
use df_webhook_receiver::config::Config;
use df_webhook_receiver::server;

const DEFAULT_CONFIG: &str = "/etc/df-webhook-receiver/receiver.toml";

#[derive(Debug, Parser)]
#[command(name = "df-webhook-receiver", version = df_telemetry::VERSION)]
struct Cli {
    /// Path to the TOML configuration file.
    #[arg(long, short, env = "DF_WEBHOOK_RECEIVER_CONFIG", default_value = DEFAULT_CONFIG)]
    config: PathBuf,

    /// Log output format.
    #[arg(long, env = "DF_LOG_FORMAT", value_enum, default_value = "text")]
    log_format: LogFormat,
}

#[tokio::main]
async fn main() -> ExitCode {
    // Ignored on purpose: an already installed provider is fine.
    df_tls::ring_provider().install_default().ok();
    let cli = Cli::parse();
    let telemetry = Telemetry::start(Component::WebhookReceiver).await;
    let layer = telemetry.as_ref().ok().and_then(Telemetry::trace_layer);
    logging::init_tracing(cli.log_format, layer);
    let telemetry = match telemetry {
        Ok(telemetry) => telemetry,
        Err(error) => {
            tracing::error!(%error, "invalid telemetry configuration");
            return ExitCode::FAILURE;
        }
    };
    let code = match run(&cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "webhook receiver failed");
            ExitCode::FAILURE
        }
    };
    telemetry.shutdown(std::time::Duration::from_secs(5)).await;
    code
}

async fn run(cli: &Cli) -> anyhow::Result<()> {
    let file = std::fs::read_to_string(&cli.config)
        .with_context(|| format!("cannot read {}", cli.config.display()))?;
    let env = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
    let config = Config::parse(&file, env)?;
    // Installed before the start, so a signal during it is not lost.
    let signal = shutdown_signal()?;
    let meter = opentelemetry::global::meter("df-webhook-receiver");
    let running = server::start(config, &meter).await?;
    signal.await;
    tracing::info!("shutting down");
    running.shutdown().await;
    Ok(())
}

/// Resolves on SIGINT or SIGTERM.
fn shutdown_signal() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    })
}
