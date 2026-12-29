//! The item builder: folds the runtime's transcript events into transcript items (design D2).
//!
//! One builder serves the item writer, the drafts of the agent session and the equivalence test
//! of the migration. It is pure: no database, no clock (callers pass the time).

use std::collections::HashMap;

use df_proto::transcript::v1::{
    AgentMessage, ContentBlock, Event, Item, StopReason, ToolCall, ToolCallStatus, ToolCallUpdate,
    content_block, embedded_resource, event, item,
};
use jiff::Timestamp;
use serde_json::Value;

use super::runtime::{is_chunk, kind_of};
use super::{
    KIND_AGENT_MESSAGE, KIND_FACTORY_ACTIVITY, KIND_FORGE_ACTIVITY, KIND_NOTICE, KIND_PLAN,
    KIND_THOUGHT, KIND_TOOL_CALL, KIND_TURN_ENDED, KIND_TURN_STARTED, KIND_USER_MESSAGE,
};

/// The most text one agent message or thought item holds (design D11).
pub const ITEM_TEXT_CAP: usize = 1024 * 1024;

/// `transcript_items.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemState {
    /// A message or thought that still receives text, or a tool call that is not finished.
    Streaming,
    Complete,
    /// Stopped unfinished: a cancelled or failed turn, or the end of the run (design D7).
    Interrupted,
}

impl ItemState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::Complete => "complete",
            Self::Interrupted => "interrupted",
        }
    }

    /// The state in a `state` column; a value the table does not allow is invalid data.
    pub fn from_column(state: &str) -> Result<Self, crate::pool::DbError> {
        Self::parse(state).ok_or_else(|| {
            crate::pool::DbError::InvalidData(format!("unknown item state `{state}`"))
        })
    }

    /// `None` for a value the table does not allow.
    pub fn parse(state: &str) -> Option<Self> {
        match state {
            "streaming" => Some(Self::Streaming),
            "complete" => Some(Self::Complete),
            "interrupted" => Some(Self::Interrupted),
            _ => None,
        }
    }
}

/// An item of a run as the builder holds it; the database row without ids and revision.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltItem {
    pub state: ItemState,
    pub turn_id: String,
    /// Sequence number of the first and of the last event folded in.
    pub first_seq: u64,
    pub last_seq: u64,
    pub occurred_at: Timestamp,
    pub updated_at: Timestamp,
    pub item: Item,
}

/// What a run's end means for the items still open when the events run out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    Active,
    Ended,
}

impl BuiltItem {
    /// Starts the item an `event` creates; `None` for an event without a kind. A chunk starts a
    /// draft holding its text.
    pub fn from_event(seq: u64, at: Timestamp, event: &Event) -> Option<Self> {
        let (kind, state) = match event.kind.as_ref()? {
            event::Kind::TurnStarted(v) => {
                (item::Kind::TurnStarted(v.clone()), ItemState::Complete)
            }
            event::Kind::UserMessage(v) => {
                (item::Kind::UserMessage(v.clone()), ItemState::Complete)
            }
            event::Kind::AgentMessageChunk(chunk) => (
                item::Kind::AgentMessage(AgentMessage {
                    message_id: chunk.message_id.clone(),
                    content: Vec::new(),
                }),
                ItemState::Streaming,
            ),
            event::Kind::AgentThoughtChunk(chunk) => (
                item::Kind::Thought(AgentMessage {
                    message_id: chunk.message_id.clone(),
                    content: Vec::new(),
                }),
                ItemState::Streaming,
            ),
            event::Kind::ToolCall(call) => (
                item::Kind::ToolCall(call.clone()),
                tool_state(call.status()),
            ),
            event::Kind::ToolCallUpdate(update) => {
                let mut call = ToolCall::default();
                apply_update(&mut call, update);
                (item::Kind::ToolCall(call), tool_state(update.status()))
            }
            event::Kind::Plan(v) => (item::Kind::Plan(v.clone()), ItemState::Complete),
            event::Kind::TurnEnded(v) => (item::Kind::TurnEnded(v.clone()), ItemState::Complete),
            event::Kind::Notice(v) => (item::Kind::Notice(v.clone()), ItemState::Complete),
            event::Kind::ForgeActivity(v) => {
                (item::Kind::ForgeActivity(v.clone()), ItemState::Complete)
            }
            event::Kind::FactoryActivity(v) => {
                (item::Kind::FactoryActivity(v.clone()), ItemState::Complete)
            }
        };
        let mut built = Self {
            state,
            turn_id: event.turn_id.clone(),
            first_seq: seq,
            last_seq: seq,
            occurred_at: at,
            updated_at: at,
            item: Item {
                kind: Some(kind),
                truncated: false,
            },
        };
        if let Some(block) = chunk_block(event) {
            built.append_block(block);
        }
        Some(built)
    }

