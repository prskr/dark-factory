//! Folding of `transcript.v1` events into view items and their rendering (design D3).
//!
//! [`Folder`] is fed the stored events in id order and reports which items were added or changed;
//! [`render_item`] is a pure function of an item. Everything in a transcript is untrusted: text is
//! escaped, Markdown is rendered without raw HTML.

use std::collections::HashMap;

use df_db::task_views::StoredEvent;
use df_proto::transcript::v1::{
    ArtifactWritten, ContentBlock, FactoryActivity, ForgeActivity, NoticeLevel, Plan,
    PlanEntryStatus, PushVerdict, ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate,
    ToolKind, UserMessage, WebhookReceived, content_block, event, tool_call_content,
};
use jiff::Timestamp;
use maud::{Markup, html};

use crate::components::transcript::ToolStatus;
use crate::components::{Icon, PersonaLabel, transcript as c};
use crate::htmx::Region;
use crate::markdown;

mod tool;
pub(crate) mod webhook;

/// A rendered element of the transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// DOM id; stable for the lifetime of the item so it can be morphed in place.
    pub dom_id: String,
    turn_id: String,
    pub kind: ItemKind,
    /// Who wrote the item (board member or the persona), empty for items without an author.
    pub author: String,
    /// The persona that wrote the item; `None` for items of a board member or of the control plane.
    pub persona: Option<PersonaLabel>,
    /// When the event that created the item was recorded.
    pub at: Timestamp,
    /// DOM id of the tool call group the item belongs to (design D3). A group is a streak of
    /// consecutive items: its tool calls and the thoughts and notices after the first of them.
    pub group: Option<String>,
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
        complete: bool,
    },
    Thought {
        text: String,
        /// The turn ended: the text is rendered as Markdown.
        complete: bool,
    },
    Tool(ToolItem),
    Plan(Vec<PlanItem>),
    Notice {
        level: String,
        code: String,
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
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanItem {
    pub content: String,
    pub status: String,
}

/// What an event did to the folded transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// Index into [`Folder::items`].
    pub index: usize,
    /// `true` if the item was added, `false` if an existing one changed.
    pub added: bool,
}

/// Folds events into items.
#[derive(Debug, Default)]
pub struct Folder {
    items: Vec<Item>,
    /// Agent messages and thoughts by their DOM id.
    streams: HashMap<String, usize>,
    /// Tool calls by turn and call id.
    tools: HashMap<(String, String), usize>,
    /// The plan of a turn.
    plans: HashMap<String, usize>,
    /// Id of the last event folded.
    last_id: i64,
    /// The persona, the author of agent items.
    agent: PersonaLabel,
    /// Run of the last event folded, 0 before the first.
    run: i64,
    /// A run that started and has no item yet: its divider goes in front of the next item.
    run_start: Option<(i64, Timestamp)>,
    /// Time of the event being folded.
    now: Timestamp,
    /// Changes of dividers pushed while folding the current event.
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

    /// Id of the last event folded, 0 if none.
    pub fn last_id(&self) -> i64 {
        self.last_id
    }

    /// Folds one event. Returns the touched items in order.
    pub fn apply(&mut self, stored: &StoredEvent) -> Vec<Change> {
        self.last_id = self.last_id.max(stored.id);
        self.now = stored.occurred_at;
        if stored.run_number != self.run {
            self.run = stored.run_number;
            self.run_start = Some((stored.run_number, stored.run_started_at));
        }
        let changes = self.apply_event(stored);
        // Dividers pushed on the way come first.
        let mut all = std::mem::take(&mut self.carry);
        all.extend(changes);
        all
    }

