//! Reports of `not-allowlisted` requests to the control plane over `GatewayEvents.ReportDenial`
//! (iter2-egress-approvals design D2, egress-held-connections design D3): when a request is held
//! or denied, at most once per report interval per run, host and port, fire-and-forget with one
//! retry.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use df_proto::gateway::v1 as pb;
use df_proto::gateway::v1::gateway_events_client::GatewayEventsClient;
use df_proto::pbjson_types::Timestamp;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::link::{CallError, GrpcConnector};
use crate::policy::Policy;

/// Longest time between two reports of the same run, host and port. A hold duration below it is
/// the interval instead.
pub const REPORT_INTERVAL: Duration = Duration::from_secs(60);
/// Reports waiting for the reporter task; beyond that, new ones are dropped.
pub const QUEUE_CAPACITY: usize = 256;
/// Limit of one connect plus call.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// Delivers one report to the control plane.
#[async_trait]
pub trait DenialSink: Send + Sync {
    async fn report(&self, denial: pb::Denial) -> Result<(), CallError>;
}

/// What became of a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reported {
    /// Queued for the control plane.
    Queued,
    /// An earlier report of the same run, host and port is still within the interval.
    Suppressed,
    /// Not queued: the host is not one an allowlist entry can name exactly, or the queue is full
    /// or closed. It does not count toward the interval.
    Dropped,
}

/// Remembers when each run, host and port was last reported and queues the reports that are due.
pub struct DenialReports {
    last: Mutex<HashMap<ReportKey, Instant>>,
    queue: mpsc::Sender<pb::Denial>,
    interval: Duration,
}

impl DenialReports {
    /// The reports and the queue [`send_reports`] drains, holding up to `capacity` reports. With
    /// holds of `hold` (0 if the gateway holds nothing), a run, host and port is reported at most
    /// once per `min(`[`REPORT_INTERVAL`]`, hold)`, and once per [`REPORT_INTERVAL`] without
    /// holds.
    pub fn new(capacity: usize, hold: Duration) -> (Self, mpsc::Receiver<pb::Denial>) {
        let (queue, pending) = mpsc::channel(capacity);
        let interval = if hold.is_zero() {
            REPORT_INTERVAL
        } else {
            hold.min(REPORT_INTERVAL)
        };
        (
            Self {
                last: Mutex::default(),
                queue,
                interval,
            },
            pending,
        )
    }

    /// Queues a report of a `not-allowlisted` denial of `run_id` unless one was queued for the
    /// same host and port within the interval.
    pub fn denied(&self, run_id: &str, host: &str, port: u16) -> Reported {
        self.report(run_id, host, port, None)
    }

    /// Queues a report of a request of `run_id` that is held for `hold` from now. Always
    /// queued, whatever was reported before: it starts a new deadline.
    pub fn held(&self, run_id: &str, host: &str, port: u16, hold: Duration) -> Reported {
        self.report(run_id, host, port, Some(hold))
    }

    fn report(&self, run_id: &str, host: &str, port: u16, hold: Option<Duration>) -> Reported {
        let host = df_core::host::normalize_host(host);
        if df_core::host::validate_exact_host(&host).as_ref() != Ok(&host) {
            return Reported::Dropped;
        }
        let now = Instant::now();
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let key = ReportKey {
            run_id: run_id.to_string(),
            host,
            port,
        };
        if hold.is_none() && last.get(&key).is_some_and(|at| !self.expired(*at, now)) {
            return Reported::Suppressed;
        }
        let at = crate::flow::timestamp_now();
        let denial = pb::Denial {
            run_id: key.run_id.clone(),
            host: key.host.clone(),
            port: u32::from(port),
            hold_until: hold.map(|hold| after(&at, hold)),
            at: Some(at),
        };
        match self.queue.try_send(denial) {
            Ok(()) => {
                // Bounded by the report rate: only reports of the last interval stay.
                last.retain(|_, at| !self.expired(*at, now));
                last.insert(key, now);
                Reported::Queued
            }
            Err(error) => {
                tracing::debug!(%error, run_id, host = %key.host, port, "denial report dropped");
                Reported::Dropped
            }
        }
    }

