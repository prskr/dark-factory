//! The webhook receiver's last status, for the replicas that hold no stream
//! (`webhook-receiver` design D9).

use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;

use crate::pool::DbError;

/// The values of one `Status` message of the receiver.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusReport {
    pub spool_events: i64,
    pub spool_bytes: i64,
    pub oldest_event: Option<Timestamp>,
    pub dropped_total: i64,
    pub rejected_total: i64,
    pub retention_max_age: SignedDuration,
    /// The size limit of the spool; `0`: the receiver reported none.
    pub retention_max_bytes: i64,
}

impl StatusReport {
    /// Whether the receiver can resend an event whose delivery record, kept for `retention`,
    /// expired.
    pub fn expires_too_early(&self, retention: SignedDuration) -> bool {
        self.retention_max_age > retention
    }
}

/// The receiver as the control plane last saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiverStatus {
    /// The leader holds a stream: it reported within the last 45 seconds.
    pub connected: bool,
    pub last_seen: Timestamp,
    pub report: StatusReport,
}

/// Stores a report of the open stream.
pub async fn store_status(pool: &PgPool, report: &StatusReport) -> Result<(), DbError> {
    sqlx::query!(
        "INSERT INTO webhook_receiver_status (connected, last_seen, spool_events, spool_bytes,
             oldest_event, dropped_total, rejected_total, retention_max_age_seconds,
             retention_max_bytes)
         VALUES (true, now(), $1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (singleton) DO UPDATE SET connected = true, last_seen = now(),
             spool_events = $1, spool_bytes = $2, oldest_event = $3, dropped_total = $4,
             rejected_total = $5, retention_max_age_seconds = $6, retention_max_bytes = $7",
        report.spool_events,
        report.spool_bytes,
        report.oldest_event.map(jiff_sqlx::ToSqlx::to_sqlx) as _,
        report.dropped_total,
        report.rejected_total,
        report.retention_max_age.as_secs(),
        report.retention_max_bytes,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Records that the stream ended; the last values stay.
pub async fn set_disconnected(pool: &PgPool) -> Result<(), DbError> {
    sqlx::query!("UPDATE webhook_receiver_status SET connected = false")
        .execute(pool)
        .await?;
    Ok(())
}

/// The stored status; `None` if the receiver never reported.
pub async fn status(pool: &PgPool) -> Result<Option<ReceiverStatus>, DbError> {
    // 45 s: three of the receiver's status intervals.
    let row = sqlx::query!(
        r#"SELECT (connected AND last_seen > now() - interval '45 seconds') AS "connected!",
             last_seen, spool_events, spool_bytes, oldest_event, dropped_total, rejected_total,
             retention_max_age_seconds, retention_max_bytes
         FROM webhook_receiver_status"#
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| ReceiverStatus {
        connected: row.connected,
        last_seen: row.last_seen.into(),
        report: StatusReport {
            spool_events: row.spool_events,
            spool_bytes: row.spool_bytes,
            oldest_event: row.oldest_event.map(Into::into),
            dropped_total: row.dropped_total,
            rejected_total: row.rejected_total,
            retention_max_age: SignedDuration::from_secs(row.retention_max_age_seconds),
            retention_max_bytes: row.retention_max_bytes,
        },
    }))
}

#[cfg(test)]
mod tests;
