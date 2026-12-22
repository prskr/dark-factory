//! Unit tests of the item builder: one per folding rule (design D2) and the text cap (D11).

use df_proto::transcript::v1::{
    ContentBlock, Event, Plan, PlanEntry, ToolCall, ToolCallContent, ToolCallContentList,
    ToolCallStatus, ToolCallUpdate, ToolKind, event, item, tool_call_content,
};
use jiff::Timestamp;

use super::*;

fn chunk(message_id: &str, text: &str) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::AgentMessageChunk(
            df_proto::transcript::v1::AgentMessageChunk {
                message_id: message_id.into(),
                content: Some(ContentBlock::text(text)),
            },
        )),
    }
}

fn thought_chunk(message_id: &str, text: &str) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::AgentThoughtChunk(
            df_proto::transcript::v1::AgentThoughtChunk {
                message_id: message_id.into(),
                content: Some(ContentBlock::text(text)),
            },
        )),
    }
}

fn call(id: &str, status: ToolCallStatus) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::ToolCall(ToolCall {
            tool_call_id: id.into(),
            title: "cargo test".into(),
            kind: ToolKind::Execute.into(),
            status: status.into(),
            ..ToolCall::default()
        })),
    }
}

fn update(id: &str, apply: impl FnOnce(&mut ToolCallUpdate)) -> Event {
    let mut update = ToolCallUpdate {
        tool_call_id: id.into(),
        ..ToolCallUpdate::default()
    };
    apply(&mut update);
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::ToolCallUpdate(update)),
    }
}

fn plan(entries: &[&str]) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::Plan(Plan {
            entries: entries
                .iter()
                .map(|content| PlanEntry {
                    content: (*content).into(),
                    ..PlanEntry::default()
                })
                .collect(),
        })),
    }
}

fn numbered(events: Vec<Event>) -> Vec<(u64, Event)> {
    (1..).zip(events).collect()
}

fn texts(items: &[BuiltItem]) -> Vec<Option<String>> {
    items.iter().map(BuiltItem::text).collect()
}

fn turn_ended(reason: StopReason) -> Event {
    Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::TurnEnded(
            df_proto::transcript::v1::TurnEnded {
                stop_reason: reason.into(),
                ..Default::default()
            },
        )),
    }
}

fn open_item(event: &Event) -> BuiltItem {
    BuiltItem::from_event(1, Timestamp::UNIX_EPOCH, event).expect("the event starts an item")
}

#[test]
fn chunks_of_one_message_join_into_one_item() {
    let items = fold(
        &numbered(vec![chunk("m1", "the RB"), chunk("m1", "E failure")]),
        RunEnd::Active,
    );

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].text().as_deref(), Some("the RBE failure"));
    assert_eq!((items[0].first_seq, items[0].last_seq), (1, 2));
    assert_eq!(items[0].state, ItemState::Streaming);
}

#[test]
fn text_after_a_tool_call_starts_a_new_message_item() {
    let items = fold(
        &numbered(vec![
            chunk("m1", "before"),
            call("c1", ToolCallStatus::Pending),
            chunk("m1", "after"),
        ]),
        RunEnd::Active,
    );

    let kinds: Vec<_> = items.iter().map(BuiltItem::kind).collect();
    assert_eq!(kinds, ["agent_message", "tool_call", "agent_message"]);
    assert_eq!(items[0].state, ItemState::Complete, "closed by the call");
    assert_eq!(texts(&items)[2].as_deref(), Some("after"));
}

#[test]
fn a_reused_message_id_after_a_closed_item_starts_a_new_item() {
    let items = fold(
        &numbered(vec![
            chunk("m1", "one"),
            plan(&["x"]),
            chunk("m1", "two"),
            chunk("m1", " more"),
        ]),
        RunEnd::Active,
    );

    assert_eq!(
        texts(&items),
        [Some("one".into()), None, Some("two more".into())]
    );
}

#[test]
fn a_thought_and_a_message_with_the_same_id_are_two_items() {
    let items = fold(
        &numbered(vec![thought_chunk("m1", "hm"), chunk("m1", "answer")]),
        RunEnd::Active,
    );

    let kinds: Vec<_> = items.iter().map(BuiltItem::kind).collect();
    assert_eq!(kinds, ["thought", "agent_message"]);
    assert_eq!(items[0].text(), None, "thoughts have no search text");
}

