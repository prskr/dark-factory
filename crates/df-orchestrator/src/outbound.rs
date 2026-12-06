//! HTTP clients for requests to servers that users or remote metadata name (lifecycle event
//! targets, OAuth authorization servers, MCP servers): no proxy, no redirects, a 10 second limit,
//! and a resolver that refuses a host with any address in [`BlockedRanges`].
//!
//! The address checked is the address connected to: [`PublicOnly`] resolves on every connect and
//! `reqwest` connects only to the addresses it returns. `reqwest` calls no resolver for an IP
//! literal, so [`OutboundClients::check_literal`] covers those before a request.

use std::error::Error;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use df_core::public_address::BlockedRanges;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Url, redirect};
use thiserror::Error;

/// Total time of one request, connect included.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Resolves a host name to its addresses; [`SystemLookup`] in production.
#[async_trait]
pub trait Lookup: Send + Sync {
    async fn lookup(&self, host: &str) -> io::Result<Vec<SocketAddr>>;
}

/// The system resolver.
#[derive(Debug)]
pub struct SystemLookup;

#[async_trait]
impl Lookup for SystemLookup {
    async fn lookup(&self, host: &str) -> io::Result<Vec<SocketAddr>> {
        Ok(tokio::net::lookup_host((host, 0)).await?.collect())
    }
}

/// Resolves a name on every connect and refuses it with [`AddressRefused`] unless no address is in
/// `blocked`; the client connects only to the addresses checked.
pub struct PublicOnly {
    lookup: Arc<dyn Lookup>,
    blocked: Arc<BlockedRanges>,
}

impl PublicOnly {
    pub fn new(lookup: Arc<dyn Lookup>, blocked: Arc<BlockedRanges>) -> Self {
        Self { lookup, blocked }
    }
}

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let lookup = self.lookup.clone();
        let blocked = self.blocked.clone();
        Box::pin(async move {
            let addrs = lookup.lookup(&host).await?;
            if addrs.is_empty() || addrs.iter().any(|addr| blocked.contains(addr.ip())) {
                return Err(Box::new(AddressRefused(host)) as Box<dyn Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

#[derive(Debug, Error)]
#[error("{0} resolves to an address that is not public")]
pub struct AddressRefused(String);

/// The host the resolver refused, when `err` is that refusal.
pub fn refused_host(err: &reqwest::Error) -> Option<&str> {
    let mut source = err.source();
    while let Some(cause) = source {
        if let Some(AddressRefused(host)) = cause.downcast_ref::<AddressRefused>() {
            return Some(host);
        }
        source = cause.source();
    }
    None
}

/// The clients of requests that may be restricted to public addresses: `checked` refuses internal
/// addresses, `unchecked` reaches anything (an admin allowed private networks). Both ignore proxy
/// settings and redirects.
#[derive(Debug, Clone)]
pub struct OutboundClients {
    checked: Client,
    unchecked: Client,
    blocked: Arc<BlockedRanges>,
}

impl OutboundClients {
    pub fn new(blocked: BlockedRanges) -> Result<Self, reqwest::Error> {
        Self::with_lookup(blocked, Arc::new(SystemLookup), REQUEST_TIMEOUT)
    }

    /// Like [`Self::new`] with `lookup` and `timeout` per request.
    pub fn with_lookup(
        blocked: BlockedRanges,
        lookup: Arc<dyn Lookup>,
        timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        let builder = || {
            Client::builder()
                .timeout(timeout)
                .redirect(redirect::Policy::none())
                .no_proxy()
                .user_agent("dark-factory")
        };
        let blocked = Arc::new(blocked);
        let checked = builder()
            .dns_resolver(Arc::new(PublicOnly::new(lookup, blocked.clone())))
            .build()?;
        Ok(Self {
            checked,
            unchecked: builder().build()?,
            blocked,
        })
    }

    /// Refuses a URL whose host is an IP literal in the refused ranges (those of the resolver,
    /// `gateway.blockedCidrs` included) or that has no host. `reqwest` calls no resolver for a
    /// literal, so a request through [`Self::client`] with `true` checks it first.
    pub fn check_literal(&self, url: &Url) -> Result<(), AddressRefused> {
        if self.blocked.allows_literal(url) {
            Ok(())
        } else {
            Err(AddressRefused(
                url.host_str().unwrap_or_default().to_owned(),
            ))
        }
    }

    /// The checked client when `block_private_addresses`.
    pub fn client(&self, block_private_addresses: bool) -> &Client {
        if block_private_addresses {
            &self.checked
        } else {
            &self.unchecked
        }
    }
}

#[cfg(test)]
mod tests;
