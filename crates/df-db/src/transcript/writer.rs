//! The one writer of transcript items: runtime events keyed by `(run, seq)` and control-plane
//! items (forge and factory activity, notices) keyed by `(run, source_key)`.
//!
//! Every write needs a [`RunTaskLock`], gives the item a new revision (design D5) and ends with
//! one `transcript_item` notification carrying the newest revision of the transaction.

use df_core::RunId;
use df_proto::transcript::v1::{Event, ForgeActivity, Item, forge_activity, item};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use sqlx::{PgExecutor, Postgres, Transaction};

use super::items::{
    BuiltItem, ItemState, clean_text, content_is_blank, interrupts_open_items, payload_of,
};
use super::{
    KIND_AGENT_MESSAGE, KIND_FACTORY_ACTIVITY, KIND_FORGE_ACTIVITY, KIND_NOTICE, KIND_PLAN,
    KIND_THOUGHT, KIND_TOOL_CALL, PreparedEvent, RunTaskLock, SCHEMA_VERSION, forge_event, runtime,
};
use crate::notify::{Notification, publish};
use crate::pool::DbError;
use crate::tasks::{mark_prompt_delivered, message_forge_event};

/// An agent message or thought a session holds while it streams (design D3). It owns the item
/// from its first chunk; `id` is set once the row exists.
#[derive(Debug, Clone)]
pub struct Draft {
    pub id: Option<i64>,
    pub built: BuiltItem,
}

/// An item as the database holds it.
#[derive(Debug, Clone)]
pub struct StoredItem {
    pub id: i64,
    pub built: BuiltItem,
}

/// Writes the transcript items of one transaction for a locked run and publishes one
/// `transcript_item` notification with the newest revision at [`Self::finish`] (delivered when
/// the transaction commits). Forgetting `finish` loses the notification, not the items.
#[must_use = "call `finish` to publish the notification"]
#[derive(Debug)]
pub struct ItemWriter<'l> {
    lock: &'l RunTaskLock,
    newest: Option<i64>,
}

impl<'l> ItemWriter<'l> {
    pub fn new(lock: &'l RunTaskLock) -> Self {
        Self { lock, newest: None }
    }

    /// Applies a runtime `event` other than a chunk once per `(run, seq)` (chunks go through
    /// [`Self::write_draft`]). Returns the item id, `None` for a duplicate. Forge and factory
    /// activity are refused (the runtime must not write them). A newly stored `UserMessage`
    /// marks its queued message as delivered by the run in the same transaction; a duplicate
    /// leaves delivery unchanged. A `TurnEnded` with stop reason cancelled or error marks the
    /// run's open items `interrupted` first.
    pub async fn append_runtime(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        event: &PreparedEvent,
    ) -> Result<Option<i64>, DbError> {
        if !runtime::kind_allowed_from_runtime(event.kind) {
            return Err(DbError::InvalidData(format!(
                "`{}` events are written by the control plane only",
                event.kind
            )));
        }
        if runtime::is_chunk(event.kind) {
            return Err(DbError::InvalidData(
                "chunks are written through drafts".into(),
            ));
        }
        if interrupts_open_items(&event.event) {
            self.interrupt_open(tx).await?;
        }
        let id = self.apply_runtime(tx, event).await?;
        if let (Some(_), Some(prompt_id)) = (id, event.prompt_id) {
            mark_prompt_delivered(&mut **tx, self.lock.task_id, prompt_id, self.lock.run_id)
                .await?;
            // The event comes from the stored message, never from the runtime's event.
            // Only the run that delivered the prompt first writes the item.
            if let Some(received) =
                message_forge_event(&mut **tx, self.lock.task_id, prompt_id, self.lock.run_id)
                    .await?
            {
                let activity = ForgeActivity {
                    kind: Some(forge_activity::Kind::WebhookReceived(received)),
                };
                self.append_control(tx, &format!("webhook:{prompt_id}"), &forge_event(activity))
                    .await?;
            }
        }
        Ok(id)
    }

    async fn apply_runtime(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        event: &PreparedEvent,
    ) -> Result<Option<i64>, DbError> {
        use df_proto::transcript::v1::event::Kind;
        let at = event.occurred_at;
        match &event.event.kind {
            Some(Kind::ToolCall(call)) => {
                let existing = self
                    .find_tool_call(tx, &event.event.turn_id, &call.tool_call_id)
                    .await?;
                if existing.is_some() {
                    return Ok(None);
                }
            }
            Some(Kind::ToolCallUpdate(update)) => {
                if let Some(mut stored) = self
                    .find_tool_call(tx, &event.event.turn_id, &update.tool_call_id)
                    .await?
                {
                    let before = stored.built.last_seq;
                    stored.built.merge_update(event.seq, at, update);
                    return self.update_if_changed(tx, &stored, before).await;
                }
            }
            Some(Kind::Plan(_)) => {
                if let Some(mut stored) = self.find_plan(tx, &event.event.turn_id).await? {
                    let before = stored.built.last_seq;
                    stored.built.replace_plan(event.seq, at, &event.event);
                    return self.update_if_changed(tx, &stored, before).await;
                }
            }
            _ => {}
        }
        let Some(built) = BuiltItem::from_event(event.seq, at, &event.event) else {
            return Err(DbError::InvalidData(
                "transcript event without a kind".into(),
            ));
        };
        self.insert(tx, &built, None, event.schema_version).await
    }