#[test]
fn tool_call_updates_replace_set_fields_and_whole_lists() {
    let first = ToolCallContentList {
        items: vec![ToolCallContent {
            kind: Some(tool_call_content::Kind::Content(ContentBlock::text("a"))),
        }],
    };
    let second = ToolCallContentList {
        items: vec![ToolCallContent {
            kind: Some(tool_call_content::Kind::Content(ContentBlock::text("b"))),
        }],
    };
    let items = fold(
        &numbered(vec![
            call("c1", ToolCallStatus::Pending),
            update("c1", |u| {
                u.status = Some(ToolCallStatus::InProgress.into());
                u.content = Some(first);
            }),
            update("c1", |u| {
                u.status = Some(ToolCallStatus::Failed.into());
                u.content = Some(second.clone());
            }),
        ]),
        RunEnd::Active,
    );

    assert_eq!(items.len(), 1);
    let Some(item::Kind::ToolCall(merged)) = &items[0].item.kind else {
        panic!("not a tool call");
    };
    assert_eq!(merged.status(), ToolCallStatus::Failed);
    assert_eq!(merged.title, "cargo test", "an unset field stays");
    assert_eq!(merged.content, second.items);
    assert_eq!(items[0].state, ItemState::Complete);
    assert_eq!(items[0].last_seq, 3);
}

#[test]
fn an_update_without_its_call_creates_the_item() {
    let items = fold(
        &numbered(vec![update("t1", |u| {
            u.status = Some(ToolCallStatus::Completed.into());
            u.title = Some("late".into());
        })]),
        RunEnd::Active,
    );

    assert_eq!(items.len(), 1);
    let Some(item::Kind::ToolCall(created)) = &items[0].item.kind else {
        panic!("not a tool call");
    };
    assert_eq!(
        (created.tool_call_id.as_str(), created.title.as_str()),
        ("t1", "late")
    );
    assert_eq!(items[0].state, ItemState::Complete);
}

#[test]
fn the_last_plan_of_a_turn_wins() {
    let items = fold(
        &numbered(vec![plan(&["a"]), chunk("m1", "x"), plan(&["a", "b"])]),
        RunEnd::Active,
    );

    let plans: Vec<_> = items.iter().filter(|i| i.kind() == "plan").collect();
    assert_eq!(plans.len(), 1);
    let Some(item::Kind::Plan(plan)) = &plans[0].item.kind else {
        panic!("not a plan");
    };
    assert_eq!(plan.entries.len(), 2);
    assert_eq!(plans[0].first_seq, 1, "the plan keeps its place");
}

#[test]
fn a_duplicate_seq_changes_nothing() {
    let mut item = BuiltItem::from_event(7, Timestamp::UNIX_EPOCH, &chunk("m1", "ha")).unwrap();

    let delta = item.push_chunk(7, Timestamp::UNIX_EPOCH, &chunk("m1", "ha"));
    let next = item.push_chunk(8, Timestamp::UNIX_EPOCH, &chunk("m1", "ha"));

    assert_eq!(delta, None);
    assert_eq!(next, Some((2, "ha".into())));
    assert_eq!(item.text().as_deref(), Some("haha"));
}

#[test]
fn a_cancelled_turn_interrupts_open_items_and_a_normal_end_closes_them() {
    let ended = |reason| Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::TurnEnded(
            df_proto::transcript::v1::TurnEnded {
                stop_reason: reason,
                ..Default::default()
            },
        )),
    };
    let events = |reason| {
        numbered(vec![
            call("c1", ToolCallStatus::InProgress),
            chunk("m1", "partial"),
            ended(reason),
        ])
    };

    let cancelled = fold(&events(StopReason::Cancelled.into()), RunEnd::Active);
    let normal = fold(&events(StopReason::EndTurn.into()), RunEnd::Active);

    assert_eq!(cancelled[0].state, ItemState::Interrupted);
    assert_eq!(cancelled[1].state, ItemState::Interrupted);
    assert_eq!(normal[0].state, ItemState::Streaming, "status as reported");
    assert_eq!(normal[1].state, ItemState::Complete);
}

#[test]
fn a_late_result_of_an_interrupted_tool_call_completes_it() {
    let mut item = BuiltItem::from_event(
        1,
        Timestamp::UNIX_EPOCH,
        &call("c1", ToolCallStatus::InProgress),
    )
    .unwrap();
    item.interrupt();
    assert_eq!(item.state, ItemState::Interrupted);

    let event::Kind::ToolCallUpdate(done) =
        update("c1", |u| u.status = Some(ToolCallStatus::Completed.into()))
            .kind
            .expect("update kind")
    else {
        panic!("not a tool call update")
    };
    item.merge_update(2, Timestamp::UNIX_EPOCH, &done);

    assert_eq!(item.state, ItemState::Complete);
}

#[test]
fn run_end_interrupts_what_is_still_open() {
    let items = fold(&numbered(vec![chunk("m1", "cut off")]), RunEnd::Ended);

    assert_eq!(items[0].state, ItemState::Interrupted);
}

