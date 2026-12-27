//! Markers of interrupted and truncated items and the row of a run that ended.

use df_proto::transcript::v1::{AgentMessage, ContentBlock, Item, Notice, NoticeLevel, item};

use super::groups::{thought_chunk, tool_call};
use super::*;

const IN_PROGRESS: &str = "TOOL_CALL_STATUS_IN_PROGRESS";

fn interrupt(id: i64) -> StoredEvent {
    stored(
        id,
        "t1",
        json!({"turnEnded": {"stopReason": "STOP_REASON_CANCELLED",
            "detail": "Interrupted by Peter Kurfer", "interruptedBy": "Peter Kurfer"}}),
    )
}

/// The rendered view item `dom_id` of `folder`.
fn row(folder: &Folder, dom_id: &str) -> String {
    let item = folder
        .items()
        .iter()
        .find(|item| item.dom_id == dom_id)
        .unwrap_or_else(|| panic!("no item {dom_id}"));
    render_item(item, Panel::Load(TASK_PAGE)).into_string()
}

/// A stored message or thought as the control plane would store it after a cut at the size cap.
fn stored_text(id: i64, kind: fn(AgentMessage) -> item::Kind, state: ItemState) -> TranscriptItem {
    let message = AgentMessage {
        message_id: "m1".into(),
        content: vec![ContentBlock::text("a very long text")],
    };
    TranscriptItem {
        id,
        revision: id,
        created_revision: id,
        state,
        item: Some(Item {
            kind: Some(kind(message)),
            truncated: true,
        }),
        occurred_at: at(1),
        updated_at: at(1),
        run_number: 1,
        run_started_at: at(0),
    }
}

fn stored_message(id: i64, revision: i64, state: ItemState, text: &str) -> TranscriptItem {
    TranscriptItem {
        id,
        revision,
        created_revision: 1,
        state,
        item: Some(Item {
            kind: Some(item::Kind::AgentMessage(AgentMessage {
                message_id: "m1".into(),
                content: vec![ContentBlock::text(text)],
            })),
            truncated: false,
        }),
        occurred_at: at(1),
        updated_at: at(1),
        run_number: 1,
        run_started_at: at(0),
    }
}

#[test]
fn a_draft_write_behind_the_shown_text_of_a_streaming_message_keeps_the_shown_text() {
    let mut folder = Folder::default();
    folder
        .inner
        .apply(&stored_message(1, 1, ItemState::Streaming, "AB"));
    folder.inner.apply_delta(1, 2, "CD");

    folder
        .inner
        .apply(&stored_message(1, 2, ItemState::Streaming, "AB"));

    assert!(row(&folder, "item-1").contains("ABCD"));
}

#[test]
fn the_stored_text_of_an_interrupted_message_wins_over_the_text_shown() {
    let mut folder = Folder::default();
    folder
        .inner
        .apply(&stored_message(1, 1, ItemState::Streaming, "AB"));
    folder.inner.apply_delta(1, 2, "CD");

    folder
        .inner
        .apply(&stored_message(1, 2, ItemState::Interrupted, "AB"));

    let message = row(&folder, "item-1");
    assert!(
        message.contains("AB") && !message.contains("ABCD"),
        "{message}"
    );
}

#[test]
fn an_interrupted_message_shows_its_text_as_markdown_with_the_marker_under_the_bubble() {
    let folder = fold(&[chunk(1, "t1", "m1", "**half** an ans"), interrupt(2)]);

    let message = row(&folder, "item-1");

    assert!(message.contains("<strong>half</strong>"), "{message}");
    let time_at = message.find("</time>").expect("meta line");
    let marker_at = message.find("\u{b7} interrupted").expect("marker");
    assert!(time_at < marker_at, "{message}");
    assert!(!message.contains("truncated"), "{message}");
}

#[test]
fn a_message_cut_at_the_cap_shows_truncated_and_both_markers_read_in_one_order() {
    let mut folder = Folder::default();
    folder.inner.apply(&stored_text(
        1,
        item::Kind::AgentMessage,
        ItemState::Complete,
    ));
    folder.inner.apply(&stored_text(
        2,
        item::Kind::AgentMessage,
        ItemState::Interrupted,
    ));

    let cut = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();
    let both = render_item(&folder.items()[2], Panel::Load(TASK_PAGE)).into_string();

    assert!(
        cut.contains("\u{b7} truncated") && !cut.contains("interrupted"),
        "{cut}"
    );
    let truncated_at = both.find("\u{b7} truncated").expect("truncated");
    let interrupted_at = both.find("\u{b7} interrupted").expect("interrupted");
    assert!(truncated_at < interrupted_at, "{both}");
}

