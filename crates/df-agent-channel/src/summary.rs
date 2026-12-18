//! The continuation summary that seeds a session that cannot be resumed, built on every `Assign`
//! without a model call. The mechanical strategy folds the user and agent text and one line per
//! tool call of the earlier runs of a task (design D1-D4); the minion strategy sends the stored
//! summary of the factory minion followed by the mechanical entries it does not cover and those of
//! the recent window (design D5, D7). The [`job`] submodule is the outbox handler that updates the
//! stored summary when a run ends (design D6).

use df_core::ContinuationSummary;
use df_db::task_summaries;
use df_db::transcript::items::ItemState;
use df_db::transcript::{
    ContinuationRange, ContinuationRow, RawInput, ToolOutput, continuation_range,
};
use df_proto::transcript::v1::{ToolCallStatus, ToolKind};
use sqlx::PgPool;

use crate::error::ChannelError;
use df_orchestrator::run_context::RunContext;

mod fit;
mod input;
mod job;
mod window;

pub use job::handler;

use fit::Slot;

/// Upper bound of `Continuation.summary`, header included.
pub(crate) const SUMMARY_MAX_BYTES: usize = 64 * 1024;
/// Share of the summary reserved for task title and description.
const SUMMARY_HEADER_MAX_BYTES: usize = 4 * 1024;
const SEPARATOR: &str = "\n\n";

/// A transcript item the fold reads. Which fields are set depends on `kind`: `text` for
/// messages (visible text of a user message), the rest for tool calls.
#[derive(Debug, Clone)]
pub struct SummaryItem {
    pub kind: ItemKind,
    /// The item stopped unfinished (design D7 of `transcript-items`).
    pub interrupted: bool,
    pub text: String,
    pub title: Option<String>,
    pub status: Option<ToolCallStatus>,
    /// The ACP kind of a tool call.
    pub tool_kind: Option<ToolKind>,
    /// The paths the tool call reports.
    pub locations: Vec<String>,
    pub input: Option<RawInput>,
    /// The item is in the recent window (the last 2 turns).
    pub recent: bool,
    /// The final output of a tool call of the recent window.
    pub output: Option<ToolOutput>,
}

/// The transcript item kinds the summary reads; thoughts, notices and activity are left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    UserMessage,
    AgentMessage,
    ToolCall,
}

impl ItemKind {
    fn parse(kind: &str) -> Option<Self> {
        match kind {
            "user_message" => Some(Self::UserMessage),
            "agent_message" => Some(Self::AgentMessage),
            "tool_call" => Some(Self::ToolCall),
            _ => None,
        }
    }
}

/// The entries of `items` (oldest first), hidden blocks of user messages left out, interrupted
/// items marked. A tool call is one line with its title, kind, a short input and status; in the
/// recent window its output follows, the outputs of the window within their limit.
fn slots(items: &[SummaryItem]) -> Vec<Slot> {
    let mut slots: Vec<Slot> = items
        .iter()
        .filter_map(|item| {
            let entry = match item.kind {
                ItemKind::UserMessage => {
                    (!item.text.is_empty()).then(|| Entry::User(item.text.clone()))?
                }
                ItemKind::AgentMessage => (!item.text.is_empty()).then(|| Entry::Agent {
                    text: item.text.clone(),
                    interrupted: item.interrupted,
                })?,
                ItemKind::ToolCall => tool_entry(item),
            };
            Some(Slot {
                entry,
                recent: item.recent,
                output: item
                    .output
                    .as_ref()
                    .filter(|_| item.recent)
                    .and_then(window::output_text),
            })
        })
        .collect();
    window::limit_outputs(&mut slots);
    slots
}

/// Folds `items` into entries that fit `budget` bytes (separators included), dropped in the
/// order of [`fit`].
#[cfg(test)]
pub fn fold_summary(items: &[SummaryItem], budget: usize) -> Vec<String> {
    fit::fit(&slots(items), budget).entries
}

fn tool_entry(item: &SummaryItem) -> Entry {
    let title = item
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .unwrap_or("tool call")
        .to_owned();
    // The title often is the command already (Claude Code); then the input adds nothing.
    let input = input::tool_input(item.tool_kind, &item.locations, item.input.as_ref())
        .filter(|input| !title.contains(input.as_str()))
        .map(|input| input::cut(&input));
    Entry::Tool {
        title,
        kind: item.tool_kind,
        input,
        status: item.status.filter(|s| *s != ToolCallStatus::Unspecified),
        interrupted: item.interrupted,
    }
}