#[test]
fn text_beyond_one_mebibyte_is_cut_at_a_character_boundary_and_marked_truncated() {
    // "é" is two bytes: the cap falls inside the character at an odd offset.
    let mut item = BuiltItem::from_event(1, Timestamp::UNIX_EPOCH, &chunk("m1", "a")).unwrap();
    let big = "é".repeat(ITEM_TEXT_CAP);

    let delta = item.push_chunk(2, Timestamp::UNIX_EPOCH, &chunk("m1", &big));
    let dropped = item.push_chunk(3, Timestamp::UNIX_EPOCH, &chunk("m1", "later"));

    let text = item.text().unwrap();
    assert_eq!(
        text.len(),
        ITEM_TEXT_CAP - 1,
        "cut before the split character"
    );
    assert!(item.item.truncated);
    assert_eq!(delta.map(|(offset, _)| offset), Some(1));
    assert_eq!(dropped, None);
    assert_eq!(
        item.last_seq, 3,
        "a dropped chunk is still folded in as seen"
    );
}

#[test]
fn a_nul_in_chunk_text_becomes_the_replacement_character() {
    let mut item = BuiltItem::from_event(1, Timestamp::UNIX_EPOCH, &chunk("m1", "a")).unwrap();

    let delta = item.push_chunk(2, Timestamp::UNIX_EPOCH, &chunk("m1", "b\0c"));

    assert_eq!(delta, Some((1, "b\u{FFFD}c".into())));
    assert_eq!(item.text().as_deref(), Some("ab\u{FFFD}c"));
}

#[test]
fn a_user_message_keeps_its_visible_text_whole() {
    let big = "x".repeat(3 * ITEM_TEXT_CAP);
    let event = Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "t1".into(),
        kind: Some(event::Kind::UserMessage(
            df_proto::transcript::v1::UserMessage {
                prompt_id: String::new(),
                author: None,
                content: vec![
                    ContentBlock::hidden_text("secret"),
                    ContentBlock::text(&big),
                ],
            },
        )),
    };

    let item = BuiltItem::from_event(1, Timestamp::UNIX_EPOCH, &event).unwrap();

    assert_eq!(item.text().unwrap().len(), big.len());
    assert!(!item.item.truncated);
}

#[test]
fn a_chunk_of_the_open_items_kind_and_message_joins() {
    let message = open_item(&chunk("m1", "the RBE failure"));
    let thought = open_item(&thought_chunk("m1", "hmm"));

    assert_eq!(
        fold_open(Some(&message), &chunk("m1", " again")),
        Fold::Join
    );
    assert_eq!(
        fold_open(Some(&thought), &thought_chunk("m1", " more")),
        Fold::Join
    );
}

#[test]
fn a_chunk_of_another_kind_closes_the_open_item() {
    let open = open_item(&chunk("m1", "text"));

    assert_eq!(
        fold_open(Some(&open), &thought_chunk("m1", "thought")),
        Fold::Close
    );
}

#[test]
fn a_chunk_of_another_message_closes_the_open_item() {
    let open = open_item(&chunk("m1", "text"));

    assert_eq!(fold_open(Some(&open), &chunk("m2", "other")), Fold::Close);
}

#[test]
fn a_chunk_with_no_open_item_starts_the_next_one() {
    // Nothing is open to join: the decision is `Close`, which closes nothing; the caller
    // starts the next item with the chunk.
    assert_eq!(fold_open(None, &chunk("m1", "text")), Fold::Close);
}

#[test]
fn a_chunk_does_not_join_an_item_that_is_no_longer_open() {
    let mut open = open_item(&chunk("m1", "text"));
    open.close();

    assert_eq!(fold_open(Some(&open), &chunk("m1", " more")), Fold::Close);
}

#[test]
fn an_event_that_is_not_a_chunk_closes_the_open_item() {
    let open = open_item(&chunk("m1", "text"));

    assert_eq!(
        fold_open(Some(&open), &call("c1", ToolCallStatus::Pending)),
        Fold::Close
    );
    assert_eq!(
        fold_open(Some(&open), &turn_ended(StopReason::EndTurn)),
        Fold::Close
    );
}

#[test]
fn a_cancelled_or_failed_turn_interrupts_the_open_item() {
    let open = open_item(&chunk("m1", "text"));

    assert_eq!(
        fold_open(Some(&open), &turn_ended(StopReason::Cancelled)),
        Fold::Interrupt
    );
    assert_eq!(
        fold_open(Some(&open), &turn_ended(StopReason::Error)),
        Fold::Interrupt
    );
}
