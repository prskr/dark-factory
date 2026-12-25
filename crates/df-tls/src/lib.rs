//! TLS infrastructure shared by the control plane, the gateway and the webhook receiver: a TLS and
//! mutual-TLS acceptor that reloads rotated certificates, and the identity of a sandbox pod from its client certificate.
//!
//! TLS is terminated here, not by tonic, so the certificate, key and client CA can be reloaded
//! when cert-manager rotates the mounted secret, without restarting the pod or dropping streams.

mod identity;
mod reload;
#[cfg(feature = "test-util")]
pub mod testing;

pub use identity::{IdentityError, pod_uri_san};
pub use reload::{
    AcceptStopper, TlsError, TlsIncoming, TlsPaths, TlsReloader, TlsSource, mtls_incoming,
    tls_incoming,
};

/// The `ring` crypto provider every TLS endpoint of the workspace uses.
///
/// rustls deprecated `ring::default_provider()` because the `ring` backend has no post-quantum
/// key exchange; the workspace deliberately stays on `ring`, so the deprecation is expected here
/// and only here.
#[expect(
    deprecated,
    reason = "ring has no post-quantum algorithms; the workspace stays on ring on purpose"
)]
#[must_use]
pub fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
