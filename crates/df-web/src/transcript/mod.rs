//! Views of stored `transcript.v1` items and their rendering (design D3, D9 of `transcript-items`).
//!
//! [`Folder`] is fed the stored items and reports which view items were added or changed;
//! [`render_item`] is a pure function of an item. Everything in a transcript is untrusted: text is
//! escaped, Markdown is rendered without raw HTML.

use std::collections::HashMap;

use df_db::task_views::TranscriptItem;
use df_db::transcript::items::ItemState;
use df_proto::transcript::v1::{
    ArtifactWritten, ContentBlock, FactoryActivity, ForgeActivity, Item as StoredItem, NoticeLevel,
    Plan, PlanEntryStatus, PushVerdict, ToolCall, ToolCallContent, ToolCallStatus, ToolKind,
    ToolOrigin, WebhookReceived, content_block, item, tool_call_content,
};
use jiff::Timestamp;
use maud::{Markup, html};

use crate::components::transcript::{Markers, ToolStatus};
use crate::components::{Icon, PersonaLabel, transcript as c};
use crate::htmx::Region;
use crate::markdown;

mod diff;
mod tool;
pub(crate) mod webhook;

/// A rendered element of the transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// DOM id: `item-<id>` of the stored item, stable for its lifetime so it can be morphed in
    /// place.
    pub dom_id: String,
    pub kind: ItemKind,
    /// Who wrote the item (board member or the persona), empty for items without an author.
    pub author: String,
    /// The persona that wrote the item; `None` for items of a board member or of the control plane.
    pub persona: Option<PersonaLabel>,
    /// When the item was started.
    pub at: Timestamp,
    /// DOM id of the tool call group the item belongs to (design D3). A group is a streak of
    /// consecutive items: its tool calls and the thoughts and notices after the first of them.
    pub group: Option<String>,
}

/// The number of transcript items in `items`: the run dividers of the view (`ItemKind::RunStart`)
/// are rows between the items, not items of the transcript.
pub fn item_count(items: &[Item]) -> usize {
    items
        .iter()
        .filter(|item| !matches!(item.kind, ItemKind::RunStart { .. }))
        .count()
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    User {
        prompt_id: String,
        author: String,
        /// Text parts as `(text, hidden)`; hidden parts are only present with
        /// `web.showHiddenBlocks`.
        parts: Vec<(String, bool)>,
    },
    Agent {
        text: String,
        /// The item is not streaming any more: the text is rendered as Markdown.
        complete: bool,
        markers: Markers,
    },
    Thought {
        text: String,
        /// The item is not streaming any more: the text is rendered as Markdown.
        complete: bool,
        markers: Markers,
    },
    Tool(ToolItem),
    Plan(Vec<PlanItem>),
    Notice {
        level: String,
        code: String,
        message: String,
    },
    /// The control plane's note that the run ended with items unfinished (`run.ended`).
    RunEnded {
        message: String,
    },
    /// Something the control plane did on the forge (push, pull request).
    Forge(ForgeItem),
    /// An artifact the control plane stored for a `write_artifact` call (ADR-0057).
    ArtifactWritten(ArtifactWritten),
    /// The memory block the run got at its start: the counts, never the text.
    MemoryLoaded {
        pinned: u32,
        indexed: u32,
        left_out: u32,
        /// The run's number, for the link to its Memory section.
        run: i64,
    },
    /// The turn ended because a board member interrupted it.
    Interrupted {
        by: String,
    },
    Unreadable,
    /// The start of a run; precedes the run's first item.
    RunStart {
        number: i64,
        started_at: Timestamp,
    },
}