    fn apply_event(&mut self, stored: &StoredEvent) -> Vec<Change> {
        let Some(event) = &stored.event else {
            return vec![self.push(
                format!("ev-{}", stored.id),
                String::new(),
                ItemKind::Unreadable,
            )];
        };
        let turn = event.turn_id.clone();
        let Some(kind) = &event.kind else {
            return Vec::new();
        };
        let id = stored.id;
        match kind {
            event::Kind::TurnStarted(_) => Vec::new(),
            event::Kind::UserMessage(m) => self.apply_user_message(id, turn, m),
            event::Kind::AgentMessageChunk(c) => {
                let text = c.content.as_ref().map_or_default(block_text);
                // Message ids restart with every run.
                let dom_id = format!("msg-r{}-{}", self.run, dom_safe(&c.message_id));
                vec![self.append_stream(dom_id, turn, &text, false)]
            }
            event::Kind::AgentThoughtChunk(c) => {
                let text = c.content.as_ref().map_or_default(block_text);
                let dom_id = format!("thought-r{}-{}", self.run, dom_safe(&c.message_id));
                vec![self.append_stream(dom_id, turn, &text, true)]
            }
            event::Kind::ToolCall(t) => vec![self.apply_tool_call(id, &turn, t)],
            event::Kind::ToolCallUpdate(u) => vec![self.apply_tool_call_update(id, &turn, u)],
            event::Kind::Plan(p) => self.apply_plan(id, turn, p),
            event::Kind::TurnEnded(ended) => {
                let mut changes = self.complete_agent_messages(&turn);
                if !ended.interrupted_by.is_empty() {
                    let kind = ItemKind::Interrupted {
                        by: ended.interrupted_by.clone(),
                    };
                    changes.push(self.push(format!("ev-{id}"), turn, kind));
                }
                changes
            }
            event::Kind::ForgeActivity(activity) => forge_item(activity)
                .map(|item| self.push(format!("ev-{id}"), turn, ItemKind::Forge(item)))
                .into_iter()
                .collect(),
            event::Kind::FactoryActivity(activity) => factory_item(activity, self.run)
                .map(|item| self.push(format!("ev-{id}"), turn, item))
                .into_iter()
                .collect(),
            event::Kind::Notice(n) => vec![self.push(
                format!("ev-{id}"),
                turn,
                ItemKind::Notice {
                    level: notice_level(n.level),
                    code: n.code.clone(),
                    message: n.message.clone(),
                },
            )],
        }
    }

    /// A user message; one without visible parts adds nothing.
    fn apply_user_message(&mut self, id: i64, turn: String, m: &UserMessage) -> Vec<Change> {
        let author = m.author.as_ref().map_or_else(String::new, author_name);
        let parts = block_parts(&m.content, self.show_hidden);
        if parts.is_empty() {
            return Vec::new();
        }
        vec![self.push(
            format!("ev-{id}"),
            turn,
            ItemKind::User {
                prompt_id: m.prompt_id.clone(),
                author,
                parts,
            },
        )]
    }

    /// A tool call announcement: sets all fields of the tool item.
    fn apply_tool_call(&mut self, id: i64, turn: &str, t: &ToolCall) -> Change {
        self.upsert_tool(turn, &t.tool_call_id, id, |item| {
            item.title.clone_from(&t.title);
            item.kind = tool_kind(t.kind);
            item.status = tool_status(t.status);
            item.content = t.content.iter().filter_map(tool_content).collect();
            item.locations = t.locations.iter().map(location).collect();
            item.raw_input.clone_from(&t.raw_input_json);
            item.raw_output.clone_from(&t.raw_output_json);
            item.truncated = t.truncated;
        })
    }

