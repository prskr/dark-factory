//! TLS and mutual TLS (rustls/ring) with PEM files that are reloaded when cert-manager rotates
//! them.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::RootCertStore;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use thiserror::Error;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_stream::wrappers::ReceiverStream;

/// Time a client has to complete the TLS handshake.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections whose handshake completed and wait for the HTTP/2 server to pick them up.
const ACCEPTED_BACKLOG: usize = 16;
/// Handshakes in progress at the same time; further connections wait in the accept queue.
const MAX_HANDSHAKES: usize = 256;
/// How often connections look at the PEM files for changes.
const TLS_CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// Failure to load or build the TLS material.
#[derive(Debug, Error)]
pub enum TlsError {
    #[error("failed to read `{path}`: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("invalid TLS material: {0}")]
    Invalid(String),
}

/// The PEM files of a mutual-TLS endpoint: its certificate chain, its key and the CA bundle that
/// client certificates must chain to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsPaths {
    pub cert_file: PathBuf,
    pub key_file: PathBuf,
    pub client_ca_file: PathBuf,
}

/// Serves TLS handshakes from the current contents of the PEM files: a connection that arrives
/// at least the configured check interval (10 s by default) after the last look compares the
/// files with what was loaded and switches to the new material if they changed. At most one
/// reload reads the files at a time; connections that arrive meanwhile use the installed
/// material. Material that does not parse is ignored (and logged) until it is fixed.
pub struct TlsReloader {
    paths: Material,
    check_every: Duration,
    current: Mutex<Loaded>,
}

impl TlsReloader {
    /// Loads the material of a mutual-TLS HTTP/2 endpoint; fails if it is missing or invalid, so
    /// a bad deployment stops at startup.
    pub async fn load(paths: &TlsPaths) -> Result<Self, TlsError> {
        Self::load_material(Material {
            cert_file: paths.cert_file.clone(),
            key_file: paths.key_file.clone(),
            client_ca_file: Some(paths.client_ca_file.clone()),
            alpn: vec![b"h2".to_vec()],
        })
        .await
    }

    /// Like [`Self::load`] for an endpoint that asks for no client certificate and offers `alpn`.
    pub async fn load_server(cert: &Path, key: &Path, alpn: &[&[u8]]) -> Result<Self, TlsError> {
        Self::load_material(Material {
            cert_file: cert.to_owned(),
            key_file: key.to_owned(),
            client_ca_file: None,
            alpn: alpn.iter().map(|protocol| protocol.to_vec()).collect(),
        })
        .await
    }

    async fn load_material(paths: Material) -> Result<Self, TlsError> {
        let files = TlsFiles::read(&paths).await?;
        let acceptor = files.acceptor(&paths.alpn)?;
        Ok(Self {
            paths,
            check_every: TLS_CHECK_INTERVAL,
            current: Mutex::new(Loaded {
                files,
                acceptor,
                checked_at: Instant::now(),
                reloading: false,
            }),
        })
    }

    /// Looks at the files at most every `interval` (default: 10 s).
    #[must_use]
    pub fn check_every(mut self, interval: Duration) -> Self {
        self.check_every = interval;
        self
    }

    fn loaded(&self) -> std::sync::MutexGuard<'_, Loaded> {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The acceptor for the next connection, after picking up changed files.
    async fn acceptor(&self) -> TlsAcceptor {
        let _reload = {
            let mut current = self.loaded();
            if current.reloading || current.checked_at.elapsed() < self.check_every {
                return current.acceptor.clone();
            }
            // Claimed before reading, so concurrent connections don't read the files as well.
            current.checked_at = Instant::now();
            current.reloading = true;
            ReloadClaim(self)
        };
        let latest = TlsFiles::read(&self.paths).await;
        let mut current = self.loaded();
        match latest {
            Ok(files) if files != current.files => match files.acceptor(&self.paths.alpn) {
                Ok(acceptor) => {
                    tracing::info!("TLS material reloaded");
                    current.files = files;
                    current.acceptor = acceptor;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "keeping the previous TLS material");
                }
            },
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "keeping the previous TLS material"),
        }
        current.acceptor.clone()
    }
}

/// Where the TLS configuration of a listener comes from.
pub enum TlsSource {
    /// PEM files, reloaded when they change.
    Files(Box<TlsReloader>),
    /// A configuration that picks its certificates itself (a custom certificate resolver).
    Config(Arc<rustls::ServerConfig>),
}

impl From<TlsReloader> for TlsSource {
    fn from(reloader: TlsReloader) -> Self {
        Self::Files(Box::new(reloader))
    }
}

impl TlsSource {
    async fn acceptor(&self) -> TlsAcceptor {
        match self {
            Self::Files(reloader) => reloader.acceptor().await,
            Self::Config(config) => TlsAcceptor::from(config.clone()),
        }
    }
}

