//! Stores transcript events as items for tests, the way a session without timers would: chunks
//! join the run's open message, any other event closes it. Not for production code.

use df_core::{RunId, TaskId};
use df_proto::transcript::v1::Event;
use jiff::Timestamp;
use sqlx::PgPool;

use super::items::{BuiltItem, ItemState};
use super::writer::{Draft, ItemRecord, StoredItem};
use super::{ItemWriter, PreparedEvent, is_chunk, lock_run_and_task, runtime};
use crate::pool::DbError;

/// Stores the runtime `event` with sequence number `seq` for the run. Returns the id of the item
/// it created or changed, `None` for a duplicate.
pub async fn store_event(
    pool: &PgPool,
    task: TaskId,
    run: RunId,
    seq: u64,
    event: Event,
) -> Result<Option<i64>, DbError> {
    let prepared = PreparedEvent {
        seq,
        kind: runtime::kind_of(&event),
        schema_version: super::SCHEMA_VERSION,
        occurred_at: event
            .occurred_at
            .as_ref()
            .and_then(df_proto::time::from_proto)
            .unwrap_or_else(Timestamp::now),
        prompt_id: match &event.kind {
            Some(df_proto::transcript::v1::event::Kind::UserMessage(m)) => m.prompt_id.parse().ok(),
            _ => None,
        },
        event,
    };
    let mut tx = pool.begin().await?;
    let lock = lock_run_and_task(&mut tx, run, task).await?;
    let mut writer = ItemWriter::new(&lock);
    let open = last_item(&mut tx, run).await?;
    let id = if is_chunk(prepared.kind) {
        let draft = match open {
            Some(stored)
                if stored.built.state == ItemState::Streaming
                    && stored.built.accepts_chunk(&prepared.event) =>
            {
                if stored.built.last_seq >= seq {
                    return Ok(None);
                }
                let mut draft = Draft {
                    id: Some(stored.id),
                    built: stored.built,
                };
                draft
                    .built
                    .push_chunk(seq, prepared.occurred_at, &prepared.event);
                Some(draft)
            }
            other => {
                close(&mut tx, &mut writer, other, false).await?;
                BuiltItem::from_event(seq, prepared.occurred_at, &prepared.event)
                    .map(|built| Draft { id: None, built })
            }
        };
        match draft {
            Some(mut draft) => {
                writer
                    .write_draft(&mut tx, &mut draft, super::SCHEMA_VERSION)
                    .await?;
                draft.id
            }
            None => None,
        }
    } else {
        let interrupts = super::items::interrupts_open_items(&prepared.event);
        close(&mut tx, &mut writer, open, interrupts).await?;
        writer.append_runtime(&mut tx, &prepared).await?
    };
    writer.finish(&mut tx).await?;
    tx.commit().await?;
    Ok(id)
}

/// The newest item of the run.
async fn last_item(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: RunId,
) -> Result<Option<StoredItem>, DbError> {
    let row = sqlx::query_as!(
        ItemRecord,
        r#"
        SELECT id, state, turn_id, first_seq, last_seq, occurred_at, updated_at, payload
        FROM transcript_items
        WHERE run_id = $1 AND first_seq IS NOT NULL
        ORDER BY id DESC LIMIT 1
        "#,
        run.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await?;
    row.map(StoredItem::try_from).transpose()
}

/// Closes the open message or thought `stored` (written complete).
async fn close(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    writer: &mut ItemWriter<'_>,
    stored: Option<StoredItem>,
    interrupts: bool,
) -> Result<(), DbError> {
    let Some(mut stored) = stored else {
        return Ok(());
    };
    let before = stored.built.state;
    if interrupts {
        stored.built.interrupt();
    } else {
        stored.built.close();
    }
    if stored.built.state != before {
        let mut draft = Draft {
            id: Some(stored.id),
            built: stored.built,
        };
        writer
            .write_draft(tx, &mut draft, super::SCHEMA_VERSION)
            .await?;
    }
    Ok(())
}