    async fn update_if_changed(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        stored: &StoredItem,
        last_seq_before: u64,
    ) -> Result<Option<i64>, DbError> {
        if stored.built.last_seq == last_seq_before {
            return Ok(None);
        }
        self.update(tx, stored.id, &stored.built).await?;
        Ok(Some(stored.id))
    }

    /// Stores a forge activity, factory activity or notice `event` of the control plane once per
    /// `(run, source_key)`. Returns the item id, `None` for a duplicate. Any other kind is
    /// refused.
    pub async fn append_control(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        source_key: &str,
        event: &Event,
    ) -> Result<Option<i64>, DbError> {
        let built = BuiltItem::from_event(0, Timestamp::now(), event)
            .filter(|built| {
                matches!(
                    built.kind(),
                    KIND_FORGE_ACTIVITY | KIND_FACTORY_ACTIVITY | KIND_NOTICE
                )
            })
            .ok_or_else(|| {
                DbError::InvalidData(
                    "only forge and factory activity and notices are control-plane transcript items"
                        .into(),
                )
            })?;
        self.insert(tx, &built, Some(source_key), SCHEMA_VERSION)
            .await
    }

    /// Inserts or rewrites the item of a streaming message or thought: a new row for a draft
    /// without an id, otherwise an update with a new revision. Sets `draft.id`.
    pub async fn write_draft(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        draft: &mut Draft,
        schema_version: i32,
    ) -> Result<(), DbError> {
        if let Some(id) = draft.id {
            self.update(tx, id, &draft.built).await
        } else {
            let id = self.insert(tx, &draft.built, None, schema_version).await?;
            draft.id = Some(id.ok_or_else(|| {
                DbError::InvalidData("the draft's first event is stored already".into())
            })?);
            Ok(())
        }
    }

    /// Marks every `streaming` item of the run `interrupted` (design D7). Returns how many.
    pub async fn interrupt_open(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
    ) -> Result<usize, DbError> {
        let revisions = sqlx::query_scalar!(
            r#"
            UPDATE transcript_items
            SET state = 'interrupted', revision = nextval('transcript_item_revisions'),
                updated_at = now()
            WHERE run_id = $1 AND state = 'streaming'
            RETURNING revision AS "revision!"
            "#,
            self.lock.run_id.as_uuid()
        )
        .fetch_all(&mut **tx)
        .await?;
        self.newest = self.newest.max(revisions.iter().copied().max());
        Ok(revisions.len())
    }

    async fn insert(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        built: &BuiltItem,
        source_key: Option<&str>,
        schema_version: i32,
    ) -> Result<Option<i64>, DbError> {
        let (first_seq, last_seq) = match source_key {
            Some(_) => (None, None),
            None => (
                Some(seq_i64(built.first_seq)?),
                Some(seq_i64(built.last_seq)?),
            ),
        };
        let row = sqlx::query!(
            r#"
            WITH next AS (SELECT nextval('transcript_item_revisions') AS revision)
            INSERT INTO transcript_items
                (task_id, run_id, revision, created_revision, kind, state, turn_id, first_seq,
                 last_seq, source_key, schema_version, occurred_at, updated_at, payload, text)
            SELECT $1, $2, next.revision, next.revision, $3, $4, $5, $6, $7, $8, $9, $10, $11,
                   $12, $13
            FROM next
            ON CONFLICT DO NOTHING
            RETURNING id, revision
            "#,
            self.lock.task_id.as_uuid(),
            self.lock.run_id.as_uuid(),
            built.kind(),
            built.state.as_str(),
            built.turn_id,
            first_seq,
            last_seq,
            source_key,
            schema_version,
            built.occurred_at.to_sqlx(),
            built.updated_at.to_sqlx(),
            payload_of(&built.item)?,
            built.text().map(|text| clean_text(&text)),
        )
        .fetch_optional(&mut **tx)
        .await?;
        let Some(row) = row else { return Ok(None) };
        self.newest = self.newest.max(Some(row.revision));
        Ok(Some(row.id))
    }

