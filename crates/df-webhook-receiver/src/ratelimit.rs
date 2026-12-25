//! A token bucket per client address.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ipnet::IpNet;
use tokio::time::Instant;

/// Time in which an empty bucket fills up again; an idle bucket older than this is dropped.
const WINDOW: Duration = Duration::from_secs(60);

pub(crate) struct RateLimiter {
    per_minute: u32,
    trusted: Vec<IpNet>,
    buckets: Mutex<Buckets>,
}

struct Buckets {
    by_client: HashMap<IpAddr, Bucket>,
    pruned: Instant,
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

impl RateLimiter {
    pub(crate) fn new(per_minute: u32, trusted: Vec<IpNet>) -> Self {
        Self {
            per_minute,
            trusted,
            buckets: Mutex::new(Buckets {
                by_client: HashMap::new(),
                pruned: Instant::now(),
            }),
        }
    }

    /// The address to count: the peer's, or behind a trusted proxy the right-most address of
    /// `X-Forwarded-For` that is not a trusted proxy itself (everything left of it is the
    /// client's own claim).
    pub(crate) fn client<'a>(
        &self,
        peer: IpAddr,
        forwarded: impl DoubleEndedIterator<Item = &'a str>,
    ) -> IpAddr {
        let trusted = |ip: &IpAddr| self.trusted.iter().any(|net| net.contains(ip));
        let mut client = peer.to_canonical();
        for hop in forwarded.flat_map(|value| value.split(',')).rev() {
            if !trusted(&client) {
                break;
            }
            let Ok(hop) = hop.trim().parse::<IpAddr>() else {
                break;
            };
            client = hop.to_canonical();
        }
        client
    }

    /// Takes a token of `client`'s bucket; `false` when it is empty.
    pub(crate) fn allow(&self, client: IpAddr) -> bool {
        let now = Instant::now();
        let capacity = f64::from(self.per_minute);
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if now.duration_since(buckets.pruned) >= WINDOW {
            buckets
                .by_client
                .retain(|_, bucket| now.duration_since(bucket.at) < WINDOW);
            buckets.pruned = now;
        }
        let bucket = buckets.by_client.entry(client).or_insert(Bucket {
            tokens: capacity,
            at: now,
        });
        let refilled = now.duration_since(bucket.at).as_secs_f64() / WINDOW.as_secs_f64();
        bucket.tokens = capacity.min(bucket.tokens + refilled * capacity);
        bucket.at = now;
        if bucket.tokens < 1.0 {
            return false;
        }
        bucket.tokens -= 1.0;
        true
    }
}
