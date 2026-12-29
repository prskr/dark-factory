//! Tool call groups, cards among the items and thoughts.

use super::*;

pub(super) fn tool_call(id: i64, status: &str) -> StoredEvent {
    stored(
        id,
        "t1",
        json!({"toolCall": {"toolCallId": format!("c{id}"), "title": format!("Call {id}"),
            "kind": "TOOL_KIND_EXECUTE", "status": status}}),
    )
}

pub(super) fn thought_chunk(id: i64, text: &str) -> StoredEvent {
    stored(
        id,
        "t1",
        json!({"agentThoughtChunk": {"messageId": format!("th{id}"), "content": {"text": {"text": text}}}}),
    )
}

fn notice_event(id: i64) -> StoredEvent {
    stored(
        id,
        "t1",
        json!({"notice": {"level": "NOTICE_LEVEL_INFO", "code": "x", "message": "m"}}),
    )
}

fn groups_of(folder: &Folder) -> Vec<Option<&str>> {
    folder
        .items()
        .iter()
        .map(|item| item.group.as_deref())
        .collect()
}

fn turn_end(id: i64) -> StoredEvent {
    stored(
        id,
        "t1",
        json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}}),
    )
}

#[test]
fn a_single_tool_call_is_a_group_of_one_whose_head_is_hidden() {
    let folder = fold(&[
        chunk(1, "t1", "m1", "hi"),
        tool_call(2, COMPLETED),
        chunk(3, "t1", "m2", "ok"),
    ]);

    // run divider, message, tool, message
    assert_eq!(groups_of(&folder), [None, None, Some("grp-item-2"), None]);
    let html = render_all(&folder);
    assert!(
        html.contains("id=\"grp-item-2-head\" data-group-head data-single"),
        "{html}"
    );
}

#[test]
fn a_streak_of_tool_calls_with_thoughts_after_the_first_call_is_one_group() {
    let events = [
        thought_chunk(1, "before the first call"),
        tool_call(2, COMPLETED),
        thought_chunk(3, "between"),
        tool_call(4, "TOOL_CALL_STATUS_FAILED"),
        notice_event(5),
        tool_call(6, COMPLETED),
        thought_chunk(7, "trailing"),
        chunk(8, "t1", "m1", "done"),
    ];
    let folder = fold(&events);

    // run divider, thought (outside), tool, thought, tool, notice, tool, thought, message
    let group = Some("grp-item-2");
    assert_eq!(
        groups_of(&folder),
        [None, None, group, group, group, group, group, group, None]
    );
    // Thoughts and notices do not count as tool calls.
    let html = render_all(&folder);
    assert!(
        html.contains("3 tool calls") && html.contains("1 failed"),
        "{html}"
    );
}

#[test]
fn a_blank_message_between_tool_calls_does_not_split_the_group() {
    // "Blank message between tool calls": three calls, an agent message of only whitespace, two
    // calls and then a message "Done" fold into one group of five calls, followed by the
    // message, with no empty bubble (D10).
    let mut events: Vec<StoredEvent> = (1..=3).map(|id| tool_call(id, COMPLETED)).collect();
    events.push(chunk(4, "t1", "m1", "\n\n"));
    events.extend((5..=6).map(|id| tool_call(id, COMPLETED)));
    events.push(chunk(7, "t1", "m2", "Done"));
    events.push(turn_end(8));

    let folder = fold(&events);
    // Run divider, five calls in one group, the message; the blank message is no item.
    let group = Some("grp-item-1");
    assert_eq!(
        groups_of(&folder),
        [None, group, group, group, group, group, None]
    );
    let html = render_all(&folder);
    assert!(html.contains("5 tool calls"), "{html}");
    assert!(
        !html.contains("3 tool calls") && !html.contains("2 tool calls"),
        "{html}"
    );
    // No empty bubble: the only agent message bubble is "Done", and it follows the group (tool
    // rows carry data-author="agent" too, but with data-tool, not with the bubble class).
    assert_eq!(
        html.matches("data-author=\"agent\" class=").count(),
        1,
        "{html}"
    );
    assert!(
        html.find("5 tool calls").unwrap() < html.find("Done").unwrap(),
        "{html}"
    );
}

