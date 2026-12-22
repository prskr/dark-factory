//! The `conversation.md` of an export (change `task-retention`, design D11, spec "Readable
//! conversation"): the user message items (visible text) and agent message items of the task in
//! order, grouped by run, each with author and time; interrupted items are marked
//! "(interrupted)". Thoughts, hidden user content (wake-up messages, instructions), tool calls
//! and other items are left out; they stay in `transcript.jsonl`.

use df_db::task_export::ExportItem;
use df_db::transcript::items::ItemState;
use df_proto::transcript::v1::{Item, content_block, item, principal};
use jiff::Timestamp;
use std::fmt::Write as _;

/// Renders the conversation of the message items `items` (in id order) as Markdown. `persona`
/// names the author of the agent messages (their payload carries no author). Items that are not
/// user or agent messages, user messages without visible text (a hidden wake-up message) and
/// payloads that do not decode are left out; `transcript.jsonl` holds every item unchanged.
#[cfg(test)]
pub(crate) fn render(items: &[ExportItem], persona: &str) -> String {
    let mut out = String::new();
    Renderer::new(persona).push(items, &mut out);
    out
}

/// The incremental renderer of `conversation.md`: the producer feeds it one page of message
/// items at a time, so the memory use stays bounded by the page (design D11, "Streaming").
pub(crate) struct Renderer<'a> {
    persona: &'a str,
    run: Option<i64>,
    started: bool,
}

impl<'a> Renderer<'a> {
    pub(crate) fn new(persona: &'a str) -> Self {
        Self {
            persona,
            run: None,
            started: false,
        }
    }

    /// Appends the markdown of the next page `items` (in id order) to `out`.
    pub(crate) fn push(&mut self, items: &[ExportItem], out: &mut String) {
        if !self.started {
            self.started = true;
            out.push_str("# Conversation\n");
        }
        for item in items {
            let Some(entry) = Entry::of(item, self.persona) else {
                continue;
            };
            if self.run != Some(item.run_number) {
                self.run = Some(item.run_number);
                let _written = write!(out, "\n## Run {}\n", item.run_number);
            }
            out.push('\n');
            out.push_str("**");
            out.push_str(&entry.author);
            out.push_str("** · ");
            out.push_str(&entry.time.to_string());
            if entry.interrupted {
                out.push_str(" (interrupted)");
            }
            out.push_str("\n\n");
            out.push_str(&entry.text);
            out.push('\n');
        }
    }
}

/// One renderable message: author, time, visible text and the interrupted mark.
struct Entry {
    author: String,
    time: Timestamp,
    text: String,
    interrupted: bool,
}

impl Entry {
    /// The entry of a user or agent message item; `None` for every other kind, a user message
    /// without visible text and a payload that does not decode.
    fn of(item: &ExportItem, persona: &str) -> Option<Self> {
        let interrupted = ItemState::from_column(&item.state).ok() == Some(ItemState::Interrupted);
        let decoded: Item = serde_json::from_value(item.payload.clone()).ok()?;
        match decoded.kind? {
            item::Kind::UserMessage(message) => {
                // The visible text, as the history search reads it: hidden blocks (wake-up
                // messages, instructions) stay out.
                let text = message
                    .content
                    .iter()
                    .filter(|block| !block.hidden)
                    .filter_map(text_of)
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.is_empty() {
                    return None;
                }
                let author = author_name(message.author.as_ref());
                Some(Self {
                    author,
                    time: item.occurred_at,
                    text,
                    interrupted,
                })
            }
            item::Kind::AgentMessage(message) => {
                let text: String = message.content.iter().filter_map(text_of).collect();
                if text.is_empty() {
                    return None;
                }
                Some(Self {
                    author: persona.to_owned(),
                    time: item.occurred_at,
                    text,
                    interrupted,
                })
            }
            _ => None,
        }
    }
}

/// The text of a text block.
fn text_of(block: &df_proto::transcript::v1::ContentBlock) -> Option<&str> {
    match &block.kind {
        Some(content_block::Kind::Text(text)) => Some(&text.text),
        _ => None,
    }
}

