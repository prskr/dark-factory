//! Name resolution of the proxy and the destinations it refuses.

use std::io;
use std::net::IpAddr;

pub use df_core::public_address::BlockedRanges;

use async_trait::async_trait;
use hickory_resolver::TokioResolver;
use hickory_resolver::config::{LookupIpStrategy, ResolverOpts};

/// Resolves hostnames; the proxy never lets the destination do it.
#[async_trait]
pub trait Resolver: Send + Sync {
    /// All addresses of `host`.
    async fn resolve(&self, host: &str) -> io::Result<Vec<IpAddr>>;
}

/// Resolver of the system configuration (`/etc/resolv.conf`), with caching.
pub struct SystemResolver(TokioResolver);

impl SystemResolver {
    pub fn new() -> io::Result<Self> {
        let mut builder = TokioResolver::builder_tokio().map_err(io::Error::other)?;
        let options = resolver_options(builder.options_mut().clone());
        *builder.options_mut() = options;
        Ok(Self(builder.build().map_err(io::Error::other)?))
    }
}

#[async_trait]
impl Resolver for SystemResolver {
    async fn resolve(&self, host: &str) -> io::Result<Vec<IpAddr>> {
        let lookup = self.0.lookup_ip(host).await.map_err(io::Error::other)?;
        Ok(lookup.iter().collect())
    }
}

/// Looks up IPv4 first: hickory defaults to IPv6 first, which fails from clusters without IPv6
/// egress when the destination is dual-stack (the proxy connects to the first address).
fn resolver_options(mut system: ResolverOpts) -> ResolverOpts {
    system.ip_strategy = LookupIpStrategy::Ipv4thenIpv6;
    system
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups_prefer_ipv4() {
        // What `SystemResolver::new` builds its resolver with: the system's options, IPv4 first.
        let mut system = ResolverOpts::default();
        system.attempts = 7;
        let options = resolver_options(system);
        assert_eq!(options.ip_strategy, LookupIpStrategy::Ipv4thenIpv6);
        assert_eq!(options.attempts, 7, "the other system settings are kept");
    }
}