    /// The `transcript_items.kind` of the item.
    pub const fn kind(&self) -> &'static str {
        match self.item.kind {
            Some(item::Kind::UserMessage(_)) => KIND_USER_MESSAGE,
            Some(item::Kind::AgentMessage(_)) => KIND_AGENT_MESSAGE,
            Some(item::Kind::Thought(_)) => KIND_THOUGHT,
            Some(item::Kind::ToolCall(_)) => KIND_TOOL_CALL,
            Some(item::Kind::Plan(_)) => KIND_PLAN,
            Some(item::Kind::Notice(_)) => KIND_NOTICE,
            Some(item::Kind::TurnStarted(_)) => KIND_TURN_STARTED,
            Some(item::Kind::TurnEnded(_)) => KIND_TURN_ENDED,
            Some(item::Kind::ForgeActivity(_)) => KIND_FORGE_ACTIVITY,
            Some(item::Kind::FactoryActivity(_)) => KIND_FACTORY_ACTIVITY,
            None => "unknown",
        }
    }

    /// Whether `event` is a chunk of this message or thought.
    pub fn accepts_chunk(&self, event: &Event) -> bool {
        match (&self.item.kind, &event.kind) {
            (Some(item::Kind::AgentMessage(m)), Some(event::Kind::AgentMessageChunk(c))) => {
                m.message_id == c.message_id
            }
            (Some(item::Kind::Thought(m)), Some(event::Kind::AgentThoughtChunk(c))) => {
                m.message_id == c.message_id
            }
            _ => false,
        }
    }

    /// Folds the chunk `event` (event `seq`) into the item. Returns the text this added as
    /// `(offset, text)`, with `offset` the byte length of the item text before it; `None` if
    /// nothing was added (a duplicate, a dropped chunk, a non-text block).
    pub fn push_chunk(
        &mut self,
        seq: u64,
        at: Timestamp,
        event: &Event,
    ) -> Option<(usize, String)> {
        if seq <= self.last_seq {
            return None;
        }
        self.last_seq = seq;
        self.updated_at = at;
        let offset = self.text_len();
        let block = chunk_block(event)?;
        self.append_block(block);
        let text = self.text()?;
        (text.len() > offset).then(|| (offset, text[offset..].to_owned()))
    }

    /// Merges a tool call update (event `seq`) into the item: set fields replace, lists replace
    /// as a whole. A seq already folded in changes nothing.
    pub fn merge_update(&mut self, seq: u64, at: Timestamp, update: &ToolCallUpdate) {
        if seq <= self.last_seq {
            return;
        }
        let Some(item::Kind::ToolCall(call)) = &mut self.item.kind else {
            return;
        };
        apply_update(call, update);
        self.last_seq = seq;
        self.updated_at = at;
        if update.status.is_some() {
            self.state = tool_state(update.status());
        }
    }

    /// Replaces the plan of this item by the one of a later event of the same turn.
    pub fn replace_plan(&mut self, seq: u64, at: Timestamp, event: &Event) {
        if seq <= self.last_seq {
            return;
        }
        if let Some(event::Kind::Plan(plan)) = &event.kind {
            self.item.kind = Some(item::Kind::Plan(plan.clone()));
            self.last_seq = seq;
            self.updated_at = at;
        }
    }

    /// A message or thought that is no longer open becomes `complete`.
    pub fn close(&mut self) {
        if self.is_text_item() && self.state == ItemState::Streaming {
            self.state = ItemState::Complete;
        }
    }

    /// An item that is still open becomes `interrupted`.
    pub fn interrupt(&mut self) {
        if self.state == ItemState::Streaming {
            self.state = ItemState::Interrupted;
        }
    }

    const fn is_text_item(&self) -> bool {
        matches!(
            self.item.kind,
            Some(item::Kind::AgentMessage(_) | item::Kind::Thought(_))
        )
    }

    /// The searchable text: the visible blocks of a user message joined by newlines, the text of
    /// an agent message. `None` for every other kind and for empty text.
    pub fn text(&self) -> Option<String> {
        let text = match &self.item.kind {
            Some(item::Kind::UserMessage(message)) => message
                .content
                .iter()
                .filter(|block| !block.hidden)
                .filter_map(text_of)
                .collect::<Vec<_>>()
                .join("\n"),
            Some(item::Kind::AgentMessage(message)) => {
                message.content.iter().filter_map(text_of).collect()
            }
            _ => return None,
        };
        (!text.is_empty()).then_some(text)
    }

    /// Byte length of the text of a message or thought.
    fn text_len(&self) -> usize {
        match &self.item.kind {
            Some(item::Kind::AgentMessage(m) | item::Kind::Thought(m)) => {
                m.content.iter().filter_map(text_of).map(str::len).sum()
            }
            _ => 0,
        }
    }

    /// Adds a block to a message or thought: text merges into a preceding text block and stops
    /// at the cap, other blocks keep their position.
    fn append_block(&mut self, mut block: ContentBlock) {
        let room = ITEM_TEXT_CAP.saturating_sub(self.text_len());
        let truncated = self.item.truncated;
        let Some(item::Kind::AgentMessage(message) | item::Kind::Thought(message)) =
            &mut self.item.kind
        else {
            return;
        };
        if truncated {
            return;
        }
        let Some(content_block::Kind::Text(text)) = &mut block.kind else {
            message.content.push(block);
            return;
        };
        text.text = text.text.replace('\0', "\u{FFFD}");
        let mut cut = false;
        if text.text.len() > room {
            let mut end = room;
            while !text.text.is_char_boundary(end) {
                end -= 1;
            }
            text.text.truncate(end);
            cut = true;
        }
        match message
            .content
            .last_mut()
            .and_then(|last| last.kind.as_mut())
        {
            Some(content_block::Kind::Text(previous)) => previous.text.push_str(&text.text),
            _ => message.content.push(block),
        }
        self.item.truncated |= cut;
    }
}