    /// Forgets the runs that are not in `policy` and the reports older than the interval.
    pub fn retain_runs(&self, policy: Option<&Policy>) {
        let runs: HashSet<&str> = policy
            .into_iter()
            .flat_map(Policy::sandboxes)
            .map(|sandbox| sandbox.run_id.as_str())
            .collect();
        let now = Instant::now();
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, at| runs.contains(key.run_id.as_str()) && !self.expired(*at, now));
    }

    fn expired(&self, at: Instant, now: Instant) -> bool {
        now.duration_since(at) >= self.interval
    }

    #[cfg(test)]
    pub(crate) fn remembered(&self) -> usize {
        self.last.lock().map_or(0, |last| last.len())
    }

    /// Drains `queue` into `(run_id, host, port)` tuples.
    #[cfg(test)]
    pub(crate) fn queued(queue: &mut mpsc::Receiver<pb::Denial>) -> Vec<(String, String, u32)> {
        let mut reports = Vec::new();
        while let Ok(denial) = queue.try_recv() {
            reports.push((denial.run_id, denial.host, denial.port));
        }
        reports
    }
}

/// Sends `GatewayEvents.ReportDenial` calls over channels from `connector`.
pub struct GrpcDenialSink {
    connector: Arc<dyn GrpcConnector>,
    control_plane: String,
}

impl GrpcDenialSink {
    /// Reports to `control_plane` (`host:port`).
    pub fn new(connector: Arc<dyn GrpcConnector>, control_plane: String) -> Self {
        Self {
            connector,
            control_plane,
        }
    }
}

#[async_trait]
impl DenialSink for GrpcDenialSink {
    async fn report(&self, denial: pb::Denial) -> Result<(), CallError> {
        let channel = self
            .connector
            .connect(&self.control_plane)
            .await
            .map_err(|error| CallError::Transient(error.to_string()))?;
        GatewayEventsClient::new(channel)
            .report_denial(denial)
            .await?;
        Ok(())
    }
}

/// Sends the queued reports one after the other until `stop` or until the queue closes. A
/// report that fails transiently or takes longer than [`CALL_TIMEOUT`] is retried once, then
/// dropped; a refused one is dropped at once.
pub async fn send_reports(
    mut queue: mpsc::Receiver<pb::Denial>,
    sink: Arc<dyn DenialSink>,
    stop: CancellationToken,
) {
    loop {
        let denial = tokio::select! {
            () = stop.cancelled() => return,
            denial = queue.recv() => match denial {
                Some(denial) => denial,
                None => return,
            },
        };
        let mut error = None;
        for _attempt in 0..2 {
            match tokio::time::timeout(CALL_TIMEOUT, sink.report(denial.clone())).await {
                Ok(Ok(())) => {
                    error = None;
                    break;
                }
                Ok(Err(CallError::Permanent(refused))) => {
                    error = Some(refused);
                    break;
                }
                Ok(Err(CallError::Transient(failed))) => error = Some(failed),
                Err(elapsed) => error = Some(elapsed.to_string()),
            }
        }
        if let Some(error) = error {
            tracing::debug!(%error, run_id = %denial.run_id, host = %denial.host, port = denial.port, "denial report lost");
        }
    }
}

/// `timestamp` plus `delta`.
fn after(timestamp: &Timestamp, delta: Duration) -> Timestamp {
    let nanos = i64::from(timestamp.nanos) + i64::from(delta.subsec_nanos());
    Timestamp {
        seconds: timestamp.seconds
            + i64::try_from(delta.as_secs()).unwrap_or(0)
            + nanos / 1_000_000_000,
        nanos: i32::try_from(nanos % 1_000_000_000).unwrap_or(0),
    }
}

/// Run, host and port of one denial report.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ReportKey {
    run_id: String,
    host: String,
    port: u16,
}

#[cfg(test)]
mod tests;