/// A forge activity row (design D8).
#[derive(Debug, Clone, PartialEq)]
pub enum ForgeItem {
    /// A push to the task branch.
    Pushed {
        branch: String,
        /// Abbreviated; empty if the push created the branch.
        old_sha: String,
        new_sha: String,
        /// `Some(reason code)` for a rejected or failed push (the code may be empty), `None` if accepted.
        failure: Option<String>,
    },
    PullRequest {
        number: u64,
        url: String,
        change: PullRequestChange,
    },
    /// A forge webhook event that woke the task.
    Webhook(WebhookReceived),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullRequestChange {
    OpenedDraft,
    Opened,
    Ready,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolItem {
    pub title: String,
    pub kind: String,
    pub status: ToolStatus,
    pub content: Vec<ToolContent>,
    pub locations: Vec<String>,
    pub raw_input: String,
    pub raw_output: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolContent {
    Text(String),
    Diff {
        path: String,
        old: Option<String>,
        new: String,
        /// The runtime shortened the texts to its size limits.
        truncated: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanItem {
    pub content: String,
    pub status: String,
}

/// What a stored item did to the folded transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// Index into [`Folder::items`].
    pub index: usize,
    /// `true` if the item was added, `false` if an existing one changed.
    pub added: bool,
}

/// What a live text delta did to the item it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delta {
    /// The item shows more text now.
    Applied(Change),
    /// The item shows that text already, is not streaming, or is not known: nothing to do.
    Ignored,
    /// A part of the text was missed: read the item again.
    Missed,
}

/// Folds stored items into view items.
#[derive(Debug, Default)]
pub struct Folder {
    items: Vec<Item>,
    /// View items by the id of the stored item.
    by_id: HashMap<i64, usize>,
    /// Newest revision of the items folded.
    last_revision: i64,
    /// The persona, the author of agent items.
    agent: PersonaLabel,
    /// Run of the last item folded, 0 before the first.
    run: i64,
    /// A run that started and has no item yet: its divider goes in front of the next item.
    run_start: Option<(i64, Timestamp)>,
    /// Time of the item being folded.
    now: Timestamp,
    /// Changes of dividers pushed while folding the current item.
    carry: Vec<Change>,
    /// Keep hidden content blocks in user messages (`web.showHiddenBlocks`).
    show_hidden: bool,
    /// The tool call group that the next item may join: set by a tool call, kept by thoughts and
    /// notices, ended by anything else.
    open_group: Option<String>,
}

impl Folder {
    /// A folder whose agent items are authored by `agent`, as it is now: a renamed persona also
    /// renames its old transcripts (design D7).
    pub fn new(agent: impl Into<PersonaLabel>) -> Self {
        Self {
            agent: agent.into(),
            ..Self::default()
        }
    }

    /// Keeps hidden content blocks of user messages, for debugging prompts.
    #[must_use]
    pub fn with_hidden_blocks(mut self, show_hidden: bool) -> Self {
        self.show_hidden = show_hidden;
        self
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Newest revision of the items folded, 0 if none.
    pub fn last_revision(&self) -> i64 {
        self.last_revision
    }

    /// Folds one stored item, new or changed. Returns the touched items in order.
    pub fn apply(&mut self, stored: &TranscriptItem) -> Vec<Change> {
        self.last_revision = self.last_revision.max(stored.revision);
        if let Some(&index) = self.by_id.get(&stored.id) {
            return self.update(index, stored).into_iter().collect();
        }
        self.now = stored.occurred_at;
        // Runs only grow; an item of an earlier run that shows late (a blank message that got
        // text) starts no divider and does not move the fold back to its run.
        if stored.run_number > self.run {
            self.run = stored.run_number;
            self.run_start = Some((stored.run_number, stored.run_started_at));
        }
        let dom_id = format!("item-{}", stored.id);
        let kind = match &stored.item {
            None => Some(ItemKind::Unreadable),
            Some(item) => self.view_kind(stored.state, item),
        };
        let mut all = Vec::new();
        if let Some(kind) = kind {
            let change = self.push(dom_id, kind);
            self.by_id.insert(stored.id, change.index);
            // Dividers pushed on the way come first.
            all = std::mem::take(&mut self.carry);
            all.push(change);
        }
        all
    }

    /// A changed item: while it streams, the text it shows wins if the stored text is a prefix of
    /// it (a live delta can arrive before the draft write that contains it commits). Once it
    /// ended, the stored text is the truth.
    fn update(&mut self, index: usize, stored: &TranscriptItem) -> Option<Change> {
        let item = stored.item.as_ref()?;
        let mut kind = self.view_kind(stored.state, item)?;
        let current = &mut self.items.get_mut(index)?.kind;
        if let (
            ItemKind::Agent { text: shown, .. } | ItemKind::Thought { text: shown, .. },
            ItemKind::Agent { text, .. } | ItemKind::Thought { text, .. },
        ) = (&*current, &mut kind)
            && stored.state == ItemState::Streaming
            && shown.starts_with(text.as_str())
        {
            text.clone_from(shown);
        }
        if *current == kind {
            return None;
        }
        *current = kind;
        Some(Change {
            index,
            added: false,
        })
    }

    /// Applies the live text `delta` that follows the first `offset` bytes of the text of item
    /// `item_id` (design D6).
    pub fn apply_delta(&mut self, item_id: i64, offset: usize, delta: &str) -> Delta {
        let Some(&index) = self.by_id.get(&item_id) else {
            return Delta::Ignored;
        };
        let Some(
            ItemKind::Agent {
                text,
                complete: false,
                ..
            }
            | ItemKind::Thought {
                text,
                complete: false,
                ..
            },
        ) = self.items.get_mut(index).map(|item| &mut item.kind)
        else {
            return Delta::Ignored;
        };
        match offset.cmp(&text.len()) {
            std::cmp::Ordering::Greater => return Delta::Missed,
            std::cmp::Ordering::Equal => text.push_str(delta),
            std::cmp::Ordering::Less => {
                // A replayed delta: only the part beyond what is shown.
                let overlap = text.len() - offset;
                let Some(rest) = delta.get(overlap..) else {
                    return if delta.len() <= overlap {
                        Delta::Ignored
                    } else {
                        Delta::Missed
                    };
                };
                if rest.is_empty() {
                    return Delta::Ignored;
                }
                text.push_str(rest);
            }
        }
        Delta::Applied(Change {
            index,
            added: false,
        })
    }

    /// The stored ids of the items that still stream text.
    pub fn streaming_item_ids(&self) -> Vec<i64> {
        self.by_id
            .iter()
            .filter(|&(_, &index)| {
                matches!(
                    self.items.get(index).map(|item| &item.kind),
                    Some(
                        ItemKind::Agent {
                            complete: false,
                            ..
                        } | ItemKind::Thought {
                            complete: false,
                            ..
                        }
                    )
                )
            })
            .map(|(&id, _)| id)
            .collect()
    }

    /// The view of a stored item; `None` if it shows nothing (a turn start, a message without a
    /// visible part, an activity this build does not know).
    fn view_kind(&self, state: ItemState, item: &StoredItem) -> Option<ItemKind> {
        let complete = state != ItemState::Streaming;
        let markers = Markers {
            truncated: item.truncated,
            interrupted: state == ItemState::Interrupted,
        };
        Some(match item.kind.as_ref()? {
            item::Kind::UserMessage(m) => {
                let parts = block_parts(&m.content, self.show_hidden);
                if parts.is_empty() {
                    return None;
                }
                ItemKind::User {
                    prompt_id: m.prompt_id.clone(),
                    author: m.author.as_ref().map_or_else(String::new, author_name),
                    parts,
                }
            }
            item::Kind::AgentMessage(m) => {
                // D10: a message whose text is only whitespace has no bubble, neither complete
                // nor while it streams only whitespace; the bubble appears with the next save
                // of the draft that holds text which is not whitespace (about a second; live
                // deltas to a hidden message are not shown, no text is lost). Hidden, it is no
                // item, so it neither ends a tool call group nor receives live deltas.
                if df_db::transcript::content_is_blank(&m.content) {
                    return None;
                }
                ItemKind::Agent {
                    text: blocks_text(&m.content),
                    complete,
                    markers,
                }
            }
            item::Kind::Thought(m) => ItemKind::Thought {
                text: blocks_text(&m.content),
                complete,
                markers,
            },
            item::Kind::ToolCall(t) => ItemKind::Tool(tool_item(t, state)),
            item::Kind::Plan(p) => ItemKind::Plan(plan_items(p)),
            item::Kind::Notice(n) if n.code == df_db::transcript::RUN_ENDED_CODE => {
                ItemKind::RunEnded {
                    message: n.message.clone(),
                }
            }
            item::Kind::Notice(n) => ItemKind::Notice {
                level: notice_level(n.level),
                code: n.code.clone(),
                message: n.message.clone(),
            },
            item::Kind::TurnStarted(_) => return None,
            item::Kind::TurnEnded(ended) => {
                if ended.interrupted_by.is_empty() {
                    return None;
                }
                ItemKind::Interrupted {
                    by: ended.interrupted_by.clone(),
                }
            }
            item::Kind::ForgeActivity(activity) => ItemKind::Forge(forge_item(activity)?),
            item::Kind::FactoryActivity(activity) => factory_item(activity, self.run)?,
        })
    }

    fn push(&mut self, dom_id: String, kind: ItemKind) -> Change {
        if let Some((number, started_at)) = self.run_start.take() {
            self.open_group = None;
            self.items.push(Item {
                dom_id: format!("run-{number}"),
                kind: ItemKind::RunStart { number, started_at },
                author: String::new(),
                persona: None,
                at: started_at,
                group: None,
            });
            self.carry.push(Change {
                index: self.items.len() - 1,
                added: true,
            });
        }
        let (author, persona) = match &kind {
            ItemKind::User { author, .. } => (author.clone(), None),
            ItemKind::Agent { .. } | ItemKind::Thought { .. } | ItemKind::Tool(_) => {
                (self.agent.display_name.clone(), Some(self.agent.clone()))
            }
            _ => (String::new(), None),
        };
        let group = self.group_for(&dom_id, &kind);
        self.items.push(Item {
            dom_id,
            kind,
            author,
            persona,
            at: self.now,
            group,
        });
        Change {
            index: self.items.len() - 1,
            added: true,
        }
    }

    /// The group of a new item (design D3): a tool call opens a group or joins the open one; a
    /// thought or notice joins an open group, so a thought before the first call of a streak
    /// stays outside; anything else ends the group.
    fn group_for(&mut self, dom_id: &str, kind: &ItemKind) -> Option<String> {
        match kind {
            ItemKind::Tool(_) => Some(
                self.open_group
                    .get_or_insert_with(|| format!("grp-{dom_id}"))
                    .clone(),
            ),
            ItemKind::Thought { .. } | ItemKind::Notice { .. } => self.open_group.clone(),
            _ => {
                self.open_group = None;
                None
            }
        }
    }

    /// The tool call group of the item at `index` as a slice of [`Self::items`]: all its members,
    /// in order. Empty if the item is in no group.
    pub fn group_members(&self, index: usize) -> &[Item] {
        group_slice(&self.items, index)
    }

    /// The DOM id of the element that a request card raised at `card_at` goes before, `None` if it
    /// goes at the end. A card inside a tool call group goes after the group (design D3), so
    /// the answer is the element after the group, and for the first item of a group the group.
    pub fn card_anchor(&self, card_at: Timestamp) -> Option<String> {
        let index = self
            .items
            .iter()
            .position(|item| card_goes_before(card_at, item.at))?;
        let item = self.items.get(index)?;
        let Some(group) = &item.group else {
            return Some(item.dom_id.clone());
        };
        let first_of_group = self
            .group_members(index)
            .first()
            .is_some_and(|first| first.dom_id == item.dom_id);
        if first_of_group {
            return Some(group.clone());
        }
        let after = self
            .items
            .get(index..)?
            .iter()
            .find(|i| i.group.as_ref() != Some(group))?;
        Some(after.group.clone().unwrap_or_else(|| after.dom_id.clone()))
    }
}

fn tool_item(t: &ToolCall, state: ItemState) -> ToolItem {
    ToolItem {
        title: tool_title(t),
        kind: tool_kind(t.kind),
        status: if state == ItemState::Interrupted {
            ToolStatus::Interrupted
        } else {
            tool_status(t.status)
        },
        content: t.content.iter().filter_map(tool_content).collect(),
        locations: t.locations.iter().map(location).collect(),
        raw_input: t.raw_input_json.clone(),
        raw_output: t.raw_output_json.clone(),
        truncated: t.truncated,
    }
}

/// The shown title of a tool call: a call of the factory (origin `FACTORY`) reads
/// `factory: <tool>` whatever title the harness sent (spec `task-ui`, "Factory tool call
/// titles alike for every harness"); any other call keeps the harness title. The tool name
/// is parsed from the title, the way `factory-agent` recognizes a factory tool (design D4 of
/// `mistral-vibe-harness`): an optional `mcp__` or `mcp_` prefix, then `factory`, one
/// separator of `__`, `.`, `_` or `/` and the name. A title already of the form
/// `factory: <tool>` (Claude Code's adapter) is kept as it is; a title that does not parse
/// keeps the harness title.
fn tool_title(t: &ToolCall) -> String {
    if t.origin() != ToolOrigin::Factory {
        return t.title.clone();
    }
    factory_tool_name(&t.title).map_or_else(|| t.title.clone(), |name| format!("factory: {name}"))
}

/// The factory tool name a title carries, if any (see [`tool_title`]).
fn factory_tool_name(title: &str) -> Option<&str> {
    if let Some(name) = title.strip_prefix("factory: ") {
        return Some(name).filter(|name| !name.is_empty());
    }
    let rest = title
        .strip_prefix("mcp__")
        .or_else(|| title.strip_prefix("mcp_"))
        .unwrap_or(title);
    let after_server = rest.strip_prefix("factory")?;
    ["__", ".", "_", "/"]
        .into_iter()
        .find_map(|separator| after_server.strip_prefix(separator))
        .filter(|name| !name.is_empty())
}

fn plan_items(p: &Plan) -> Vec<PlanItem> {
    p.entries
        .iter()
        .map(|e| PlanItem {
            content: e.content.clone(),
            status: PlanEntryStatus::try_from(e.status)
                .map_or("unspecified", |s| plan_status(s))
                .to_string(),
        })
        .collect()
}

fn author_name(p: &df_proto::transcript::v1::Principal) -> String {
    use df_proto::transcript::v1::principal::Kind;
    match &p.kind {
        Some(Kind::Human(h)) => h.display_name.clone(),
        Some(Kind::Agent(a)) => a.display_name.clone(),
        Some(Kind::System(s)) => df_core::Principal::system(&s.reason)
            .display_name()
            .to_string(),
        None => String::new(),
    }
}

/// The text of `blocks` as `(text, hidden)`; hidden blocks only with `show_hidden`.
pub(crate) fn block_parts(blocks: &[ContentBlock], show_hidden: bool) -> Vec<(String, bool)> {
    blocks
        .iter()
        .filter(|b| show_hidden || !b.hidden)
        .map(|b| (block_text(b), b.hidden))
        .collect()
}

/// The text of the blocks of an agent message or thought, joined.
fn blocks_text(blocks: &[ContentBlock]) -> String {
    blocks.iter().map(block_text).collect()
}

fn block_text(block: &ContentBlock) -> String {
    match &block.kind {
        Some(content_block::Kind::Text(t)) => t.text.clone(),
        Some(content_block::Kind::Image(i)) => format!("[image {}]", i.mime_type),
        Some(content_block::Kind::ResourceLink(l)) => format!("[{}]({})", l.name, l.uri),
        Some(content_block::Kind::Resource(r)) => match &r.contents {
            Some(df_proto::transcript::v1::embedded_resource::Contents::Text(t)) => t.clone(),
            _ => format!("[resource {}]", r.uri),
        },
        None => String::new(),
    }
}

fn tool_content(c: &ToolCallContent) -> Option<ToolContent> {
    match c.kind.as_ref()? {
        tool_call_content::Kind::Content(block) => Some(ToolContent::Text(block_text(block))),
        tool_call_content::Kind::Diff(d) => Some(ToolContent::Diff {
            path: d.path.clone(),
            old: d.old_text.clone(),
            new: d.new_text.clone(),
            truncated: d.truncated,
        }),
    }
}

fn location(l: &df_proto::transcript::v1::Location) -> String {
    match l.line {
        Some(line) => format!("{}:{line}", l.path),
        None => l.path.clone(),
    }
}

fn tool_kind(kind: i32) -> String {
    ToolKind::try_from(kind).map_or_else(
        |_| "other".into(),
        |k| {
            k.as_str_name()
                .trim_start_matches("TOOL_KIND_")
                .to_lowercase()
        },
    )
}

fn tool_status(status: i32) -> ToolStatus {
    match ToolCallStatus::try_from(status) {
        Ok(ToolCallStatus::Unspecified) => ToolStatus::Unspecified,
        Ok(ToolCallStatus::Pending) => ToolStatus::Pending,
        Ok(ToolCallStatus::InProgress) => ToolStatus::InProgress,
        Ok(ToolCallStatus::Completed) => ToolStatus::Completed,
        Ok(ToolCallStatus::Failed) => ToolStatus::Failed,
        Err(_unknown) => ToolStatus::Unknown,
    }
}

fn plan_status(status: PlanEntryStatus) -> &'static str {
    match status {
        PlanEntryStatus::Pending => "pending",
        PlanEntryStatus::InProgress => "in progress",
        PlanEntryStatus::Completed => "completed",
        PlanEntryStatus::Unspecified => "unspecified",
    }
}

fn forge_item(activity: &ForgeActivity) -> Option<ForgeItem> {
    use df_proto::transcript::v1::forge_activity::Kind;
    Some(match activity.kind.as_ref()? {
        Kind::BranchPushed(p) => {
            let created = p.old_sha.chars().all(|c| c == '0');
            ForgeItem::Pushed {
                branch: p
                    .r#ref
                    .strip_prefix("refs/heads/")
                    .unwrap_or(&p.r#ref)
                    .to_owned(),
                old_sha: if created {
                    String::new()
                } else {
                    short_sha(&p.old_sha)
                },
                new_sha: short_sha(&p.new_sha),
                failure: (p.verdict() != PushVerdict::Accepted).then(|| p.reason.clone()),
            }
        }
        Kind::PullRequestOpened(p) => ForgeItem::PullRequest {
            number: p.number,
            url: p.url.clone(),
            change: if p.draft {
                PullRequestChange::OpenedDraft
            } else {
                PullRequestChange::Opened
            },
        },
        Kind::PullRequestReady(p) => ForgeItem::PullRequest {
            number: p.number,
            url: p.url.clone(),
            change: PullRequestChange::Ready,
        },
        // An item of a kind this build does not know has no row.
        Kind::WebhookReceived(w) => {
            webhook::summary(w)?;
            ForgeItem::Webhook(w.clone())
        }
    })
}

/// The row of a factory activity; `None` for an artifact name that is not valid (it is written
/// into an attribute and a script string).
fn factory_item(activity: &FactoryActivity, run: i64) -> Option<ItemKind> {
    use df_proto::transcript::v1::factory_activity::Kind;
    match activity.kind.as_ref()? {
        Kind::ArtifactWritten(a) => {
            df_core::artifacts::validate_name(&a.name).ok()?;
            Some(ItemKind::ArtifactWritten(a.clone()))
        }
        Kind::MemoryLoaded(loaded) => Some(ItemKind::MemoryLoaded {
            pinned: loaded.pinned,
            indexed: loaded.indexed,
            left_out: loaded.left_out,
            run,
        }),
    }
}

fn short_sha(sha: &str) -> String {
    sha.chars().take(7).collect()
}

fn notice_level(level: i32) -> String {
    NoticeLevel::try_from(level).map_or_else(
        |_| "info".into(),
        |l| {
            l.as_str_name()
                .trim_start_matches("NOTICE_LEVEL_")
                .to_lowercase()
        },
    )
}

/// Whether a request card raised at `card_at` goes before an item recorded at `item_at`; at the
/// same time the card goes first. Page and stream place cards with this one rule.
pub(crate) fn card_goes_before(card_at: Timestamp, item_at: Timestamp) -> bool {
    card_at <= item_at
}

/// What [`render_item`] puts into the panel of a tool call row (design D4 of
/// `lazy-tool-call-content`).
#[derive(Debug, Clone, Copy)]
pub enum Panel<'a> {
    /// The button that loads the content from `path`, the path of the task or chat: pages, new
    /// rows and whole transcripts render this (design D2, D3).
    Load(&'a str),
    /// The content itself: only a changed row asks for it, in its live update (design D3).
    Content,
}

/// Renders the transcript container with all `items`. `cards` (a time and the markup) are
/// merged in by time (see [`card_goes_before`]).
/// A card inside a tool call group follows the group: it is merged in before the item after it.
/// Tool calls render with the button that loads their content from `item_path` (design D2).
pub fn render_transcript(items: &[Item], cards: &[(Timestamp, Markup)], item_path: &str) -> Markup {
    let mut cards = cards.iter().peekable();
    html! {
        // A log live region: the live update appends items, and screen readers announce them
        // after the current output, without moving focus.
        div id=(Region::Transcript.id()) role="log" aria-live="polite" class="flex min-w-0 flex-col gap-3" {
            (crate::requests::updates_sink())
            @for chunk in chunks(items) {
                @if let Some(first) = chunk.first() {
                    @while let Some((_, card)) = cards.next_if(|(at, _)| card_goes_before(*at, first.at)) { (card) }
                    @if first.group.is_some() {
                        (render_group(chunk, item_path))
                    } @else {
                        (render_item(first, Panel::Load(item_path)))
                    }
                }
            }
            @for (_, card) in cards { (card) }
        }
    }
}

/// Renders the transcript of a task or chat page: [`render_transcript`] inside a
/// `transcript.render` span with the number of items, the size of the HTML in bytes and the
/// totals of the render phases ([`crate::render_timing`]), so a trace shows where the time of
/// the render went. Live updates and previews call [`render_transcript`] directly and get no
/// span and no totals. `item_path` is the path of the task or chat, for the load button of a
/// tool call row.
pub fn render_transcript_page(
    items: &[Item],
    cards: &[(Timestamp, Markup)],
    item_path: &str,
) -> Markup {
    let span = tracing::info_span!(
        "transcript.render",
        transcript.items = item_count(items),
        transcript.html_bytes = tracing::field::Empty,
        markdown.calls = tracing::field::Empty,
        markdown.secs = tracing::field::Empty,
        highlight.calls = tracing::field::Empty,
        highlight.secs = tracing::field::Empty,
        diff_line.calls = tracing::field::Empty,
        diff_line.secs = tracing::field::Empty,
        diff_word.calls = tracing::field::Empty,
        diff_word.secs = tracing::field::Empty,
    );
    let _entered = span.enter();
    let scope = crate::render_timing::enter();
    let markup = render_transcript(items, cards, item_path);
    let totals = scope.finish();
    span.record("transcript.html_bytes", markup.0.len() as u64);
    span.record("markdown.calls", totals.markdown_calls);
    span.record("markdown.secs", totals.markdown_time.as_secs_f64());
    span.record("highlight.calls", totals.highlight_calls);
    span.record("highlight.secs", totals.highlight_time.as_secs_f64());
    span.record("diff_line.calls", totals.diff_line_calls);
    span.record("diff_line.secs", totals.diff_line_time.as_secs_f64());
    span.record("diff_word.calls", totals.diff_word_calls);
    span.record("diff_word.secs", totals.diff_word_time.as_secs_f64());
    markup
}

/// The items split into the top-level elements of the transcript: a tool call group as one
/// chunk, every other item alone.
fn chunks(items: &[Item]) -> Vec<&[Item]> {
    let mut chunks = Vec::new();
    let mut rest = items;
    while let Some(first) = rest.first() {
        let len = match &first.group {
            Some(group) => rest
                .iter()
                .take_while(|item| item.group.as_ref() == Some(group))
                .count(),
            None => 1,
        };
        let (chunk, tail) = rest.split_at(len);
        chunks.push(chunk);
        rest = tail;
    }
    chunks
}

/// The members of the group at `index`, empty for an item outside a group.
fn group_slice(items: &[Item], index: usize) -> &[Item] {
    let Some(group) = items.get(index).and_then(|item| item.group.as_ref()) else {
        return &[];
    };
    let before = items.get(..index).unwrap_or_default();
    let start = before
        .iter()
        .rposition(|item| item.group.as_ref() != Some(group))
        .map_or(0, |last_other| last_other + 1);
    let rest = items.get(start..).unwrap_or_default();
    let len = rest
        .iter()
        .take_while(|item| item.group.as_ref() == Some(group))
        .count();
    rest.get(..len).unwrap_or_default()
}

/// The head of a group: its calls, how many failed or were interrupted, whether one is in
/// progress.
fn group_head(members: &[Item]) -> c::GroupHead {
    let tools = members.iter().filter_map(|item| match &item.kind {
        ItemKind::Tool(tool) => Some(tool),
        _ => None,
    });
    let mut head = c::GroupHead {
        calls: 0,
        failed: 0,
        interrupted: 0,
        running: false,
    };
    for tool in tools {
        head.calls += 1;
        head.failed += usize::from(tool.status.is_failed());
        head.interrupted += usize::from(tool.status.is_interrupted());
        head.running |= tool.status.is_running();
    }
    head
}

/// A tool call group with all its `members` (design D3). The calls render with the button that
/// loads their content from `item_path` (design D2).
pub fn render_group(members: &[Item], item_path: &str) -> Markup {
    let Some(first) = members.first() else {
        return Markup::default();
    };
    let Some(id) = &first.group else {
        return Markup::default();
    };
    let items = html! { @for item in members { (render_item(item, Panel::Load(item_path))) } };
    c::tool_group(id, group_head(members), &items)
}

/// The head of the group whose `members` are given, to replace the one on the page.
pub fn render_group_head(members: &[Item]) -> Markup {
    match members.first().and_then(|first| first.group.as_ref()) {
        Some(id) => c::tool_group_head(id, group_head(members)),
        None => Markup::default(),
    }
}

/// Renders one item. The outer element carries the item's DOM id. `panel` says what a tool
/// call row puts into its panel: the button that loads the content, or the content itself
/// (design D4); every other item ignores it.
pub fn render_item(item: &Item, panel: Panel<'_>) -> Markup {
    let id = item.dom_id.as_str();
    match &item.kind {
        ItemKind::User {
            prompt_id,
            author,
            parts,
        } => c::user_message(id, prompt_id, author, item.at, parts),
        ItemKind::Agent {
            text,
            complete,
            markers,
        } => {
            let body = if *complete {
                markdown::render(text)
            } else {
                html! { (text) }
            };
            let author = item.persona.clone().unwrap_or_default();
            c::agent_message(id, &author, item.at, body, *complete, *markers)
        }
        ItemKind::RunStart { number, started_at } => c::run_divider(id, *number, *started_at),
        ItemKind::Thought {
            text,
            complete,
            markers,
        } => c::thought(id, text, *complete, *markers),
        ItemKind::Tool(tool) => render_tool(id, tool, panel),
        ItemKind::Plan(entries) => {
            let entries: Vec<(String, String)> = entries
                .iter()
                .map(|e| (e.status.clone(), e.content.clone()))
                .collect();
            c::plan(id, &entries)
        }
        ItemKind::Notice {
            level,
            code,
            message,
        } => c::notice(id, level, code, message),
        ItemKind::RunEnded { message } => c::system_row(id, Icon::Stop, true, message, None, ""),
        ItemKind::Forge(forge) => render_forge(id, forge),
        ItemKind::ArtifactWritten(written) => crate::artifacts::artifact_row(id, written),
        ItemKind::MemoryLoaded {
            pinned,
            indexed,
            left_out,
            run,
        } => c::memory_loaded_row(id, *pinned, *indexed, *left_out, *run),
        ItemKind::Interrupted { by } => {
            c::system_row(id, Icon::Stop, false, "Interrupted by ", None, by)
        }
        ItemKind::Unreadable => c::unreadable(id),
    }
}

fn render_forge(id: &str, forge: &ForgeItem) -> Markup {
    match forge {
        ForgeItem::Pushed {
            branch,
            old_sha,
            new_sha,
            failure,
        } => {
            let (text, danger) = match failure {
                Some(reason) => (format!("Push to {branch} rejected {reason}"), true),
                None if old_sha.is_empty() => (format!("Pushed {branch} {new_sha}"), false),
                None => (format!("Pushed {branch} {old_sha}..{new_sha}"), false),
            };
            c::system_row(id, Icon::GitCommit, danger, &text, None, "")
        }
        ForgeItem::PullRequest {
            number,
            url,
            change,
        } => {
            let (glyph, lead, tail) = match change {
                PullRequestChange::OpenedDraft => (Icon::PullRequestDraft, "Opened draft PR ", ""),
                PullRequestChange::Opened => (Icon::PullRequest, "Opened PR ", ""),
                PullRequestChange::Ready => (Icon::PullRequest, "PR ", " ready for review"),
            };
            c::system_row(
                id,
                glyph,
                false,
                lead,
                Some((&format!("#{number}"), url)),
                tail,
            )
        }
        ForgeItem::Webhook(event) => match webhook::summary(event) {
            Some(s) => c::webhook_row(
                id,
                &s.lead,
                s.link
                    .as_ref()
                    .map(|(label, url)| (label.as_str(), url.as_str())),
                &s.tail,
            ),
            None => c::unreadable(id),
        },
    }
}

fn render_tool(id: &str, tool: &ToolItem, panel: Panel<'_>) -> Markup {
    let delegation = delegation_title(tool);
    let title = delegation.as_deref().unwrap_or(&tool.title);
    match panel {
        Panel::Load(path) => c::tool_row(&c::ToolRow {
            id,
            title,
            kind: &tool.kind,
            status: tool.status,
            panel: c::ToolPanel::Load { path },
        }),
        Panel::Content => {
            let blocks = tool::blocks(tool);
            c::tool_row(&c::ToolRow {
                id,
                title,
                kind: &tool.kind,
                status: tool.status,
                panel: c::ToolPanel::Content {
                    locations: &tool.locations,
                    blocks: &blocks,
                    truncated: tool.truncated,
                },
            })
        }
    }
}

/// The content of the stored tool call `stored`, as the load endpoint serves it (design D1 of
/// `lazy-tool-call-content`): the locations, the blocks and the note "Truncated", from the same
/// functions that fill a changed row. `None` if the item is not a tool call.
pub fn tool_call_content(stored: &TranscriptItem) -> Option<Markup> {
    let item = stored.item.as_ref()?;
    let item::Kind::ToolCall(call) = item.kind.as_ref()? else {
        return None;
    };
    let tool = tool_item(call, stored.state);
    let blocks = tool::blocks(&tool);
    Some(c::tool_content(&tool.locations, &blocks, tool.truncated))
}

/// The title of a `create_task` call that created a task: `Created DF-20 · <title> · <persona>`.
/// `None` for any other call, and for one that has not created a task (yet).
///
/// The read queries of df-db (`task_views::transcript_items_after_id`) keep the content of the
/// calls this rule names, so a page can render this title; the title rule there
/// (`LIKE '%create_task'`) and the `ends_with` here must agree.
fn delegation_title(tool: &ToolItem) -> Option<String> {
    if !tool.title.ends_with("create_task") {
        return None;
    }
    let input: serde_json::Value = serde_json::from_str(&tool.raw_input).ok()?;
    let (title, persona) = (
        input.get("title")?.as_str()?,
        input.get("persona")?.as_str()?,
    );
    // "Created DF-20 with status queued. ...": the result names the key.
    let key = tool
        .content
        .iter()
        .filter_map(|content| match content {
            ToolContent::Text(text) => Some(text.as_str()),
            ToolContent::Diff { .. } => None,
        })
        .chain(std::iter::once(tool.raw_output.as_str()))
        .find_map(|text| {
            let (_, after) = text.split_once("Created ")?;
            let key = after
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .next()?;
            key.parse::<df_core::TaskKey>().ok()
        })?;
    Some(format!("Created {key} · {title} · {persona}"))
}

#[cfg(test)]
impl Item {
    /// A completed agent message, for tests of the layout around items.
    pub(crate) fn test_agent(id: &str, at: Timestamp) -> Self {
        Self {
            dom_id: id.to_string(),
            kind: ItemKind::Agent {
                text: "x".to_string(),
                complete: true,
                markers: Markers::default(),
            },
            author: String::new(),
            persona: None,
            at,
            group: None,
        }
    }
}

#[cfg(test)]
mod tests;