    /// A tool call update: sets the fields it carries.
    fn apply_tool_call_update(&mut self, id: i64, turn: &str, u: &ToolCallUpdate) -> Change {
        self.upsert_tool(turn, &u.tool_call_id, id, |item| {
            if let Some(title) = &u.title {
                item.title.clone_from(title);
            }
            if let Some(kind) = u.kind {
                item.kind = tool_kind(kind);
            }
            if let Some(status) = u.status {
                item.status = tool_status(status);
            }
            if let Some(content) = &u.content {
                item.content = content.items.iter().filter_map(tool_content).collect();
            }
            if let Some(locations) = &u.locations {
                item.locations = locations.items.iter().map(location).collect();
            }
            if let Some(raw) = &u.raw_input_json {
                item.raw_input.clone_from(raw);
            }
            if let Some(raw) = &u.raw_output_json {
                item.raw_output.clone_from(raw);
            }
            if let Some(truncated) = u.truncated {
                item.truncated = truncated;
            }
        })
    }

    /// A plan: one item per turn, replaced by later plans of the turn.
    fn apply_plan(&mut self, id: i64, turn: String, p: &Plan) -> Vec<Change> {
        let entries = p
            .entries
            .iter()
            .map(|e| PlanItem {
                content: e.content.clone(),
                status: PlanEntryStatus::try_from(e.status)
                    .map_or("unspecified", |s| plan_status(s))
                    .to_string(),
            })
            .collect();
        // `plans` only holds indices of pushed items, which are never removed.
        let known = self
            .plans
            .get(&turn)
            .and_then(|&index| Some((index, self.items.get_mut(index)?)));
        if let Some((index, item)) = known {
            item.kind = ItemKind::Plan(entries);
            return vec![Change {
                index,
                added: false,
            }];
        }
        let change = self.push(format!("ev-{id}"), turn.clone(), ItemKind::Plan(entries));
        self.plans.insert(turn, change.index);
        vec![change]
    }

    /// The turn is over: its agent messages and thoughts are complete and get rendered as
    /// Markdown.
    fn complete_agent_messages(&mut self, turn: &str) -> Vec<Change> {
        let mut changes: Vec<Change> = Vec::new();
        for (index, item) in self.items.iter_mut().enumerate() {
            if item.turn_id == turn
                && let ItemKind::Agent { complete, .. } | ItemKind::Thought { complete, .. } =
                    &mut item.kind
                && !*complete
            {
                *complete = true;
                changes.push(Change {
                    index,
                    added: false,
                });
            }
        }
        changes
    }