/// Connections of `listener` with completed TLS handshakes, as input of a server. Accepting
/// stops when the stream is dropped, or through [`TlsIncoming::stopper`].
pub fn tls_incoming(listener: TcpListener, tls: impl Into<TlsSource>) -> TlsIncoming {
    incoming_with_limits(listener, tls.into(), ACCEPTED_BACKLOG, MAX_HANDSHAKES)
}

/// Connections of `listener` with completed mutual TLS handshakes, as input of a tonic server.
pub fn mtls_incoming(listener: TcpListener, tls: TlsReloader) -> TlsIncoming {
    tls_incoming(listener, tls)
}

/// [`tls_incoming`] with the queue length and the number of connections in flight (handshaking
/// or waiting to be queued) as parameters, so tests can reach the limits.
fn incoming_with_limits(
    listener: TcpListener,
    tls: TlsSource,
    backlog: usize,
    max_handshakes: usize,
) -> TlsIncoming {
    let (accepted, incoming) = mpsc::channel(backlog);
    let (stop, mut stopped) = watch::channel(false);
    let acceptor = tokio::spawn(async move {
        let stop = async {
            // Ignored on purpose: the sender lives as long as the stream that owns this task.
            stopped.wait_for(|stop| *stop).await.ok();
        };
        tokio::select! {
            () = accept_loop(listener, Arc::new(tls), accepted.clone(), max_handshakes) => {}
            () = stop => {
                // The listener and the handshakes are gone; the stream stays open, because a
                // server takes its end as the signal to shut down.
                std::future::pending::<()>().await;
            }
        }
    });
    TlsIncoming {
        incoming: ReceiverStream::new(incoming),
        stop: Arc::new(stop),
        acceptor,
    }
}

/// See [`tls_incoming`].
pub struct TlsIncoming {
    incoming: ReceiverStream<Result<TlsStream<TcpStream>, std::io::Error>>,
    stop: Arc<watch::Sender<bool>>,
    acceptor: tokio::task::JoinHandle<()>,
}

/// Stops a [`TlsIncoming`] that a server owns by now.
#[derive(Clone)]
pub struct AcceptStopper(Arc<watch::Sender<bool>>);

impl AcceptStopper {
    /// Closes the listener and aborts the handshakes in progress.
    pub fn stop(&self) {
        self.0.send_replace(true);
    }
}

impl TlsIncoming {
    pub fn stopper(&self) -> AcceptStopper {
        AcceptStopper(self.stop.clone())
    }
}

impl futures::Stream for TlsIncoming {
    type Item = Result<TlsStream<TcpStream>, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.incoming).poll_next(cx)
    }
}

impl Drop for TlsIncoming {
    fn drop(&mut self) {
        self.acceptor.abort();
    }
}

/// The files of an endpoint and the protocols it offers.
struct Material {
    cert_file: PathBuf,
    key_file: PathBuf,
    /// Client certificates are required when set.
    client_ca_file: Option<PathBuf>,
    alpn: Vec<Vec<u8>>,
}

/// Raw contents of the PEM files.
#[derive(PartialEq, Eq)]
struct TlsFiles {
    cert: Vec<u8>,
    key: Vec<u8>,
    client_ca: Option<Vec<u8>>,
}

impl TlsFiles {
    async fn read(paths: &Material) -> Result<Self, TlsError> {
        async fn read(path: &Path) -> Result<Vec<u8>, TlsError> {
            tokio::fs::read(path)
                .await
                .map_err(|source| TlsError::Read {
                    path: path.display().to_string(),
                    source,
                })
        }
        Ok(Self {
            cert: read(&paths.cert_file).await?,
            key: read(&paths.key_file).await?,
            client_ca: match &paths.client_ca_file {
                Some(path) => Some(read(path).await?),
                None => None,
            },
        })
    }

    /// A TLS acceptor offering `alpn`; with a CA bundle it requires client certificates that
    /// chain to it.
    fn acceptor(&self, alpn: &[Vec<u8>]) -> Result<TlsAcceptor, TlsError> {
        let invalid =
            |what: &str, e: &dyn std::fmt::Display| TlsError::Invalid(format!("{what}: {e}"));
        let certs = CertificateDer::pem_slice_iter(&self.cert)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| invalid("server certificate", &e))?;
        let key =
            PrivateKeyDer::from_pem_slice(&self.key).map_err(|e| invalid("server key", &e))?;
        let provider = Arc::new(crate::ring_provider());
        let builder = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|e| invalid("protocol versions", &e))?;
        let builder = match &self.client_ca {
            Some(client_ca) => {
                let mut roots = RootCertStore::empty();
                for ca in CertificateDer::pem_slice_iter(client_ca) {
                    let ca = ca.map_err(|e| invalid("client CA", &e))?;
                    roots.add(ca).map_err(|e| invalid("client CA", &e))?;
                }
                let verifier =
                    WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
                        .build()
                        .map_err(|e| invalid("client CA", &e))?;
                builder.with_client_cert_verifier(verifier)
            }
            None => builder.with_no_client_auth(),
        };
        let mut config = builder
            .with_single_cert(certs, key)
            .map_err(|e| invalid("server certificate and key", &e))?;
        config.alpn_protocols = alpn.to_vec();
        Ok(TlsAcceptor::from(Arc::new(config)))
    }
}