/// The text of a text block.
fn text_of(block: &ContentBlock) -> Option<&str> {
    match &block.kind {
        Some(content_block::Kind::Text(text)) => Some(&text.text),
        _ => None,
    }
}

/// Whether a message with these content blocks shows no bubble: every block is a text block
/// (or an embedded text resource) whose text is only whitespace, and a block without a kind
/// shows nothing. Any other block shows a marker and makes the message visible. This must
/// agree with `block_text` in df-web, the rendering of the blocks: `blocks_text(..).trim()` is
/// empty exactly when this returns true (D10). The writer uses it to record the revision from
/// which a page shows the message in `created_revision`.
pub fn content_is_blank(blocks: &[ContentBlock]) -> bool {
    blocks.iter().all(|block| match &block.kind {
        Some(content_block::Kind::Text(text)) => text.text.trim().is_empty(),
        Some(content_block::Kind::Resource(resource)) => match &resource.contents {
            Some(embedded_resource::Contents::Text(text)) => text.trim().is_empty(),
            _ => false,
        },
        None => true,
        _ => false,
    })
}

fn chunk_block(event: &Event) -> Option<ContentBlock> {
    chunk_block_ref(event).cloned()
}

fn chunk_block_ref(event: &Event) -> Option<&ContentBlock> {
    match event.kind.as_ref()? {
        event::Kind::AgentMessageChunk(chunk) => chunk.content.as_ref(),
        event::Kind::AgentThoughtChunk(chunk) => chunk.content.as_ref(),
        _ => None,
    }
}

/// Whether the chunk `event` carries a text block; any other block is written at once
/// (design D3).
pub fn is_text_chunk(event: &Event) -> bool {
    chunk_block_ref(event).is_some_and(|block| text_of(block).is_some())
}

/// Whether `event` is a `TurnEnded` that interrupts what is still open: stop reason cancelled
/// or error (design D7).
pub fn interrupts_open_items(event: &Event) -> bool {
    matches!(&event.kind, Some(event::Kind::TurnEnded(ended))
        if matches!(ended.stop_reason(), StopReason::Cancelled | StopReason::Error))
}

/// How the next runtime event treats the open message or thought (design D3, D7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    /// The chunk joins the open item.
    Join,
    /// The open item is complete; the event starts the next item or is appended.
    Close,
    /// A cancelled or failed turn ends: the open item is interrupted.
    Interrupt,
}

/// The chunk-folding decision for the open item `open` (`None`: no message or thought is open)
/// and the next runtime event. A chunk joins an open streaming item of its kind and
/// message; any other chunk closes the open item and starts the next one. An event that is not
/// a chunk closes the open item; a cancelled or failed turn interrupts it. Pure: no database,
/// no clock. The agent session (`BatchApply` and its `Flush`) and the test helper
/// `store_event` (`transcript::testing`, feature `test-util`) both call it, so their copies of
/// the rule cannot drift apart.
pub fn fold_open(open: Option<&BuiltItem>, event: &Event) -> Fold {
    if is_chunk(kind_of(event)) {
        return match open {
            Some(open) if open.state == ItemState::Streaming && open.accepts_chunk(event) => {
                Fold::Join
            }
            _ => Fold::Close,
        };
    }
    if interrupts_open_items(event) {
        Fold::Interrupt
    } else {
        Fold::Close
    }
}

/// A tool call is open until it reports `completed` or `failed`.
fn tool_state(status: ToolCallStatus) -> ItemState {
    match status {
        ToolCallStatus::Completed | ToolCallStatus::Failed => ItemState::Complete,
        _ => ItemState::Streaming,
    }
}

