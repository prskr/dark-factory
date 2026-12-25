//! The certificates of both ports: PEM files that `df-tls` reloads, or built-in ACME.

#[cfg(feature = "acme")]
pub(crate) mod acme;

use std::time::Duration;

use df_tls::{TlsReloader, TlsSource};

use crate::config::{Config, Tls};

/// Protocols the webhook port offers.
pub(crate) const WEBHOOK_ALPN: &[&[u8]] = &[b"http/1.1"];
/// Protocols the gRPC port offers.
pub(crate) const GRPC_ALPN: &[&[u8]] = &[b"h2"];

/// The TLS setup of the two ports.
pub(crate) struct Ports {
    pub(crate) webhook: Option<TlsSource>,
    pub(crate) grpc: TlsSource,
    #[cfg(feature = "acme")]
    pub(crate) renewal: Option<tokio::task::JoinHandle<()>>,
}

/// Loads what `config` names; the error says which setting failed.
pub(crate) async fn load(config: &Config, check_every: Duration) -> Result<Ports, String> {
    #[cfg(feature = "acme")]
    let acme = acme::start(config)?;
    let source = async |setting: &str, tls: &Tls, alpn: &'static [&'static [u8]]| match tls {
        Tls::Files { cert, key } => TlsReloader::load_server(cert, key, alpn)
            .await
            .map(|reloader| TlsSource::from(reloader.check_every(check_every)))
            .map_err(|error| format!("{setting}: {error}")),
        #[cfg(feature = "acme")]
        Tls::Acme => acme
            .as_ref()
            .ok_or_else(|| format!("{setting}: ACME is not set up"))?
            .source(alpn),
        #[cfg(not(feature = "acme"))]
        Tls::Acme => Err(format!("{setting}: this build has no ACME support")),
    };
    let webhook = match &config.webhook.tls {
        Some(tls) => Some(source("webhook.tls", tls, WEBHOOK_ALPN).await?),
        None => None,
    };
    let grpc = config.grpc.tls.as_ref().ok_or("grpc.tls is missing")?;
    let grpc = source("grpc.tls", grpc, GRPC_ALPN).await?;
    Ok(Ports {
        webhook,
        grpc,
        #[cfg(feature = "acme")]
        renewal: acme.map(acme::Acme::renew),
    })
}
