//! Starting and stopping the receiver.

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use df_proto::webhook::v1::webhook_receiver_server::WebhookReceiverServer;
use df_tls::{AcceptStopper, TlsIncoming, TlsSource, tls_incoming};
use futures::StreamExt as _;
use opentelemetry::metrics::Meter;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio_rustls::server::TlsStream;
use tonic::transport::Server;

use crate::auth::Verifier;
use crate::config::Config;
use crate::http::{self, Peer};
use crate::intake::Intake;
use crate::link::{Delivery, Link, Service};
use crate::metrics::{self, Metrics};
use crate::ratelimit::RateLimiter;
use crate::spool::Limits;
use crate::tls;

/// How often connections look at the certificate files for changes.
const TLS_CHECK_INTERVAL: Duration = Duration::from_secs(10);
/// How often old events are dropped when nothing arrives.
const EXPIRY_INTERVAL: Duration = Duration::from_secs(60);
/// Time the listeners get to finish their requests on shutdown.
const DRAIN: Duration = Duration::from_secs(20);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(20);

/// Why the receiver could not start; the message names the setting.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StartError(String);

/// A started receiver.
pub struct Running {
    pub webhook_addr: SocketAddr,
    pub grpc_addr: SocketAddr,
    #[cfg(test)]
    pub(crate) intake: Arc<Intake>,
    link: Arc<Link>,
    grpc_acceptor: AcceptStopper,
    stop: watch::Sender<bool>,
    listeners: JoinSet<()>,
    /// Expiry and certificate renewal, aborted on drop.
    _background: JoinSet<()>,
}

impl Running {
    /// Stops accepting control plane connections and streams.
    pub fn begin_shutdown(&self) {
        self.link.refuse_new();
        self.grpc_acceptor.stop();
    }

    /// Ends the stream and waits for the requests in flight.
    pub async fn shutdown(mut self) {
        self.begin_shutdown();
        // Only now: nothing can open a stream that would outlive this.
        self.link.end_session().await;
        self.stop.send_replace(true);
        let drained = async { while self.listeners.join_next().await.is_some() {} };
        if tokio::time::timeout(DRAIN, drained).await.is_err() {
            tracing::warn!("aborting requests still running at shutdown");
        }
    }
}

pub async fn start(config: Config, meter: &Meter) -> Result<Running, StartError> {
    start_with(config, meter, TLS_CHECK_INTERVAL).await
}

pub(crate) async fn start_with(
    config: Config,
    meter: &Meter,
    tls_check: Duration,
) -> Result<Running, StartError> {
    let failed =
        |setting: &str, error: &dyn std::fmt::Display| StartError(format!("{setting}: {error}"));
    let limits = Limits {
        max_age: config.retention.max_age(),
        max_bytes: config.retention.max_bytes,
    };
    let metrics = Arc::new(Metrics::new(meter));
    let intake = Arc::new(
        Intake::open(&config.data_dir, limits, metrics).map_err(|e| failed("dataDir", &e))?,
    );
    let verifier = Verifier::new(&config.auth.id, &config.auth.public_keys)
        .map_err(|e| failed("auth.publicKeys", &e))?;
    let ports = tls::load(&config, tls_check).await.map_err(StartError)?;
    let (webhook, webhook_addr) = bind(config.webhook.listen)
        .await
        .map_err(|e| failed("webhook.listen", &e))?;
    let (grpc, grpc_addr) = bind(config.grpc.listen)
        .await
        .map_err(|e| failed("grpc.listen", &e))?;

    let delivery = Delivery {
        in_flight: config.delivery.in_flight,
        retention_max_age: config.retention.max_age(),
        retention_max_bytes: config.retention.max_bytes,
    };
    let link = Link::new(intake.clone(), verifier, delivery);
    observe(meter, &intake, &link);

    let (stop, stopped) = watch::channel(false);
    let mut listeners = JoinSet::new();
    let incoming = tls_incoming(grpc, ports.grpc);
    let grpc_acceptor = incoming.stopper();
    listeners.spawn(serve_grpc(link.clone(), incoming, stopped.clone()));
    let limiter = RateLimiter::new(config.rate_limit.per_minute, config.trusted_proxies);
    let router = http::router(intake.clone(), limiter);
    listeners.spawn(serve_webhooks(router, webhook, ports.webhook, stopped));

    let mut background = JoinSet::new();
    background.spawn(expire(intake.clone()));
    #[cfg(feature = "acme")]
    if let Some(renewal) = ports.renewal {
        background.spawn(async move {
            let _abort = AbortOnDrop(renewal.abort_handle());
            // The task only ends when aborted.
            renewal.await.ok();
        });
    }
    tracing::info!(%webhook_addr, %grpc_addr, "webhook receiver started");
    Ok(Running {
        webhook_addr,
        grpc_addr,
        #[cfg(test)]
        intake,
        link,
        grpc_acceptor,
        stop,
        listeners,
        _background: background,
    })
}

