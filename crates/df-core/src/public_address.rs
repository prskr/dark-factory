//! Which addresses an untrusted outbound target may reach (`lifecycle-events` design D4).
//!
//! Project subscriptions are entered by users, so the control plane must not send them to its own
//! network: the delivery client's resolver drops every address this module refuses, and literal
//! IP URLs are checked when a subscription is saved and before each attempt.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::host::strip_brackets;

/// Which targets project subscriptions may use.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ProjectTargets {
    /// `https` only, and no address this module refuses. Always the case in a release build.
    #[default]
    PublicHttps,
    /// Any scheme and address, for local development and the e2e suite: set only by
    /// `serve --unrestricted-project-subscriptions`, which exists only in a build with the Cargo
    /// feature `dev-tools`.
    Unrestricted,
}

/// Whether `addr` is a public unicast address: not loopback, private (RFC 1918), CGNAT
/// (`100.64.0.0/10`), link-local, unique-local (`fc00::/7`), unspecified, broadcast or
/// documentation, and not an IPv4-mapped IPv6 form of one of these.
pub fn is_public(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map_or_else(|| is_public_v6(v6), is_public_v4),
    }
}

/// Error of a CIDR string in `gateway.blockedCidrs`.
pub type CidrParseError = ipnet::AddrParseError;

/// Ranges refused besides those [`is_public`] covers: `0.0.0.0/8`, multicast and reserved
/// (`224.0.0.0/3`), IPv6 multicast and NAT64 (a translator maps `64:ff9b::a00:1` to 10.0.0.1).
const ALSO_BLOCKED: &[&str] = &[
    "0.0.0.0/8",
    "224.0.0.0/3",
    "64:ff9b::/96",
    "64:ff9b:1::/48",
    "ff00::/8",
];

/// The destinations the egress gateway and the control plane's requests to remote servers refuse:
/// every address that is not [`is_public`], the ranges of [`ALSO_BLOCKED`] and the configured
/// `gateway.blockedCidrs` (the cluster's pod and Service CIDRs).
#[derive(Debug, Clone)]
pub struct BlockedRanges {
    nets: Vec<ipnet::IpNet>,
    /// Whether a non-public address is refused; off only in [`Self::none`].
    public_only: bool,
}

/// The built-in ranges without any configured one.
impl Default for BlockedRanges {
    fn default() -> Self {
        Self {
            // The list is constant and valid (a test builds it).
            nets: ALSO_BLOCKED
                .iter()
                .filter_map(|net| net.parse().ok())
                .collect(),
            public_only: true,
        }
    }
}

impl BlockedRanges {
    /// No range is blocked: for tests that reach a fake upstream on the loopback address through
    /// the destination check.
    #[cfg(any(test, feature = "test-util"))]
    pub fn none() -> Self {
        Self {
            nets: Vec::new(),
            public_only: false,
        }
    }

    /// The built-in ranges plus `extra`, as CIDR strings.
    pub fn new<'a>(extra: impl IntoIterator<Item = &'a str>) -> Result<Self, CidrParseError> {
        let mut ranges = Self::default();
        for net in extra {
            ranges.nets.push(net.parse()?);
        }
        Ok(ranges)
    }

    /// Whether the host of `url` may be connected to without resolving it: `true` for a domain
    /// name (the resolver checks it), `false` for an IP literal in these ranges and for a URL
    /// without host.
    pub fn allows_literal(&self, url: &url::Url) -> bool {
        match url.host_str() {
            None => false,
            Some(host) => strip_brackets(host)
                .parse::<IpAddr>()
                .map_or(true, |ip| !self.contains(ip)),
        }
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        // `::ffff:10.0.0.5` reaches 10.0.0.5.
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
            v4 @ IpAddr::V4(_) => v4,
        };
        (self.public_only && !is_public(ip)) || self.nets.iter().any(|net| net.contains(&ip))
    }
}

fn is_public_v4(addr: Ipv4Addr) -> bool {
    let [first, second, ..] = addr.octets();
    let cgnat = first == 100 && (second & 0xc0) == 64;
    !(addr.is_loopback()
        || addr.is_private()
        || cgnat
        || addr.is_link_local()
        || addr.is_unspecified()
        || addr.is_broadcast()
        || addr.is_documentation())
}

fn is_public_v6(addr: Ipv6Addr) -> bool {
    let [first, second, ..] = addr.segments();
    let documentation = first == 0x2001 && second == 0x0db8;
    !(addr.is_loopback()
        || addr.is_unspecified()
        || addr.is_unique_local()
        || addr.is_unicast_link_local()
        || documentation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public(addr: &str) -> bool {
        is_public(addr.parse().unwrap())
    }

    #[test]
    fn internal_addresses_are_refused() {
        for addr in [
            "127.0.0.1",
            "127.255.0.9",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "100.127.255.254",
            "169.254.169.254",
            "0.0.0.0",
            "255.255.255.255",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "::1",
            "::",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "2001:db8::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:100.64.0.1",
        ] {
            assert!(!public(addr), "{addr} must be refused");
        }
    }

    #[test]
    fn public_addresses_pass() {
        for addr in [
            "1.1.1.1",
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "2a00:1450:4001::200e",
            "::ffff:1.1.1.1",
        ] {
            assert!(public(addr), "{addr} must pass");
        }
    }

    #[test]
    fn private_and_special_ranges_are_blocked() {
        let blocked = BlockedRanges::new([]).unwrap();
        for ip in [
            "10.0.0.5",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "127.0.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "192.0.2.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "64:ff9b::a00:1",
            "64:ff9b:1::a00:1",
            "::ffff:10.0.0.5",
            "::ffff:127.0.0.1",
        ] {
            assert!(blocked.contains(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "1.1.1.1",
            "172.32.0.1",
            "100.128.0.1",
            "93.184.216.34",
            "2606:4700::1111",
        ] {
            assert!(!blocked.contains(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn every_built_in_range_parses() {
        assert_eq!(BlockedRanges::default().nets.len(), ALSO_BLOCKED.len());
    }

    #[test]
    fn configured_cidrs_extend_the_list() {
        let blocked = BlockedRanges::new(["93.184.216.0/24"]).unwrap();
        assert!(blocked.contains("93.184.216.9".parse().unwrap()));
        assert!(BlockedRanges::new(["nonsense"]).is_err());
    }

    #[test]
    fn literal_ip_urls_are_checked() {
        let blocked = BlockedRanges::default();
        let check = |url: &str| blocked.allows_literal(&url::Url::parse(url).unwrap());
        assert!(!check("http://127.0.0.1:8080/hook"));
        assert!(!check("https://[64:ff9b::a00:1]/hook"));
        assert!(!check("https://[::1]/hook"));
        assert!(!check("https://[::ffff:10.0.0.1]/hook"));
        assert!(!check("http://169.254.169.254/latest/meta-data"));
        assert!(check("https://1.1.1.1/hook"));
        assert!(check("https://[2606:4700:4700::1111]/hook"));
        assert!(check("https://hooks.example.org/hook"));
    }
}