/// The display name of a message author; a system principal is named by its reason.
fn author_name(author: Option<&df_proto::transcript::v1::Principal>) -> String {
    match author.and_then(|author| author.kind.as_ref()) {
        Some(principal::Kind::Human(human)) => human.display_name.clone(),
        Some(principal::Kind::Agent(agent)) => agent.display_name.clone(),
        Some(principal::Kind::System(system)) => system.reason.clone(),
        None => "unknown".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use df_db::transcript::items::payload_of;
    use df_proto::transcript::v1::{
        AgentMessage, ContentBlock, HumanPrincipal, Item, Principal as ProtoPrincipal, UserMessage,
    };

    use super::*;

    /// A message item of the fixed transcript.
    fn message(id: i64, run: i64, kind: &str, state: &str, decoded: Item) -> ExportItem {
        ExportItem {
            id,
            run_number: run,
            turn_id: "t1".into(),
            revision: id,
            kind: kind.into(),
            state: state.into(),
            occurred_at: Timestamp::from_second(1_797_926_400 + id).unwrap(),
            schema_version: 1,
            payload: payload_of(&decoded).unwrap(),
        }
    }

    fn user(text: &str, hidden: bool) -> Item {
        Item {
            kind: Some(item::Kind::UserMessage(UserMessage {
                prompt_id: "p-1".into(),
                author: Some(ProtoPrincipal {
                    kind: Some(principal::Kind::Human(HumanPrincipal {
                        user_id: "u-1".into(),
                        display_name: "Peter".into(),
                    })),
                }),
                content: vec![ContentBlock {
                    kind: Some(content_block::Kind::Text(
                        df_proto::transcript::v1::TextContent { text: text.into() },
                    )),
                    hidden,
                }],
            })),
            truncated: false,
        }
    }

    fn agent(text: &str) -> Item {
        Item {
            kind: Some(item::Kind::AgentMessage(AgentMessage {
                message_id: "m1".into(),
                content: vec![ContentBlock::text(text)],
            })),
            truncated: false,
        }
    }

    fn thought(text: &str) -> Item {
        Item {
            kind: Some(item::Kind::Thought(AgentMessage {
                message_id: "m2".into(),
                content: vec![ContentBlock::text(text)],
            })),
            truncated: false,
        }
    }

    /// The fixed transcript of the task: a prompt, an agent reply, a hidden wake-up message, a
    /// thought and an interrupted agent message, then a second run.
    fn transcript() -> Vec<ExportItem> {
        vec![
            message(
                1,
                1,
                "user_message",
                "complete",
                user("Fix the backup", false),
            ),
            message(
                2,
                1,
                "agent_message",
                "complete",
                agent("I will look at it."),
            ),
            message(3, 1, "user_message", "complete", user("wake up", true)),
            message(4, 1, "thought", "complete", thought("thinking")),
            message(
                5,
                1,
                "agent_message",
                "interrupted",
                agent("Half an answer"),
            ),
            message(6, 2, "user_message", "complete", user("And now?", false)),
        ]
    }

    // Scenario "Read without tools" (spec "Readable conversation"): the conversation shows the
    // runs, the first prompt with its author and the agent's replies as text.
    #[test]
    fn the_conversation_shows_the_runs_with_authors_and_times() {
        let rendered = render(&transcript(), "Linus");
        assert!(rendered.contains("## Run 1"), "{rendered}");
        assert!(rendered.contains("## Run 2"), "{rendered}");
        assert!(rendered.contains("**Peter**"), "{rendered}");
        assert!(rendered.contains("Fix the backup"), "{rendered}");
        assert!(rendered.contains("**Linus**"), "{rendered}");
        assert!(rendered.contains("I will look at it."), "{rendered}");
        // The author line carries the time of the item.
        let line = rendered
            .lines()
            .find(|line| line.contains("**Peter**"))
            .unwrap();
        assert!(line.contains("2026-12-22T08:00:0"), "{line}");
    }

    // Scenario "Wake-up message" (spec "Readable conversation"): the hidden text is not shown.
    #[test]
    fn the_conversation_leaves_out_hidden_user_content_and_thoughts() {
        let rendered = render(&transcript(), "Linus");
        assert!(!rendered.contains("wake up"), "{rendered}");
        assert!(!rendered.contains("thinking"), "{rendered}");
    }

    // Scenario "Interrupted reply and thought" (spec "Readable conversation"): the interrupted
    // agent message is marked, the thought is not rendered.
    #[test]
    fn the_conversation_marks_interrupted_items() {
        let rendered = render(&transcript(), "Linus");
        let marked: Vec<&str> = rendered
            .lines()
            .filter(|line| line.contains("(interrupted)"))
            .collect();
        assert_eq!(marked.len(), 1, "{rendered}");
        assert!(marked[0].contains("**Linus**"), "{rendered}");
        assert!(rendered.contains("Half an answer"), "{rendered}");
    }
}