/// Task header (cut to [`SUMMARY_HEADER_MAX_BYTES`]) followed by the folded entries, within
/// [`SUMMARY_MAX_BYTES`], and the number of entries left out.
pub(crate) fn render_summary(
    header: String,
    task_key: &str,
    items: &[SummaryItem],
) -> (String, usize) {
    let header = truncate_utf8(header, SUMMARY_HEADER_MAX_BYTES);
    let (line, entries, dropped) =
        fit::fit_with_line(&slots(items), SUMMARY_MAX_BYTES - header.len(), task_key);
    let text = std::iter::once(header)
        .chain(line)
        .chain(entries)
        .collect::<Vec<_>>()
        .join(SEPARATOR);
    (text, dropped)
}

/// The heading of the stored minion summary in an `Assign` (design D7).
const STORED_HEADING: &str = "## Summary of earlier runs (factory minion)";
const RECENT_HEADING: &str = "## Recent activity";
/// A stored summary over 32 KiB keeps its first [`STORED_HEAD_BYTES`] and last
/// [`STORED_TAIL_BYTES`], so its last sections ("Current work", "Next step") reach the agent.
const STORED_HEAD_BYTES: usize = 8 * 1024;
const STORED_TAIL_BYTES: usize = 24 * 1024;

/// The stored summary as the `Assign` shows it: its `## ` headings one level down, so that they
/// stay below the headings of the summary around it, cut to 32 KiB.
fn stored_section(text: &str) -> String {
    let demoted = text
        .lines()
        .map(|line| {
            line.strip_prefix("## ")
                .map_or_else(|| line.to_owned(), |rest| format!("### {rest}"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    cut_middle(&demoted, STORED_HEAD_BYTES, STORED_TAIL_BYTES)
}

/// The first `head` and the last `tail` bytes of `text`, cut on character boundaries, with a
/// marker that counts the bytes between; `text` itself when it fits both.
fn cut_middle(text: &str, head: usize, tail: usize) -> String {
    if text.len() <= head + tail {
        return text.to_owned();
    }
    let head_end = (0..=head)
        .rev()
        .find(|end| text.is_char_boundary(*end))
        .unwrap_or(0);
    let tail_start = (text.len() - tail..=text.len())
        .find(|start| text.is_char_boundary(*start))
        .unwrap_or(text.len());
    format!(
        "{}\n[… {} bytes cut …]\n{}",
        text.get(..head_end).unwrap_or_default(),
        tail_start - head_end,
        text.get(tail_start..).unwrap_or_default()
    )
}

/// Task header, the dropped-entries line if there is one, the stored summary and under "Recent
/// activity" the folded entries of `items` that fit what is left of [`SUMMARY_MAX_BYTES`], and the
/// number of entries left out (design D7).
pub(crate) fn render_stored(
    header: String,
    task_key: &str,
    stored: &str,
    items: &[SummaryItem],
) -> (String, usize) {
    let header = truncate_utf8(header, SUMMARY_HEADER_MAX_BYTES);
    let section = format!("{STORED_HEADING}\n{}", stored_section(stored));
    // The dropped-entries line and the entries each cost their own separator in the fit.
    let fixed = header.len() + section.len() + RECENT_HEADING.len() + 2 * SEPARATOR.len();
    let (line, entries, dropped) = fit::fit_with_line(
        &slots(items),
        SUMMARY_MAX_BYTES.saturating_sub(fixed),
        task_key,
    );
    let recent = (!entries.is_empty()).then(|| RECENT_HEADING.to_owned());
    let text = std::iter::once(header)
        .chain(line)
        .chain([section])
        .chain(recent)
        .chain(entries)
        .collect::<Vec<_>>()
        .join(SEPARATOR);
    (text, dropped)
}

/// What a continuation summary is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SummarySource {
    /// It carries the stored minion summary.
    Stored,
    /// It is folded from the transcript alone.
    Mechanical,
}

impl SummarySource {
    /// The `source` attribute of `df.continuation.summaries`.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Mechanical => "mechanical",
        }
    }
}

/// A continuation summary and what the metrics need to know about it.
pub(crate) struct Built {
    pub text: String,
    /// Entries left out to fit the size cap.
    pub dropped: usize,
    pub source: SummarySource,
}

/// Builds the summary of a task for the run being assigned from the transcript items of the
/// other runs (design D1). With the strategy `minion` and a stored summary, only the items after
/// it and the recent window are folded (design D7).
pub(crate) async fn continuation_summary(
    pool: &PgPool,
    rc: &RunContext,
    strategy: ContinuationSummary,
) -> Result<Built, ChannelError> {
    let stored = match strategy {
        ContinuationSummary::Minion => task_summaries::get(pool, rc.task.id).await?,
        ContinuationSummary::Mechanical => None,
    };
    let after = stored.as_ref().map_or(0, |stored| stored.covers_through);
    let range = ContinuationRange::after_stored_summary(rc.run.id, after);
    let rows = continuation_range(pool, rc.task.id, range).await?;
    let turns: Vec<_> = rows
        .iter()
        .map(|row| (row.run_id, row.turn_id.as_str()))
        .collect();
    let recent = window::recent_flags(&turns);
    let items: Vec<SummaryItem> = rows
        .into_iter()
        .zip(recent)
        .filter_map(|(row, recent)| summary_item(row, recent))
        .collect();
    let header = format!("# {}\n\n{}", rc.task.title, rc.task.description);
    let key = rc.task.key.to_string();
    let (source, (text, dropped)) = match &stored {
        Some(stored) => (
            SummarySource::Stored,
            render_stored(header, &key, &stored.text, &items),
        ),
        None => (
            SummarySource::Mechanical,
            render_summary(header, &key, &items),
        ),
    };
    Ok(Built {
        text,
        dropped,
        source,
    })
}

/// The item the fold reads for `row`; `None` for a kind the summary does not show.
fn summary_item(row: ContinuationRow, recent: bool) -> Option<SummaryItem> {
    Some(SummaryItem {
        recent,
        output: row.output,
        kind: ItemKind::parse(&row.kind)?,
        interrupted: row.state == ItemState::Interrupted,
        text: row.text,
        title: row.title,
        status: row
            .status
            .as_deref()
            .and_then(ToolCallStatus::from_str_name),
        tool_kind: row.tool_kind.as_deref().and_then(ToolKind::from_str_name),
        locations: row.locations,
        input: row.input,
    })
}

#[derive(Debug, Clone)]
enum Entry {
    User(String),
    Agent {
        text: String,
        interrupted: bool,
    },
    Tool {
        title: String,
        kind: Option<ToolKind>,
        /// The short input, already cut.
        input: Option<String>,
        status: Option<ToolCallStatus>,
        interrupted: bool,
    },
}

impl Entry {
    /// `Tool: execute Run tests `cargo test` (failed)`: kind, title, input, then status and the
    /// interrupted marker in one bracket.
    fn render(&self) -> String {
        match self {
            Self::User(text) => format!("User: {text}"),
            Self::Agent {
                text,
                interrupted: true,
            } => format!("Agent (interrupted): {text}"),
            Self::Agent { text, .. } => format!("Agent: {text}"),
            Self::Tool {
                title,
                kind,
                input,
                status,
                interrupted,
            } => {
                let mut line = String::from("Tool:");
                if let Some(label) = kind.and_then(kind_label) {
                    line = format!("{line} {label}");
                }
                line = format!("{line} {title}");
                match (kind, input) {
                    (Some(ToolKind::Execute), Some(input)) => {
                        line = format!("{line} `{input}`");
                    }
                    (_, Some(input)) => line = format!("{line} {input}"),
                    _ => {}
                }
                let marks: Vec<String> = status
                    .map(status_label)
                    .into_iter()
                    .chain(interrupted.then(|| "interrupted".to_owned()))
                    .collect();
                if marks.is_empty() {
                    line
                } else {
                    format!("{line} ({})", marks.join(", "))
                }
            }
        }
    }

    fn is_user(&self) -> bool {
        matches!(self, Self::User(_))
    }
}

/// The kind of a tool call as shown in its line; `other` and unspecified add nothing.
fn kind_label(kind: ToolKind) -> Option<String> {
    match kind {
        ToolKind::Unspecified | ToolKind::Other => None,
        kind => Some(crate::metrics::label(kind.as_str_name(), "TOOL_KIND_").replace('_', " ")),
    }
}

/// `in progress`, `failed`, ...
fn status_label(status: ToolCallStatus) -> String {
    crate::metrics::label(status.as_str_name(), "TOOL_CALL_STATUS_").replace('_', " ")
}

fn truncate_utf8(mut s: String, max_bytes: usize) -> String {
    if s.len() > max_bytes {
        let mut end = max_bytes;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

#[cfg(test)]
mod tests;
