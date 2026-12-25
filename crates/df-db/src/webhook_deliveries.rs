//! The events the webhook receiver delivered (`webhook-receiver` design D8).

use std::str::FromStr;

use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::{PgExecutor, PgPool};

use crate::pool::DbError;

/// What became of a delivered event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryOutcome {
    Applied,
    Rejected,
}

impl DeliveryOutcome {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Rejected => "rejected",
        }
    }
}

impl FromStr for DeliveryOutcome {
    type Err = DbError;

    fn from_str(text: &str) -> Result<Self, DbError> {
        [Self::Applied, Self::Rejected]
            .into_iter()
            .find(|outcome| outcome.as_str() == text)
            .ok_or_else(|| DbError::InvalidData(format!("delivery outcome `{text}`")))
    }
}

/// The recorded outcome of an event of `receiver_id`.
pub async fn recorded(
    db: impl PgExecutor<'_>,
    receiver_id: &str,
    event_id: &str,
) -> Result<Option<DeliveryOutcome>, DbError> {
    let outcome = sqlx::query_scalar!(
        "SELECT outcome FROM webhook_deliveries WHERE receiver_id = $1 AND event_id = $2",
        receiver_id,
        event_id,
    )
    .fetch_optional(db)
    .await?;
    outcome.map(|outcome| outcome.parse()).transpose()
}

/// Records an event; `false` if it is recorded already. Waits for a concurrent transaction that
/// records the same event.
pub async fn record(
    db: impl PgExecutor<'_>,
    receiver_id: &str,
    event_id: &str,
    outcome: DeliveryOutcome,
) -> Result<bool, DbError> {
    let done = sqlx::query!(
        "INSERT INTO webhook_deliveries (receiver_id, event_id, outcome) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
        receiver_id,
        event_id,
        outcome.as_str(),
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Deletes the rows recorded before `before`; returns their number.
pub async fn delete_before(pool: &PgPool, before: Timestamp) -> Result<u64, DbError> {
    let done = sqlx::query!(
        "DELETE FROM webhook_deliveries WHERE recorded_at < $1",
        before.to_sqlx() as _,
    )
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
mod tests;