/// What the reloader serves: the files, the acceptor built from them and when they were last read.
struct Loaded {
    files: TlsFiles,
    acceptor: TlsAcceptor,
    checked_at: Instant,
    /// A reload is reading the files.
    reloading: bool,
}

/// Marks a reload as finished when dropped: after success, failure and cancellation alike.
struct ReloadClaim<'a>(&'a TlsReloader);

impl Drop for ReloadClaim<'_> {
    fn drop(&mut self) {
        self.0.loaded().reloading = false;
    }
}

/// Accepts TCP connections and completes their TLS handshakes concurrently, each bounded by
/// [`TLS_HANDSHAKE_TIMEOUT`]. Failed handshakes only concern the client and are not forwarded.
async fn accept_loop(
    listener: TcpListener,
    tls: Arc<TlsSource>,
    accepted: mpsc::Sender<Result<TlsStream<TcpStream>, std::io::Error>>,
    max_handshakes: usize,
) {
    let mut handshakes = JoinSet::new();
    let slots = Arc::new(Semaphore::new(max_handshakes));
    loop {
        while handshakes.try_join_next().is_some() {}
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        let (tcp, remote) = match listener.accept().await {
            Ok(pair) => pair,
            Err(e) => {
                tracing::warn!(error = %e, "accept failed on a TLS port; backing off");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let (tls, accepted) = (tls.clone(), accepted.clone());
        handshakes.spawn(async move {
            let acceptor = tls.acceptor().await;
            let handshake = tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await;
            // The slot is held until the connection is queued (or dropped), so connections
            // that wait for a slow consumer count against the limit.
            let _slot = slot;
            match handshake {
                Ok(Ok(stream)) => {
                    // The receiver is gone when the server stopped.
                    accepted.send(Ok(stream)).await.ok(); // receiver may be gone
                }
                Ok(Err(e)) => tracing::debug!(error = %e, %remote, "TLS handshake failed"),
                Err(_) => tracing::debug!(%remote, "TLS handshake timed out"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt as _;

    use super::*;
    use crate::testing::TestPki;

    #[tokio::test]
    async fn pem_files_are_not_read_for_every_connection() {
        let dir = tempfile::tempdir().unwrap();
        let paths = TestPki::new()
            .unwrap()
            .write_server_tls(dir.path())
            .unwrap();
        let reloader = TlsReloader::load(&paths)
            .await
            .unwrap()
            .check_every(Duration::from_secs(3600));
        let loaded = |r: &TlsReloader| r.loaded().files.cert.clone();
        let before = loaded(&reloader);

        // cert-manager renewed the certificate.
        TestPki::new()
            .unwrap()
            .write_server_tls(dir.path())
            .unwrap();
        reloader.acceptor().await;
        assert_eq!(
            loaded(&reloader),
            before,
            "looked at the files again too soon"
        );

        let reloader = reloader.check_every(Duration::ZERO);
        reloader.acceptor().await;
        assert_ne!(loaded(&reloader), before);
    }

    #[tokio::test]
    async fn a_connection_during_a_reload_neither_reads_the_files_nor_waits() {
        let dir = tempfile::tempdir().unwrap();
        let paths = TestPki::new()
            .unwrap()
            .write_server_tls(dir.path())
            .unwrap();
        let reloader = TlsReloader::load(&paths)
            .await
            .unwrap()
            .check_every(Duration::ZERO);

        // The first poll starts the reload; reading the files is still pending.
        let mut first = Box::pin(reloader.acceptor());
        assert!(futures::poll!(first.as_mut()).is_pending());

        let mut second = Box::pin(reloader.acceptor());
        assert!(
            futures::poll!(second.as_mut()).is_ready(),
            "the second connection must use the installed acceptor at once"
        );

        // A cancelled reload releases its claim, so a later connection can retry.
        drop(first);
        let mut third = Box::pin(reloader.acceptor());
        assert!(futures::poll!(third.as_mut()).is_pending());
    }

    #[tokio::test]
    async fn connections_waiting_for_a_slow_consumer_count_against_the_handshake_limit() {
        use rustls::pki_types::ServerName;
        use rustls::pki_types::pem::PemObject;

        let dir = tempfile::tempdir().unwrap();
        let pki = TestPki::new().unwrap();
        let paths = pki.write_server_tls(dir.path()).unwrap();
        let client = pki
            .pod_client("spiffe://dark-factory/ns/sb/pod/run/uid")
            .unwrap();
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(pki.ca_pem.as_bytes()).unwrap())
            .unwrap();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(crate::ring_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_client_auth_cert(
                vec![CertificateDer::from(client.cert_der.clone())],
                PrivateKeyDer::from_pem_slice(client.key_pem.as_bytes()).unwrap(),
            )
            .unwrap();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // The consumer never polls: one connection fits the queue, one waits for it while holding
        // a handshake slot, the next one takes the second slot and waits as well.
        let _incoming = incoming_with_limits(
            listener,
            TlsReloader::load(&paths).await.unwrap().into(),
            1,
            2,
        );

        let (done, mut completed) = mpsc::unbounded_channel();
        for _ in 0..6 {
            let (connector, done) = (connector.clone(), done.clone());
            tokio::spawn(async move {
                let tcp = TcpStream::connect(addr).await.unwrap();
                let name = ServerName::try_from("localhost").unwrap();
                let stream = connector.connect(name, tcp).await.unwrap();
                // The client keeps the connection open until the test ends.
                done.send(stream).ok(); // receiver gone when the test ended
            });
        }
        let mut streams = Vec::new();
        for _ in 0..3 {
            streams.push(completed.recv().await.unwrap());
        }
        // Without the limit on waiting connections, the others would be served as well.
        let more = tokio::time::timeout(Duration::from_millis(300), completed.recv()).await;
        assert!(more.is_err(), "a fourth connection was served");
    }

    #[tokio::test]
    async fn material_that_does_not_parse_is_ignored_until_it_is_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let pki = TestPki::new().unwrap();
        let paths = pki.write_server_tls(dir.path()).unwrap();
        let reloader = TlsReloader::load(&paths)
            .await
            .unwrap()
            .check_every(Duration::ZERO);
        let before = reloader.loaded().files.cert.clone();

        std::fs::write(&paths.cert_file, "not a certificate").unwrap();
        reloader.acceptor().await;
        assert_eq!(reloader.loaded().files.cert, before);

        let renewed = TestPki::new().unwrap();
        renewed.write_server_tls(dir.path()).unwrap();
        reloader.acceptor().await;
        assert_ne!(reloader.loaded().files.cert, before);
    }

    /// A client that trusts `pki` and presents no certificate.
    async fn connect(
        pki: &TestPki,
        addr: std::net::SocketAddr,
    ) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(pki.ca_pem.as_bytes()).unwrap())
            .unwrap();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(crate::ring_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let tcp = TcpStream::connect(addr).await?;
        let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
    }

    #[tokio::test]
    async fn a_server_only_endpoint_needs_no_client_certificate_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let pki = TestPki::new().unwrap();
        let paths = pki.write_server_tls(dir.path()).unwrap();
        let reloader = TlsReloader::load_server(&paths.cert_file, &paths.key_file, &[b"h2"])
            .await
            .unwrap()
            .check_every(Duration::ZERO);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut incoming = tls_incoming(listener, reloader);

        let (client, server) = tokio::join!(connect(&pki, addr), incoming.next());
        assert!(client.is_ok() && server.unwrap().is_ok());

        let renewed = TestPki::new().unwrap();
        renewed.write_server_tls(dir.path()).unwrap();
        let (client, server) = tokio::join!(connect(&renewed, addr), incoming.next());
        assert!(client.is_ok() && server.unwrap().is_ok());
    }

    #[tokio::test]
    async fn a_stopped_acceptor_refuses_connections_and_leaves_the_stream_open() {
        let dir = tempfile::tempdir().unwrap();
        let paths = TestPki::new()
            .unwrap()
            .write_server_tls(dir.path())
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut incoming = tls_incoming(listener, TlsReloader::load(&paths).await.unwrap());

        incoming.stopper().stop();

        // The server that reads the stream keeps serving its connections: no end of stream.
        let next = tokio::time::timeout(Duration::from_millis(100), incoming.next()).await;
        assert!(next.is_err(), "the stream ended");
        assert!(TcpStream::connect(addr).await.is_err(), "still listening");
    }

    #[tokio::test]
    async fn loading_fails_for_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let paths = TlsPaths {
            cert_file: dir.path().join("tls.crt"),
            key_file: dir.path().join("tls.key"),
            client_ca_file: dir.path().join("ca.crt"),
        };
        assert!(matches!(
            TlsReloader::load(&paths).await,
            Err(TlsError::Read { .. })
        ));
    }
}