#[cfg(feature = "acme")]
struct AbortOnDrop(tokio::task::AbortHandle);

#[cfg(feature = "acme")]
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn bind(addr: SocketAddr) -> io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    Ok((listener, local))
}

async fn stopped(mut stop: watch::Receiver<bool>) {
    // A dropped sender (the receiver was dropped) stops as well.
    stop.wait_for(|stop| *stop).await.ok();
}

async fn serve_grpc(link: Arc<Link>, incoming: TlsIncoming, stop: watch::Receiver<bool>) {
    let served = Server::builder()
        .http2_keepalive_interval(Some(KEEPALIVE_INTERVAL))
        .http2_keepalive_timeout(Some(KEEPALIVE_TIMEOUT))
        .add_service(WebhookReceiverServer::new(Service(link)))
        .serve_with_incoming_shutdown(incoming, stopped(stop))
        .await;
    if let Err(error) = served {
        tracing::error!(%error, "gRPC port failed");
    }
}

async fn serve_webhooks(
    router: axum::Router,
    listener: TcpListener,
    tls: Option<TlsSource>,
    stop: watch::Receiver<bool>,
) {
    let service = router.into_make_service_with_connect_info::<Peer>();
    let served = match tls {
        None => {
            axum::serve(listener, service)
                .with_graceful_shutdown(stopped(stop))
                .await
        }
        Some(tls) => {
            let Ok(local) = listener.local_addr() else {
                tracing::error!("webhook port without a local address");
                return;
            };
            let listener = TlsListener::new(tls_incoming(listener, tls), local);
            axum::serve(listener, service)
                .with_graceful_shutdown(stopped(stop))
                .await
        }
    };
    if let Err(error) = served {
        tracing::error!(%error, "webhook port failed");
    }
}

/// The TLS connections of the webhook port, for `axum`.
pub(crate) struct TlsListener {
    incoming: TlsIncoming,
    local: SocketAddr,
}

impl TlsListener {
    pub(crate) fn new(incoming: TlsIncoming, local: SocketAddr) -> Self {
        Self { incoming, local }
    }
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let Some(accepted) = self.incoming.next().await else {
                return std::future::pending().await;
            };
            let Ok(stream) = accepted else { continue };
            // A connection that is gone already has no peer to count or serve.
            if let Ok(peer) = stream.get_ref().0.peer_addr() {
                return (stream, peer);
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(self.local)
    }
}

impl Connected<IncomingStream<'_, TcpListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        Peer(*stream.remote_addr())
    }
}

impl Connected<IncomingStream<'_, TlsListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, TlsListener>) -> Self {
        Peer(*stream.remote_addr())
    }
}

async fn expire(intake: Arc<Intake>) {
    let mut timer = tokio::time::interval(EXPIRY_INTERVAL);
    loop {
        timer.tick().await;
        let intake = intake.clone();
        // Ignored on purpose: a panic is already reported, the next tick tries again.
        tokio::task::spawn_blocking(move || intake.spool().expire(SystemTime::now()))
            .await
            .ok();
    }
}

/// The gauges, read when the metrics are collected.
fn observe(meter: &Meter, intake: &Arc<Intake>, link: &Arc<Link>) {
    let spool = |name: &'static str, unit: &'static str, value: fn(&Intake) -> u64| {
        let intake = Arc::downgrade(intake);
        meter
            .u64_observable_gauge(name)
            .with_unit(unit)
            .with_callback(move |gauge| {
                if let Some(intake) = Weak::upgrade(&intake) {
                    gauge.observe(value(&intake), &[]);
                }
            })
            .build();
    };
    spool(metrics::SPOOL_EVENTS, "", |intake| {
        intake.spool().stats().events
    });
    spool(metrics::SPOOL_SIZE, "By", |intake| {
        intake.spool().stats().bytes
    });
    spool(metrics::OLDEST_AGE, "s", |intake| {
        let oldest = intake.spool().stats().oldest;
        let age = oldest.and_then(|at| SystemTime::now().duration_since(at).ok());
        age.unwrap_or_default().as_secs()
    });
    let link = Arc::downgrade(link);
    meter
        .u64_observable_gauge(metrics::CONNECTED)
        .with_callback(move |gauge| {
            if let Some(link) = link.upgrade() {
                gauge.observe(u64::from(link.connected()), &[]);
            }
        })
        .build();
}

#[cfg(test)]
mod tests;
