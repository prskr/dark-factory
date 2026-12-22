//! What one agent stream holds between two writes: the open agent message or thought (design
//! D3), the sequence numbers it has taken and stored (D4) and the live text it has not
//! published yet (D6).

use std::time::Duration;

use df_db::transcript::Draft;
use df_db::transcript::items::{BuiltItem, Fold, ItemState, fold_open};
use df_proto::transcript::v1::Event;
use tokio::time::Instant;

/// The stored draft contains each chunk within this time; new text is written at most once per
/// this interval.
pub(super) const DRAFT_INTERVAL: Duration = Duration::from_secs(1);
/// Live text is published at most once per item per this interval.
pub(super) const DELTA_INTERVAL: Duration = Duration::from_millis(150);

/// How a message that is not a chunk treats the open draft before it is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flush {
    /// Write the unwritten text; the item stays open (a message that is not a transcript event).
    Keep,
    /// Another event of the run: the message or thought is complete.
    Close,
    /// A cancelled or failed turn ends: the message or thought is interrupted.
    Interrupt,
}

impl Flush {
    /// The flush the next runtime event needs, given the open draft `open` (`None`: no draft is
    /// open). The decision is the shared [`fold_open`], so the session and the transcript test
    /// helper cannot drift apart; a chunk that joins keeps the draft open.
    pub(super) fn of_event(open: Option<&BuiltItem>, event: &Event) -> Self {
        match fold_open(open, event) {
            Fold::Join => Self::Keep,
            Fold::Close => Self::Close,
            Fold::Interrupt => Self::Interrupt,
        }
    }
}

/// The state of one stream's persistence.
#[derive(Debug, Default)]
pub(super) struct StreamState {
    /// Highest sequence number taken from this stream, stored or held in the draft. Duplicates
    /// and gaps are judged against it.
    pub received: u64,
    /// The `runs.last_persisted_seq` this session expects: what it stored last. Another value
    /// in the database means another session has written for the run.
    pub stored: u64,
    pub draft: Option<OpenDraft>,
}

impl StreamState {
    pub(super) fn new(stored: u64, draft: Option<Draft>) -> Self {
        Self {
            received: stored,
            stored,
            draft: draft.map(OpenDraft::new),
        }
    }

    /// The sequence number up to which everything is stored when `received` messages were
    /// taken: the one before the oldest chunk the draft row does not contain, else `received`.
    pub(super) fn persisted_seq(&self, received: u64) -> u64 {
        self.draft
            .as_ref()
            .and_then(|open| open.unwritten)
            .map_or(received, |(seq, _)| seq.saturating_sub(1))
    }
}

/// Text of the open item that follows its first `offset` bytes.
#[derive(Debug)]
pub(super) struct LiveText {
    pub item: i64,
    pub offset: usize,
    pub text: String,
}

/// The open agent message or thought of a stream.
#[derive(Debug)]
pub(super) struct OpenDraft {
    pub draft: Draft,
    /// Sequence number and arrival of the oldest chunk the stored row does not contain.
    pub unwritten: Option<(u64, Instant)>,
    /// How many chunks the stored row does not contain.
    held: u64,
    /// Text not published as a delta yet: its offset in the item text and the text.
    pub pending: Option<(usize, String)>,
    pub pending_since: Option<Instant>,
}

impl OpenDraft {
    pub(super) fn new(draft: Draft) -> Self {
        Self {
            draft,
            unwritten: None,
            held: 0,
            pending: None,
            pending_since: None,
        }
    }

    /// Notes a chunk (`seq`) that the stored row does not contain, with the text it added.
    pub(super) fn held(&mut self, seq: u64, added: Option<(usize, String)>) {
        let now = Instant::now();
        self.unwritten.get_or_insert((seq, now));
        self.held += 1;
        let Some((offset, text)) = added else { return };
        if let Some((_, pending)) = &mut self.pending {
            pending.push_str(&text);
        } else {
            self.pending = Some((offset, text));
            self.pending_since = Some(now);
        }
    }

    /// Takes the live text that was not published yet. Publish it before the draft write that
    /// contains it (design D6), so viewers see every byte by offset.
    pub(super) fn take_live(&mut self) -> Option<LiveText> {
        self.pending_since = None;
        let (offset, text) = self.pending.take()?;
        Some(LiveText {
            item: self.draft.id?,
            offset,
            text,
        })
    }

    /// The row now contains everything that was held; its live text was taken before.
    pub(super) fn written(&mut self) {
        self.unwritten = None;
        self.held = 0;
    }

    /// How many chunks the stored row does not contain.
    pub(super) const fn held_chunks(&self) -> u64 {
        self.held
    }

    /// When the stored row has to be rewritten at the latest.
    pub(super) fn write_deadline(&self) -> Option<Instant> {
        self.unwritten.map(|(_, at)| at + DRAFT_INTERVAL)
    }

    /// When the held live text has to be published at the latest.
    pub(super) fn delta_deadline(&self) -> Option<Instant> {
        self.pending_since.map(|at| at + DELTA_INTERVAL)
    }

    pub(super) fn is_open(&self) -> bool {
        self.draft.built.state == ItemState::Streaming
    }
}