#[test]
fn an_interrupt_shows_the_marker_on_the_message_and_the_row_naming_who_interrupted_after_it() {
    let folder = fold(&[chunk(1, "t1", "m1", "working on it"), interrupt(2)]);

    let ids: Vec<&str> = folder.items().iter().map(|i| i.dom_id.as_str()).collect();

    assert_eq!(ids, ["run-1", "item-1", "item-2"]);
    assert!(row(&folder, "item-1").contains("\u{b7} interrupted"));
    assert!(row(&folder, "item-2").contains("Interrupted by Peter Kurfer"));
}

#[test]
fn an_interrupted_tool_call_shows_the_marker_in_place_of_its_status_and_the_group_head_counts_it() {
    let folder = fold(&[tool_call(1, IN_PROGRESS), interrupt(2)]);

    let call = row(&folder, "item-1");
    let group = render_group(folder.group_members(1), TASK_PAGE).into_string();

    // The marker sits where the status label does: after the kind, before the chevron.
    let kind_at = call.find(">execute<").expect("kind");
    let marker_at = call
        .find("text-status-waiting-fg\">interrupted<")
        .expect("marker in the waiting color");
    let chevron_at = call.find("group-open:rotate-180").expect("chevron");
    assert!(kind_at < marker_at && marker_at < chevron_at, "{call}");
    assert!(!call.contains("in_progress"), "{call}");
    assert!(group.contains("\u{b7} 1 interrupted"), "{group}");
    assert!(!group.contains("running"), "{group}");
}

#[test]
fn an_interrupted_thought_shows_its_preview_and_the_marker_before_the_chevron() {
    let folder = fold(&[thought_chunk(1, "**weigh** the options"), interrupt(2)]);

    let thought = row(&folder, "item-1");

    let preview_at = thought.find("weigh").expect("preview");
    let marker_at = thought.find("interrupted").expect("marker");
    let chevron_at = thought.find("group-open:rotate-180").expect("chevron");
    assert!(thought.contains("Thinking"), "{thought}");
    assert!(
        preview_at < marker_at && marker_at < chevron_at,
        "{thought}"
    );
}

#[test]
fn an_interrupted_thought_that_is_opened_renders_its_text_as_markdown() {
    let folder = fold(&[thought_chunk(1, "**weigh** the options"), interrupt(2)]);

    assert!(row(&folder, "item-1").contains("<strong>weigh</strong>"));
}

#[test]
fn a_thought_cut_at_the_cap_shows_truncated_before_the_chevron() {
    let mut folder = Folder::default();
    folder
        .inner
        .apply(&stored_text(1, item::Kind::Thought, ItemState::Complete));

    let thought = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();

    let marker_at = thought.find("truncated").expect("marker");
    let chevron_at = thought.find("group-open:rotate-180").expect("chevron");
    assert!(marker_at < chevron_at, "{thought}");
}

#[test]
fn a_message_of_a_lost_sandbox_is_followed_by_the_run_row_with_the_danger_tint() {
    let mut folder = Folder::default();
    folder.inner.apply(&stored_text(
        1,
        item::Kind::AgentMessage,
        ItemState::Interrupted,
    ));
    folder.inner.apply(&TranscriptItem {
        id: 2,
        revision: 2,
        created_revision: 2,
        state: ItemState::Complete,
        item: Some(Item {
            kind: Some(item::Kind::Notice(Notice {
                level: NoticeLevel::Error.into(),
                code: "run.ended".into(),
                message: "Sandbox lost: pod df-run-3 was evicted (node shutdown)".into(),
            })),
            truncated: false,
        }),
        occurred_at: at(2),
        updated_at: at(2),
        run_number: 1,
        run_started_at: at(0),
    });

    let ended = render_item(&folder.items()[2], Panel::Load(TASK_PAGE)).into_string();

    assert!(
        render_item(&folder.items()[1], Panel::Load(TASK_PAGE))
            .into_string()
            .contains("\u{b7} interrupted")
    );
    assert!(
        ended.contains("Sandbox lost: pod df-run-3 was evicted (node shutdown)"),
        "{ended}"
    );
    assert!(
        ended.contains("data-system") && ended.contains("text-failed"),
        "{ended}"
    );
    assert!(
        ended.contains(&crate::components::icon(Icon::Stop).into_string()),
        "the stop icon: {ended}"
    );
}