#[test]
fn a_message_splits_a_streak_into_two_groups() {
    let mut events = vec![
        tool_call(1, COMPLETED),
        tool_call(2, COMPLETED),
        tool_call(3, COMPLETED),
    ];
    events.push(chunk(4, "t1", "m1", "between"));
    events.extend((5..=8).map(|id| tool_call(id, COMPLETED)));
    let html = render_all(&fold(&events));

    assert!(
        html.contains("3 tool calls") && html.contains("4 tool calls"),
        "{html}"
    );
    assert!(
        html.find("3 tool calls").unwrap() < html.find("between").unwrap()
            && html.find("between").unwrap() < html.find("4 tool calls").unwrap(),
        "{html}"
    );
}

#[test]
fn a_run_divider_and_other_rows_end_a_group() {
    let mut folder = fold(&[tool_call(1, COMPLETED), tool_call(2, COMPLETED)]);
    // The next run starts with a tool call: a new group behind the divider.
    folder.apply(&stored_in_run(
        3,
        2,
        Some(
            serde_json::from_value(json!({"schemaVersion": 1, "turnId": "t2",
                "toolCall": {"toolCallId": "c3", "title": "Call 3"}}))
            .unwrap(),
        ),
    ));

    assert_eq!(
        groups_of(&folder),
        [
            None,
            Some("grp-item-1"),
            Some("grp-item-1"),
            None,
            Some("grp-item-3")
        ]
    );
}

#[test]
fn the_head_counts_failed_calls_and_shows_the_running_one() {
    let folder = fold(&[
        tool_call(1, "TOOL_CALL_STATUS_FAILED"),
        tool_call(2, COMPLETED),
        tool_call(3, "TOOL_CALL_STATUS_IN_PROGRESS"),
    ]);
    let html = render_all(&folder);

    assert!(
        html.contains("3 tool calls") && html.contains("1 failed"),
        "{html}"
    );
    assert!(
        html.contains("animate-spin") && html.contains("running"),
        "{html}"
    );

    let idle = render_all(&fold(&[tool_call(1, COMPLETED), tool_call(2, COMPLETED)]));
    assert!(
        !idle.contains("animate-spin") && !idle.contains("failed"),
        "{idle}"
    );
}

#[test]
fn a_fold_of_all_events_and_one_fed_in_pieces_have_the_same_groups() {
    let events = [
        tool_call(1, COMPLETED),
        thought_chunk(2, "a"),
        tool_call(3, COMPLETED),
        chunk(4, "t1", "m1", "x"),
        tool_call(5, COMPLETED),
        tool_call(6, COMPLETED),
    ];
    let whole = fold(&events);
    let mut pieces = Folder::default();
    for chunk in events.chunks(2) {
        for event in chunk {
            pieces.apply(event);
        }
        // Rendering in between changes nothing.
        let _ = render_all(&pieces);
    }

    assert_eq!(groups_of(&whole), groups_of(&pieces));
    assert_eq!(render_all(&whole), render_all(&pieces));
}

#[test]
fn a_change_of_a_member_reports_the_item_and_keeps_its_group() {
    let mut folder = fold(&[
        tool_call(1, "TOOL_CALL_STATUS_IN_PROGRESS"),
        tool_call(2, COMPLETED),
    ]);
    let changes = folder.apply(&stored(
        3,
        "t1",
        json!({"toolCallUpdate": {"toolCallId": "c1", "status": "TOOL_CALL_STATUS_FAILED"}}),
    ));

    assert_eq!(
        changes,
        [Change {
            index: 1,
            added: false
        }]
    );
    assert_eq!(folder.group_members(1).len(), 2);
    assert!(render_all(&folder).contains("1 failed"));
}