fn apply_update(call: &mut ToolCall, update: &ToolCallUpdate) {
    call.tool_call_id.clone_from(&update.tool_call_id);
    if let Some(title) = &update.title {
        call.title.clone_from(title);
    }
    if update.kind.is_some() {
        call.set_kind(update.kind());
    }
    if update.status.is_some() {
        call.set_status(update.status());
    }
    if let Some(content) = &update.content {
        call.content.clone_from(&content.items);
    }
    if let Some(locations) = &update.locations {
        call.locations.clone_from(&locations.items);
    }
    if let Some(input) = &update.raw_input_json {
        call.raw_input_json.clone_from(input);
    }
    if let Some(output) = &update.raw_output_json {
        call.raw_output_json.clone_from(output);
    }
    if let Some(truncated) = update.truncated {
        call.truncated = truncated;
    }
}

/// The JSON an item is stored as; every NUL in a string becomes U+FFFD, because PostgreSQL
/// rejects `\u0000` in JSONB and a batch that fails to store is replayed forever.
pub fn payload_of(item: &Item) -> Result<Value, serde_json::Error> {
    let mut value = serde_json::to_value(item)?;
    replace_nul(&mut value);
    Ok(value)
}

/// `text` with every NUL replaced (PostgreSQL rejects NUL in TEXT).
pub fn clean_text(text: &str) -> String {
    text.replace('\0', "\u{FFFD}")
}

fn replace_nul(value: &mut Value) {
    match value {
        Value::String(text) if text.contains('\0') => *text = clean_text(text),
        Value::Array(items) => items.iter_mut().for_each(replace_nul),
        Value::Object(map) => {
            if map.keys().any(|key| key.contains('\0')) {
                *map = std::mem::take(map)
                    .into_iter()
                    .map(|(key, value)| (clean_text(&key), value))
                    .collect();
            }
            map.values_mut().for_each(replace_nul);
        }
        _ => {}
    }
}

/// Folds the events of one run, in `seq` order, into its items. This is what the live writer
/// does event by event; the migration test compares it with the SQL fold.
pub fn fold(events: &[(u64, Event)], end: RunEnd) -> Vec<BuiltItem> {
    let mut folder = Folder::default();
    for (seq, event) in events {
        let at = event
            .occurred_at
            .as_ref()
            .and_then(df_proto::time::from_proto)
            .unwrap_or(Timestamp::UNIX_EPOCH);
        folder.apply(*seq, at, event);
    }
    if end == RunEnd::Ended {
        folder.items.iter_mut().for_each(BuiltItem::interrupt);
    }
    folder.items
}

#[derive(Default)]
struct Folder {
    items: Vec<BuiltItem>,
    open: Option<usize>,
    calls: HashMap<(String, String), usize>,
    plans: HashMap<String, usize>,
}

impl Folder {
    fn apply(&mut self, seq: u64, at: Timestamp, event: &Event) {
        if let Some(open) = self.open.and_then(|i| self.items.get_mut(i))
            && open.accepts_chunk(event)
        {
            open.push_chunk(seq, at, event);
            return;
        }
        if interrupts_open_items(event) {
            self.items.iter_mut().for_each(BuiltItem::interrupt);
        }
        if let Some(open) = self.open.take().and_then(|i| self.items.get_mut(i)) {
            open.close();
        }
        match &event.kind {
            Some(event::Kind::ToolCall(call)) => {
                let key = (event.turn_id.clone(), call.tool_call_id.clone());
                if !self.calls.contains_key(&key) {
                    self.push(seq, at, event, Some(key));
                }
            }
            Some(event::Kind::ToolCallUpdate(update)) => {
                let key = (event.turn_id.clone(), update.tool_call_id.clone());
                match self.calls.get(&key).and_then(|&i| self.items.get_mut(i)) {
                    Some(item) => item.merge_update(seq, at, update),
                    None => self.push(seq, at, event, Some(key)),
                }
            }
            Some(event::Kind::Plan(_)) => {
                if let Some(item) = self
                    .plans
                    .get(&event.turn_id)
                    .and_then(|&i| self.items.get_mut(i))
                {
                    item.replace_plan(seq, at, event);
                } else {
                    self.plans.insert(event.turn_id.clone(), self.items.len());
                    self.push(seq, at, event, None);
                }
            }
            Some(event::Kind::AgentMessageChunk(_) | event::Kind::AgentThoughtChunk(_)) => {
                self.open = Some(self.items.len());
                self.push(seq, at, event, None);
            }
            _ => self.push(seq, at, event, None),
        }
    }

    fn push(&mut self, seq: u64, at: Timestamp, event: &Event, call: Option<(String, String)>) {
        let Some(built) = BuiltItem::from_event(seq, at, event) else {
            return;
        };
        if let Some(key) = call {
            self.calls.insert(key, self.items.len());
        }
        self.items.push(built);
    }
}

#[cfg(test)]
mod tests;
