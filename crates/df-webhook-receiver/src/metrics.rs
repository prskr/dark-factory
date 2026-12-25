//! What the receiver counts. No attribute carries a plugin secret or event content.

use std::sync::atomic::{AtomicU64, Ordering};

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};

pub const ACCEPTED: &str = "df.webhook_receiver.events.accepted";
pub const REJECTED: &str = "df.webhook_receiver.events.rejected";
pub const DROPPED: &str = "df.webhook_receiver.events.dropped";
pub const SPOOL_EVENTS: &str = "df.webhook_receiver.spool.events";
pub const SPOOL_SIZE: &str = "df.webhook_receiver.spool.size";
pub const OLDEST_AGE: &str = "df.webhook_receiver.spool.oldest_age";
pub const CONNECTED: &str = "df.webhook_receiver.connected";

/// Why a request was refused at the webhook port, or a spooled event deleted as rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    UnknownRoute,
    TooLarge,
    Unauthorized,
    RateLimited,
    SpoolFailed,
    /// The control plane acked the event as `rejected`.
    ControlPlane,
    /// Spooled while the route had no secret, and its check failed.
    UnverifiedInvalid,
    RouteRemoved,
}

impl Reason {
    fn label(self) -> &'static str {
        match self {
            Reason::UnknownRoute => "unknown_route",
            Reason::TooLarge => "too_large",
            Reason::Unauthorized => "unauthorized",
            Reason::RateLimited => "rate_limited",
            Reason::SpoolFailed => "spool_failed",
            Reason::ControlPlane => "control_plane",
            Reason::UnverifiedInvalid => "unverified_invalid",
            Reason::RouteRemoved => "route_removed",
        }
    }
}

/// Why a spooled event was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    MaxAge,
    MaxBytes,
    /// Not a limit: the file could not be read and moved to `corrupt/`.
    Corrupt,
}

impl Limit {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Limit::MaxAge => "maxAge",
            Limit::MaxBytes => "maxBytes",
            Limit::Corrupt => "corrupt",
        }
    }
}

/// The counters, and the totals the `Status` message carries.
pub struct Metrics {
    accepted: Counter<u64>,
    rejected: Counter<u64>,
    dropped: Counter<u64>,
    rejected_total: AtomicU64,
    dropped_total: AtomicU64,
}

impl Metrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            accepted: meter.u64_counter(ACCEPTED).build(),
            rejected: meter.u64_counter(REJECTED).build(),
            dropped: meter.u64_counter(DROPPED).build(),
            rejected_total: AtomicU64::new(0),
            dropped_total: AtomicU64::new(0),
        }
    }

    pub(crate) fn accepted(&self) {
        self.accepted.add(1, &[]);
    }

    /// A request that never became an event.
    pub(crate) fn refused(&self, reason: Reason) {
        self.rejected
            .add(1, &[KeyValue::new("reason", reason.label())]);
    }

    /// A spooled event deleted as rejected.
    pub(crate) fn rejected(&self, reason: Reason) {
        self.refused(reason);
        self.rejected_total.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn dropped(&self, limit: Limit) {
        self.dropped
            .add(1, &[KeyValue::new("limit", limit.label())]);
        self.dropped_total.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn rejected_total(&self) -> u64 {
        self.rejected_total.load(Ordering::Relaxed)
    }

    pub(crate) fn dropped_total(&self) -> u64 {
        self.dropped_total.load(Ordering::Relaxed)
    }
}
