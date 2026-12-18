//! The continuation summary: user and agent text and one line per tool call of the earlier runs
//! of a task, rebuilt on every `Assign` (design D1-D5). Seeds a session that cannot be resumed.
//! *ponytail:* built-in strategy, no model-generated summary.

use df_db::transcript::continuation_items;
use df_db::transcript::items::ItemState;
use df_proto::transcript::v1::ToolCallStatus;
use sqlx::PgPool;

use crate::error::ChannelError;
use df_orchestrator::run_context::RunContext;

/// Upper bound of `Continuation.summary`, header included.
pub(crate) const SUMMARY_MAX_BYTES: usize = 64 * 1024;
/// Share of the summary reserved for task title and description.
const SUMMARY_HEADER_MAX_BYTES: usize = 4 * 1024;
const SEPARATOR: &str = "\n\n";

/// A transcript item the fold reads. Which fields are set depends on `kind`: `text` for
/// messages (visible text of a user message), `title` and `status` for tool calls.
#[derive(Debug, Clone)]
pub struct SummaryItem {
    pub kind: ItemKind,
    /// The item stopped unfinished (design D7 of `transcript-items`).
    pub interrupted: bool,
    pub text: String,
    pub title: Option<String>,
    pub status: Option<ToolCallStatus>,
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

/// Folds `items` (oldest first) into entries that fit `budget` bytes (separators included). A
/// tool call is one line with its title and status, two or more consecutive completed calls
/// collapse into a counted line, hidden blocks of user messages are left out, interrupted items
/// are marked. At the budget, tool lines and agent messages are dropped oldest first, user
/// messages only when nothing else is left; the newest entry stays.
pub fn fold_summary(items: &[SummaryItem], budget: usize) -> Vec<String> {
    let entries = items
        .iter()
        .filter_map(|item| match item.kind {
            ItemKind::UserMessage => {
                (!item.text.is_empty()).then(|| Entry::User(item.text.clone()))
            }
            ItemKind::AgentMessage => (!item.text.is_empty()).then(|| Entry::Agent {
                text: item.text.clone(),
                interrupted: item.interrupted,
            }),
            ItemKind::ToolCall => Some(Entry::Tool {
                title: item
                    .title
                    .as_deref()
                    .filter(|title| !title.is_empty())
                    .unwrap_or("tool call")
                    .to_owned(),
                status: item.status.filter(|s| *s != ToolCallStatus::Unspecified),
                interrupted: item.interrupted,
            }),
        })
        .collect();
    fit_entries(collapse_completed(entries), budget)
}

/// Task header (cut to [`SUMMARY_HEADER_MAX_BYTES`]) followed by the folded entries, within
/// [`SUMMARY_MAX_BYTES`].
pub(crate) fn render_summary(header: String, items: &[SummaryItem]) -> String {
    let header = truncate_utf8(header, SUMMARY_HEADER_MAX_BYTES);
    let entries = fold_summary(items, SUMMARY_MAX_BYTES - header.len());
    std::iter::once(header)
        .chain(entries)
        .collect::<Vec<_>>()
        .join(SEPARATOR)
}

/// Builds the summary of a task for the run being assigned from all transcript items of the
/// other runs (design D1).
pub(crate) async fn continuation_summary(
    pool: &PgPool,
    rc: &RunContext,
) -> Result<String, ChannelError> {
    let rows = continuation_items(pool, rc.task.id, rc.run.id).await?;
    let items: Vec<SummaryItem> = rows
        .into_iter()
        .filter_map(|row| {
            Some(SummaryItem {
                kind: ItemKind::parse(&row.kind)?,
                interrupted: row.state == ItemState::Interrupted,
                text: row.text,
                title: row.title,
                status: row
                    .status
                    .as_deref()
                    .and_then(ToolCallStatus::from_str_name),
            })
        })
        .collect();
    let header = format!("# {}\n\n{}", rc.task.title, rc.task.description);
    Ok(render_summary(header, &items))
}

enum Entry {
    User(String),
    Agent {
        text: String,
        interrupted: bool,
    },
    Tool {
        title: String,
        status: Option<ToolCallStatus>,
        interrupted: bool,
    },
    CompletedTools(usize),
}

impl Entry {
    fn render(&self) -> String {
        match self {
            Self::User(text) => format!("User: {text}"),
            Self::Agent {
                text,
                interrupted: true,
            } => format!("Agent: {text} (interrupted)"),
            Self::Agent { text, .. } => format!("Agent: {text}"),
            Self::Tool {
                title,
                interrupted: true,
                ..
            } => format!("Tool: {title} (interrupted)"),
            Self::Tool {
                title,
                status: Some(status),
                ..
            } => format!("Tool: {title} ({})", status_label(*status)),
            Self::Tool {
                title,
                status: None,
                ..
            } => format!("Tool: {title}"),
            Self::CompletedTools(n) => format!("Tool: {n} calls completed"),
        }
    }

    fn is_user(&self) -> bool {
        matches!(self, Self::User(_))
    }

    fn is_completed_tool(&self) -> bool {
        matches!(
            self,
            Self::Tool {
                status: Some(ToolCallStatus::Completed),
                interrupted: false,
                ..
            }
        )
    }
}

/// Replaces each run of two or more adjacent completed tool calls by one counted entry.
fn collapse_completed(entries: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut streak: Vec<Entry> = Vec::new();
    for entry in entries {
        if entry.is_completed_tool() {
            streak.push(entry);
            continue;
        }
        flush_streak(&mut out, &mut streak);
        out.push(entry);
    }
    flush_streak(&mut out, &mut streak);
    out
}

fn flush_streak(out: &mut Vec<Entry>, streak: &mut Vec<Entry>) {
    if streak.len() >= 2 {
        out.push(Entry::CompletedTools(streak.len()));
        streak.clear();
    } else {
        out.append(streak);
    }
}

/// `in progress`, `failed`, ...
fn status_label(status: ToolCallStatus) -> String {
    crate::metrics::label(status.as_str_name(), "TOOL_CALL_STATUS_").replace('_', " ")
}

/// Drops entries until the rest fits `budget` bytes (separators included): tool lines and agent
/// messages oldest first, then user messages oldest first. The newest entry always stays,
/// shortened if it alone exceeds the budget.
fn fit_entries(entries: Vec<Entry>, budget: usize) -> Vec<String> {
    let mut rendered: Vec<Option<String>> = entries.iter().map(|e| Some(e.render())).collect();
    let mut total: usize = rendered
        .iter()
        .flatten()
        .map(|e| e.len() + SEPARATOR.len())
        .sum();
    let newest = rendered.len().saturating_sub(1);
    for drop_users in [false, true] {
        for (i, entry) in entries.iter().enumerate().take(newest) {
            if total <= budget {
                break;
            }
            if entry.is_user() == drop_users
                && let Some(text) = rendered.get_mut(i).and_then(Option::take)
            {
                total -= text.len() + SEPARATOR.len();
            }
        }
    }
    let mut kept: Vec<String> = rendered.into_iter().flatten().collect();
    if total > budget
        && let Some(last) = kept.pop()
    {
        kept.push(truncate_utf8(last, budget.saturating_sub(SEPARATOR.len())));
    }
    kept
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