    async fn update(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        id: i64,
        built: &BuiltItem,
    ) -> Result<(), DbError> {
        // A page that reconnects morphs the items it has and appends the ones it does not
        // (design D5). An agent message that was blank has no element on the page, so the write
        // that first gives it text which is not whitespace moves `created_revision` to this
        // revision: from it on, a page that has seen the revision shows the message (D10).
        // Only an agent message can become visible, so every other update skips the read.
        let became_visible = match &built.item.kind {
            Some(item::Kind::AgentMessage(message)) if !content_is_blank(&message.content) => {
                let old = sqlx::query!(r#"SELECT payload FROM transcript_items WHERE id = $1"#, id)
                    .fetch_one(&mut **tx)
                    .await?;
                let old: Item = serde_json::from_value(old.payload)?;
                matches!(
                    &old.kind,
                    Some(item::Kind::AgentMessage(old_message))
                        if content_is_blank(&old_message.content)
                )
            }
            _ => false,
        };
        let revision = sqlx::query_scalar!(
            r#"
            WITH next AS (SELECT nextval('transcript_item_revisions') AS revision)
            UPDATE transcript_items
            SET revision = next.revision,
                created_revision = CASE WHEN $7 THEN next.revision ELSE created_revision END,
                state = $2, last_seq = $3, updated_at = $4, payload = $5, text = $6
            FROM next
            WHERE id = $1
            RETURNING transcript_items.revision
            "#,
            id,
            built.state.as_str(),
            seq_i64(built.last_seq)?,
            built.updated_at.to_sqlx(),
            payload_of(&built.item)?,
            built.text().map(|text| clean_text(&text)),
            became_visible,
        )
        .fetch_one(&mut **tx)
        .await?;
        self.newest = self.newest.max(Some(revision));
        Ok(())
    }

    async fn find_tool_call(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        turn_id: &str,
        tool_call_id: &str,
    ) -> Result<Option<StoredItem>, DbError> {
        let row = sqlx::query_as!(
            ItemRecord,
            r#"
            SELECT id, state, turn_id, first_seq, last_seq, occurred_at, updated_at, payload
            FROM transcript_items
            WHERE run_id = $1 AND kind = $2 AND turn_id = $3
              AND payload #>> '{toolCall,toolCallId}' = $4
            "#,
            self.lock.run_id.as_uuid(),
            KIND_TOOL_CALL,
            turn_id,
            tool_call_id
        )
        .fetch_optional(&mut **tx)
        .await?;
        row.map(StoredItem::try_from).transpose()
    }

    async fn find_plan(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        turn_id: &str,
    ) -> Result<Option<StoredItem>, DbError> {
        let row = sqlx::query_as!(
            ItemRecord,
            r#"
            SELECT id, state, turn_id, first_seq, last_seq, occurred_at, updated_at, payload
            FROM transcript_items
            WHERE run_id = $1 AND kind = $2 AND turn_id = $3
            "#,
            self.lock.run_id.as_uuid(),
            KIND_PLAN,
            turn_id
        )
        .fetch_optional(&mut **tx)
        .await?;
        row.map(StoredItem::try_from).transpose()
    }

    /// Publishes `transcript_item` with the newest revision this writer stored; nothing if it
    /// stored none.
    pub async fn finish(self, tx: &mut Transaction<'_, Postgres>) -> Result<(), DbError> {
        let Some(revision) = self.newest else {
            return Ok(());
        };
        let task_id = self.lock.task_id;
        publish(
            &mut **tx,
            &Notification::TranscriptItem { task_id, revision },
        )
        .await
    }
}

/// The run's message or thought that is still `streaming`, for a session that takes over the
/// stream of the run (design D3).
pub async fn open_draft(
    executor: impl PgExecutor<'_>,
    run_id: RunId,
) -> Result<Option<Draft>, DbError> {
    let row = sqlx::query_as!(
        ItemRecord,
        r#"
        SELECT id, state, turn_id, first_seq, last_seq, occurred_at, updated_at, payload
        FROM transcript_items
        WHERE run_id = $1 AND state = 'streaming' AND kind IN ($2, $3)
        ORDER BY id DESC LIMIT 1
        "#,
        run_id.as_uuid(),
        KIND_AGENT_MESSAGE,
        KIND_THOUGHT
    )
    .fetch_optional(executor)
    .await?;
    Ok(row
        .map(StoredItem::try_from)
        .transpose()?
        .map(|stored| Draft {
            id: Some(stored.id),
            built: stored.built,
        }))
}

fn seq_i64(seq: u64) -> Result<i64, DbError> {
    i64::try_from(seq)
        .map_err(|_out_of_range| DbError::InvalidData("sequence number out of range".into()))
}

/// A `transcript_items` row without the search columns.
pub(super) struct ItemRecord {
    pub id: i64,
    pub state: String,
    pub turn_id: String,
    pub first_seq: Option<i64>,
    pub last_seq: Option<i64>,
    pub occurred_at: jiff_sqlx::Timestamp,
    pub updated_at: jiff_sqlx::Timestamp,
    pub payload: serde_json::Value,
}

impl TryFrom<ItemRecord> for StoredItem {
    type Error = DbError;

    fn try_from(row: ItemRecord) -> Result<Self, DbError> {
        let state = ItemState::from_column(&row.state)?;
        let item: Item = serde_json::from_value(row.payload)?;
        let seq = |value: Option<i64>| {
            u64::try_from(value.unwrap_or_default())
                .map_err(|_negative| DbError::InvalidData("negative sequence number".into()))
        };
        Ok(Self {
            id: row.id,
            built: BuiltItem {
                state,
                turn_id: row.turn_id,
                first_seq: seq(row.first_seq)?,
                last_seq: seq(row.last_seq)?,
                occurred_at: row.occurred_at.into(),
                updated_at: row.updated_at.into(),
                item,
            },
        })
    }
}