fn card_markup(id: &str) -> Markup {
    html! { div id=(id) {} }
}

#[test]
fn a_card_raised_inside_a_streak_follows_the_group() {
    let mut events: Vec<StoredEvent> = (1..=9).map(|id| tool_call(id, COMPLETED)).collect();
    events.push(chunk(10, "t1", "m1", "after"));
    let folder = fold(&events);
    // Raised between the 4th and 5th call (events 4 and 5 are minutes 4 and 5).
    let card = (at(4) + SignedDuration::from_secs(30), card_markup("card-1"));

    let html =
        render_transcript(folder.items(), std::slice::from_ref(&card), TASK_PAGE).into_string();

    let message = html.find("id=\"item-10\"").unwrap();
    let card_at = html.find("id=\"card-1\"").expect("card");
    assert!(html.find("9 tool calls").unwrap() < card_at, "{html}");
    assert!(
        card_at < message,
        "the card goes before the message that follows: {html}"
    );
    assert!(
        html.find("id=\"item-9\"").unwrap() < card_at,
        "all nine calls are above it: {html}"
    );
}

#[test]
fn a_card_before_a_streak_goes_before_its_group() {
    let folder = fold(&[tool_call(5, COMPLETED), tool_call(6, COMPLETED)]);
    let card = (at(1), card_markup("card-1"));

    let html = render_transcript(folder.items(), &[card], TASK_PAGE).into_string();

    assert!(
        html.find("id=\"card-1\"").unwrap() < html.find("id=\"grp-item-5\"").unwrap(),
        "{html}"
    );
}

#[test]
fn the_live_anchor_of_a_card_is_the_element_after_the_group_it_falls_into() {
    let mut events: Vec<StoredEvent> = (1..=3).map(|id| tool_call(id, COMPLETED)).collect();
    events.push(chunk(4, "t1", "m1", "after"));
    let folder = fold(&events);
    let inside = at(2) + SignedDuration::from_secs(30);

    assert_eq!(folder.card_anchor(inside).as_deref(), Some("item-4"));
    // Before the first member the card goes before the group, not into it.
    assert_eq!(folder.card_anchor(at(1)).as_deref(), Some("grp-item-1"));
    // Behind everything it goes to the end.
    assert_eq!(folder.card_anchor(at(30)), None);
    // A card inside a group that ends the transcript also goes to the end.
    let open = fold(&[tool_call(1, COMPLETED), tool_call(2, COMPLETED)]);
    assert_eq!(
        open.card_anchor(at(1) + SignedDuration::from_secs(30)),
        None
    );
}

#[test]
fn a_thought_is_a_collapsed_row_with_a_preview_of_its_first_line() {
    let folder = fold(&[thought_chunk(
        1,
        "\nCheck the failing test first\nthen more",
    )]);
    let html = render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string();

    assert!(
        html.contains("data-tool") && html.contains("Thinking"),
        "{html}"
    );
    assert!(html.contains(&c_icon(Icon::Brain)), "{html}");
    let summary = &html[..html.find("</summary>").unwrap()];
    assert!(
        summary.contains("Check the failing test first") && !summary.contains("then more"),
        "{html}"
    );
    assert!(!html.contains(" open"), "{html}");
}

#[test]
fn a_thought_is_plain_text_while_streaming_and_highlighted_markdown_after_the_turn_ends() {
    let mut folder = fold(&[thought_chunk(1, "```rust\nlet x = 1;\n```")]);
    let streaming =
        render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string();
    assert!(
        !streaming.contains("hl-") && streaming.contains("```rust"),
        "{streaming}"
    );

    let changes = folder.apply(&turn_end(2));
    assert_eq!(
        changes,
        [Change {
            index: 1,
            added: false
        }]
    );
    let done = render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string();
    let body = &done[done.find("</summary>").unwrap()..];
    assert!(
        body.contains("hl-keyword") && !body.contains("```"),
        "{done}"
    );
}