    fn push(&mut self, dom_id: String, turn_id: String, kind: ItemKind) -> Change {
        if let Some((number, started_at)) = self.run_start.take() {
            self.open_group = None;
            self.items.push(Item {
                dom_id: format!("run-{number}"),
                turn_id: String::new(),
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
            turn_id,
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

    fn append_stream(&mut self, dom_id: String, turn: String, text: &str, thought: bool) -> Change {
        if let Some(&index) = self.streams.get(&dom_id) {
            if let Some(ItemKind::Agent { text: t, .. } | ItemKind::Thought { text: t, .. }) =
                self.items.get_mut(index).map(|item| &mut item.kind)
            {
                t.push_str(text);
            }
            return Change {
                index,
                added: false,
            };
        }
        let kind = if thought {
            ItemKind::Thought {
                text: text.to_string(),
                complete: false,
            }
        } else {
            ItemKind::Agent {
                text: text.to_string(),
                complete: false,
            }
        };
        let change = self.push(dom_id.clone(), turn, kind);
        self.streams.insert(dom_id, change.index);
        change
    }

    fn upsert_tool(
        &mut self,
        turn: &str,
        call_id: &str,
        event_id: i64,
        update: impl FnOnce(&mut ToolItem),
    ) -> Change {
        let key = (turn.to_string(), call_id.to_string());
        if let Some(&index) = self.tools.get(&key)
            && let Some(ItemKind::Tool(item)) = self.items.get_mut(index).map(|i| &mut i.kind)
        {
            update(item);
            return Change {
                index,
                added: false,
            };
        }
        let mut item = ToolItem::default();
        update(&mut item);
        let change = self.push(
            format!("ev-{event_id}"),
            turn.to_string(),
            ItemKind::Tool(item),
        );
        self.tools.insert(key, change.index);
        change
    }
}

/// Restricts an id coming from the runtime to characters that are safe in an HTML id and in the
/// CSS selector htmx targets it with.
fn dom_safe(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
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
        // An event of a kind this build does not know has no row.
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

/// Renders the transcript container with all `items`. `cards` (a time and the markup) are
/// merged in by time (see [`card_goes_before`]).
/// A card inside a tool call group follows the group: it is merged in before the item after it.
pub fn render_transcript(items: &[Item], cards: &[(Timestamp, Markup)]) -> Markup {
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
                        (render_group(chunk))
                    } @else {
                        (render_item(first))
                    }
                }
            }
            @for (_, card) in cards { (card) }
        }
    }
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

/// The head of a group: its calls, how many failed, whether one is in progress.
fn group_head(members: &[Item]) -> c::GroupHead {
    let tools = members.iter().filter_map(|item| match &item.kind {
        ItemKind::Tool(tool) => Some(tool),
        _ => None,
    });
    let mut head = c::GroupHead {
        calls: 0,
        failed: 0,
        running: false,
    };
    for tool in tools {
        head.calls += 1;
        head.failed += usize::from(tool.status.is_failed());
        head.running |= tool.status.is_running();
    }
    head
}

/// A tool call group with all its `members` (design D3).
pub fn render_group(members: &[Item]) -> Markup {
    let Some(first) = members.first() else {
        return Markup::default();
    };
    let Some(id) = &first.group else {
        return Markup::default();
    };
    let items = html! { @for item in members { (render_item(item)) } };
    c::tool_group(id, group_head(members), &items)
}

/// The head of the group whose `members` are given, to replace the one on the page.
pub fn render_group_head(members: &[Item]) -> Markup {
    match members.first().and_then(|first| first.group.as_ref()) {
        Some(id) => c::tool_group_head(id, group_head(members)),
        None => Markup::default(),
    }
}

/// Renders one item. The outer element carries the item's DOM id.
pub fn render_item(item: &Item) -> Markup {
    let id = item.dom_id.as_str();
    match &item.kind {
        ItemKind::User {
            prompt_id,
            author,
            parts,
        } => c::user_message(id, prompt_id, author, item.at, parts),
        ItemKind::Agent { text, complete } => {
            let body = if *complete {
                markdown::render(text)
            } else {
                html! { (text) }
            };
            let author = item.persona.clone().unwrap_or_default();
            c::agent_message(id, &author, item.at, body, *complete)
        }
        ItemKind::RunStart { number, started_at } => c::run_divider(id, *number, *started_at),
        ItemKind::Thought { text, complete } => c::thought(id, text, *complete),
        ItemKind::Tool(tool) => render_tool(id, tool),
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

fn render_tool(id: &str, tool: &ToolItem) -> Markup {
    let blocks = tool::blocks(tool);
    let delegation = delegation_title(tool);
    c::tool_row(&c::ToolRow {
        id,
        title: delegation.as_deref().unwrap_or(&tool.title),
        kind: &tool.kind,
        status: tool.status,
        locations: &tool.locations,
        blocks: &blocks,
        truncated: tool.truncated,
    })
}

/// The title of a `create_task` call that created a task: `Created DF-20 · <title> · <persona>`.
/// `None` for any other call, and for one that has not created a task (yet).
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

fn diff_text(old: Option<&str>, new: &str) -> String {
    let removed = old
        .into_iter()
        .flat_map(str::lines)
        .map(|l| format!("-{l}\n"));
    let added = new.lines().map(|l| format!("+{l}\n"));
    removed.chain(added).collect()
}

#[cfg(test)]
impl Item {
    /// A completed agent message, for tests of the layout around items.
    pub(crate) fn test_agent(id: &str, at: Timestamp) -> Self {
        Self {
            dom_id: id.to_string(),
            turn_id: String::new(),
            kind: ItemKind::Agent {
                text: "x".to_string(),
                complete: true,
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
