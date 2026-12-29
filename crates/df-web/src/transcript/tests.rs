use df_db::transcript::items::{RunEnd, fold as fold_events};
use df_proto::transcript::v1::{
    EmbeddedResource, Event, ImageContent, ResourceLink, embedded_resource,
};
use jiff::SignedDuration;
use serde_json::{Value, json};

use super::*;
use crate::components::Icon;
use crate::testkit::tag_around;

/// The path of a task page, for the load button of a tool call row (design D2 of
/// `lazy-tool-call-content`): tests that render items as a page does pass it as the panel.
const TASK_PAGE: &str = "/tasks/DF-1";

/// An event of the runtime as the tests of this module write them. The control plane folds the
/// events of a run into items; [`Folder`] below does that for the tests, so they keep their
/// vocabulary: chunks, tool call updates, turn ends.
#[derive(Clone)]
struct StoredEvent {
    id: i64,
    event: Option<Event>,
    occurred_at: Timestamp,
    run_number: i64,
    run_started_at: Timestamp,
}

/// Feeds events one by one into a [`super::Folder`] as the items they make: an item is created by
/// its first event and changed by the later ones, as the writer of the control plane does.
struct Folder {
    inner: super::Folder,
    events: Vec<StoredEvent>,
    /// What each item looked like when it was last fed, by the id of its first event.
    fed: HashMap<i64, (df_proto::transcript::v1::Item, ItemState)>,
    revision: i64,
    last_id: i64,
}

impl Default for Folder {
    fn default() -> Self {
        Self::of(super::Folder::default())
    }
}

impl Folder {
    fn of(inner: super::Folder) -> Self {
        Self {
            inner,
            events: Vec::new(),
            fed: HashMap::new(),
            revision: 0,
            last_id: 0,
        }
    }

    fn new(agent: impl Into<PersonaLabel>) -> Self {
        Self::of(super::Folder::new(agent))
    }

    fn with_hidden_blocks(mut self, show_hidden: bool) -> Self {
        self.inner = self.inner.with_hidden_blocks(show_hidden);
        self
    }

    fn items(&self) -> &[Item] {
        self.inner.items()
    }

    fn last_id(&self) -> i64 {
        self.last_id
    }

    fn card_anchor(&self, card_at: Timestamp) -> Option<String> {
        self.inner.card_anchor(card_at)
    }

    fn group_members(&self, index: usize) -> &[Item] {
        self.inner.group_members(index)
    }

    /// Stores `stored` and folds the items it created or changed.
    fn apply(&mut self, stored: &StoredEvent) -> Vec<Change> {
        self.last_id = self.last_id.max(stored.id);
        self.events.push(StoredEvent {
            id: stored.id,
            event: stored.event.clone(),
            occurred_at: stored.occurred_at,
            run_number: stored.run_number,
            run_started_at: stored.run_started_at,
        });
        if stored.event.is_none() {
            return self.feed(stored.id, None, ItemState::Complete, stored, stored);
        }
        let runs: Vec<i64> = {
            let mut runs: Vec<i64> = self.events.iter().map(|e| e.run_number).collect();
            runs.dedup();
            runs
        };
        let mut changes = Vec::new();
        for run in runs {
            let of_run: Vec<StoredEvent> = self
                .events
                .iter()
                .filter(|e| e.run_number == run && e.event.is_some())
                .cloned()
                .collect();
            let events: Vec<(u64, Event)> = (1..)
                .zip(&of_run)
                .filter_map(|(seq, e)| Some((seq, e.event.clone()?)))
                .collect();
            for built in fold_events(&events, RunEnd::Active) {
                let first = &of_run[usize::try_from(built.first_seq).unwrap() - 1];
                let last = &of_run[usize::try_from(built.last_seq).unwrap() - 1];
                changes.extend(self.feed(first.id, Some(built.item), built.state, first, last));
            }
        }
        changes
    }

    fn feed(
        &mut self,
        id: i64,
        item: Option<df_proto::transcript::v1::Item>,
        state: ItemState,
        first: &StoredEvent,
        last: &StoredEvent,
    ) -> Vec<Change> {
        let shown = item
            .clone()
            .map_or((df_proto::transcript::v1::Item::default(), state), |i| {
                (i, state)
            });
        if self.fed.get(&id) == Some(&shown) {
            return Vec::new();
        }
        let created = !self.fed.contains_key(&id);
        self.fed.insert(id, shown);
        self.revision += 1;
        self.inner.apply(&TranscriptItem {
            id,
            revision: self.revision,
            created_revision: if created { self.revision } else { 0 },
            state,
            item,
            occurred_at: first.occurred_at,
            updated_at: last.occurred_at,
            run_number: first.run_number,
            run_started_at: first.run_started_at,
        })
    }
}

fn stored(id: i64, turn: &str, kind: Value) -> StoredEvent {
    let mut event = json!({"schemaVersion": 1, "turnId": turn});
    event
        .as_object_mut()
        .unwrap()
        .extend(kind.as_object().unwrap().clone());
    stored_in_run(
        id,
        1,
        Some(serde_json::from_value(event).expect("fixture decodes")),
    )
}

fn at(minute: u32) -> Timestamp {
    format!("2026-10-23T10:{minute:02}:00Z").parse().unwrap()
}

fn stored_in_run(id: i64, run: i64, event: Option<Event>) -> StoredEvent {
    StoredEvent {
        id,
        event,
        occurred_at: at(u32::try_from(id).unwrap()),
        run_number: run,
        run_started_at: at(0),
    }
}

fn chunk(id: i64, turn: &str, message: &str, text: &str) -> StoredEvent {
    stored(
        id,
        turn,
        json!({"agentMessageChunk": {"messageId": message, "content": {"text": {"text": text}}}}),
    )
}

fn fold(events: &[StoredEvent]) -> Folder {
    let mut folder = Folder::default();
    for e in events {
        folder.apply(e);
    }
    folder
}

fn render_all(folder: &Folder) -> String {
    render_transcript(folder.items(), &[], TASK_PAGE)
        .into_string()
        .replace("><", ">\n<")
}

/// Every item as a changed row renders it: a tool call with its content (design D3 of
/// `lazy-tool-call-content`). Tests of the content of a tool call use this.
fn render_changed(folder: &Folder) -> String {
    folder
        .items()
        .iter()
        .map(|item| render_item(item, Panel::Content).into_string())
        .collect::<Vec<_>>()
        .join("\n")
        .replace("><", ">\n<")
}

/// One fixture per event kind, in the order a turn produces them.
fn every_kind() -> Vec<StoredEvent> {
    vec![
        stored(1, "t1", json!({"turnStarted": {"promptIds": ["p1"]}})),
        stored(
            2,
            "t1",
            json!({"userMessage": {"promptId": "p1",
            "author": {"human": {"userId": "u1", "displayName": "Peter"}},
            "content": [{"text": {"text": "please fix <b>login</b>"}}]}}),
        ),
        stored(
            3,
            "t1",
            json!({"agentThoughtChunk": {"messageId": "th1", "content": {"text": {"text": "hmm"}}}}),
        ),
        chunk(4, "t1", "m1", "Looking at "),
        chunk(5, "t1", "m1", "**the code**"),
        stored(
            6,
            "t1",
            json!({"toolCall": {"toolCallId": "c1", "title": "Run tests", "kind": "TOOL_KIND_EXECUTE",
            "status": "TOOL_CALL_STATUS_IN_PROGRESS", "rawInputJson": "{\"cmd\":\"cargo test\"}",
            "locations": [{"path": "src/lib.rs", "line": 3}]}}),
        ),
        stored(
            7,
            "t1",
            json!({"toolCallUpdate": {"toolCallId": "c1", "status": "TOOL_CALL_STATUS_COMPLETED",
            "content": {"items": [
                {"content": {"text": {"text": "ok <script>x</script>"}}},
                {"diff": {"path": "a.rs", "oldText": "old\nline", "newText": "new"}}]},
            "rawOutputJson": "{\"exit\":0}", "truncated": true}}),
        ),
        stored(
            8,
            "t1",
            json!({"plan": {"entries": [
            {"content": "write test", "priority": "PLAN_ENTRY_PRIORITY_HIGH", "status": "PLAN_ENTRY_STATUS_COMPLETED"},
            {"content": "fix", "status": "PLAN_ENTRY_STATUS_IN_PROGRESS"}]}}),
        ),
        stored(
            9,
            "t1",
            json!({"notice": {"level": "NOTICE_LEVEL_WARNING", "code": "workspace.diverged", "message": "branch diverged"}}),
        ),
        stored(
            10,
            "t1",
            json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN", "detail": "done"}}),
        ),
    ]
}

#[test]
fn system_message_authors_show_a_readable_name_never_the_reason() {
    for (reason, name) in [
        ("task.assigned", "Task assignment"),
        ("unknown.reason", "Dark Factory"),
    ] {
        let folder = fold(&[stored(
            1,
            "t1",
            json!({"userMessage": {
                "promptId": "p1",
                "author": {"system": {"reason": reason}},
                "content": [{"text": {"text": "System message"}}]
            }}),
        )]);

        let html = render_all(&folder);
        assert!(html.contains(name), "{html}");
        assert!(!html.contains(reason), "{html}");
    }
}

#[test]
fn renders_every_event_kind() {
    insta::assert_snapshot!(render_all(&fold(&every_kind())));
}

#[test]
fn tool_call_before_its_update_renders_the_collapsed_summary() {
    let folder = fold(&every_kind()[..6]);
    insta::assert_snapshot!(render_all(&folder));
}

#[test]
fn chunks_of_one_message_share_one_element_that_grows() {
    let mut folder = Folder::default();
    let first = folder.apply(&chunk(1, "t", "m1", "Hi"));
    let second = folder.apply(&chunk(2, "t", "m1", " there"));
    // The run divider comes first.
    let added = |index| Change { index, added: true };
    assert_eq!(first, [added(0), added(1)]);
    assert_eq!(
        second,
        [Change {
            index: 1,
            added: false
        }]
    );
    assert_eq!(folder.items().len(), 2);
    let html = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();
    assert!(
        html.contains(r#"id="item-1""#) && html.contains("Hi there"),
        "{html}"
    );
    assert_eq!(folder.last_id(), 2);
}

#[test]
fn a_message_that_streams_only_whitespace_has_no_bubble_until_real_text() {
    // D10: while an agent message streams only whitespace it has no bubble, a live delta does
    // not create one, and the bubble appears with the next save of the draft that holds text
    // which is not whitespace.
    let mut folder = Folder::default();
    let changes = folder.apply(&chunk(1, "t", "m1", "\n\n"));
    assert!(
        changes.is_empty(),
        "no item, not even the run divider: {changes:?}"
    );
    assert!(
        folder.items().is_empty(),
        "no bubble while only whitespace streams"
    );

    // A live delta for the message without a bubble is ignored, not a missed text.
    assert!(matches!(
        folder.inner.apply_delta(1, 2, " "),
        Delta::Ignored
    ));
    assert!(folder.items().is_empty(), "a delta creates no empty bubble");

    // The bubble appears with the next save of the draft that holds text which is not whitespace.
    let changes = folder.apply(&chunk(2, "t", "m1", "Done"));
    assert_eq!(
        changes,
        [
            Change {
                index: 0,
                added: true
            },
            Change {
                index: 1,
                added: true
            }
        ]
    );
    let html = render_all(&folder);
    assert_eq!(
        html.matches("data-author=\"agent\" class=").count(),
        1,
        "{html}"
    );
    assert!(html.contains("Done"), "{html}");
}

#[test]
fn a_delta_to_a_hidden_message_is_ignored_until_a_draft_with_text_adds_the_bubble() {
    // D10: a live delta to a message without a bubble is not shown; the bubble appears with
    // the next save of the draft that holds text which is not whitespace, and a later delta
    // grows that text without repeating it.
    let mut folder = Folder::default();
    let changes = folder.apply(&chunk(1, "t", "m1", "\n\n"));
    assert!(
        changes.is_empty(),
        "no item while only whitespace streams: {changes:?}"
    );

    // A delta with real text for the hidden message is ignored, not a missed text.
    assert!(matches!(
        folder.inner.apply_delta(1, 2, "Hi"),
        Delta::Ignored
    ));
    assert!(folder.items().is_empty(), "a delta creates no bubble");

    // The next save of the draft holds text: the bubble appears with the whole text.
    let changes = folder.apply(&chunk(2, "t", "m1", "Hi there"));
    assert!(
        changes.iter().any(|change| change.added),
        "the saved draft adds the bubble: {changes:?}"
    );
    let agent_text = |folder: &Folder| {
        folder
            .items()
            .iter()
            .find_map(|item| match &item.kind {
                ItemKind::Agent { text, .. } => Some(text.clone()),
                _ => None,
            })
            .expect("the agent bubble")
    };
    let text = agent_text(&folder);
    assert_eq!(text, "\n\nHi there");

    // A later delta applies at the offset the saved text ends at, without repeating it.
    assert!(matches!(
        folder.inner.apply_delta(1, text.len(), "!"),
        Delta::Applied(_)
    ));
    assert_eq!(agent_text(&folder), "\n\nHi there!");
}

#[test]
fn the_blank_rule_matches_the_rendered_text_of_every_block_kind() {
    // df-db's `content_is_blank` must agree with the rendering of the blocks (D10):
    // `blocks_text(..).trim()` is empty exactly when the message shows no bubble.
    let text = |text: &str| ContentBlock::text(text);
    let image = ContentBlock {
        kind: Some(content_block::Kind::Image(ImageContent {
            mime_type: "image/png".into(),
            data: None,
        })),
        hidden: false,
    };
    let link = ContentBlock {
        kind: Some(content_block::Kind::ResourceLink(ResourceLink {
            uri: "https://example.com".into(),
            name: "example".into(),
            ..Default::default()
        })),
        hidden: false,
    };
    let resource_text = |text: &str| ContentBlock {
        kind: Some(content_block::Kind::Resource(EmbeddedResource {
            uri: "https://example.com/a".into(),
            mime_type: "text/plain".into(),
            contents: Some(embedded_resource::Contents::Text(text.into())),
        })),
        hidden: false,
    };
    let resource_blob = ContentBlock {
        kind: Some(content_block::Kind::Resource(EmbeddedResource {
            uri: "https://example.com/a".into(),
            mime_type: "application/octet-stream".into(),
            contents: None,
        })),
        hidden: false,
    };
    let no_kind = ContentBlock {
        kind: None,
        hidden: false,
    };

    for blocks in [
        vec![],
        vec![text("  ")],
        vec![text("Hi")],
        vec![image.clone()],
        vec![link.clone()],
        vec![resource_text("  ")],
        vec![resource_text("Hi")],
        vec![resource_blob.clone()],
        vec![no_kind.clone()],
        vec![text("  "), image.clone()],
        vec![no_kind.clone(), text("  ")],
    ] {
        assert_eq!(
            df_db::transcript::content_is_blank(&blocks),
            blocks_text(&blocks).trim().is_empty(),
            "the blank rule and the rendering disagree on {blocks:?}"
        );
    }
}

#[test]
fn turn_end_completes_agent_messages_and_renders_markdown() {
    let mut folder = fold(&[chunk(1, "t", "m1", "**bold**")]);
    assert!(
        render_item(&folder.items()[1], Panel::Load(TASK_PAGE))
            .into_string()
            .contains("**bold**")
    );
    let changes = folder.apply(&stored(
        2,
        "t",
        json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}}),
    ));
    // The message is re-rendered; the turn end adds no item.
    assert_eq!(
        changes,
        [Change {
            index: 1,
            added: false
        }]
    );
    assert_eq!(folder.items().len(), 2);
    let done = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();
    assert!(done.contains("<strong>bold</strong>"), "{done}");
}

#[test]
fn a_turn_end_without_messages_changes_nothing() {
    let mut folder = Folder::default();
    let changes = folder.apply(&stored(
        1,
        "t",
        json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}}),
    ));
    assert!(changes.is_empty());
    assert!(folder.items().is_empty());
    assert_eq!(folder.last_id(), 1);
}

#[test]
fn html_in_agent_output_is_shown_literally() {
    let mut folder = fold(&[chunk(
        1,
        "t",
        "m1",
        "<script>alert(1)</script> and [x](javascript:alert(2))",
    )]);
    let streaming = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();
    folder.apply(&stored(
        2,
        "t",
        json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}}),
    ));
    let complete = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();
    for html in [&streaming, &complete] {
        assert!(!html.contains("<script>"), "{html}");
        assert!(
            html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "{html}"
        );
    }
    // Rendered Markdown does not link unsafe schemes.
    assert!(!complete.contains("href=\"javascript:"), "{complete}");
}

#[test]
fn tool_details_are_escaped() {
    let folder = fold(&every_kind()[..7]);
    let html = render_changed(&folder);
    assert!(!html.contains("<script>x"), "{html}");
    assert!(html.contains("ok &lt;script&gt;x&lt;/script&gt;"));
}

#[test]
fn update_of_an_unknown_tool_call_creates_it() {
    let mut folder = Folder::default();
    let changes = folder.apply(&stored(
        5,
        "t",
        json!({"toolCallUpdate": {"toolCallId": "x", "title": "late"}}),
    ));
    let added = |index| Change { index, added: true };
    assert_eq!(changes, [added(0), added(1)]);
}

#[test]
fn plan_updates_replace_the_plan_of_the_turn() {
    let plan = |id, text: &str| stored(id, "t", json!({"plan": {"entries": [{"content": text}]}}));
    let mut folder = Folder::default();
    folder.apply(&plan(1, "one"));
    let changes = folder.apply(&plan(2, "two"));
    assert_eq!(
        changes,
        [Change {
            index: 1,
            added: false
        }]
    );
    assert!(render_all(&folder).contains("two") && !render_all(&folder).contains("one"));
}

#[test]
fn undecodable_events_render_a_placeholder() {
    let folder = fold(&[stored_in_run(3, 1, None)]);
    assert!(render_all(&folder).contains("Unreadable transcript event"));
    assert_eq!(folder.last_id(), 3);
}

#[test]
fn runtime_ids_cannot_break_out_of_dom_ids() {
    let folder = fold(&[chunk(1, "t", "a b\"#<", "x")]);
    assert_eq!(folder.items()[1].dom_id, "item-1");
}

#[test]
#[cfg_attr(
    not(df_web_styles),
    ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
)]
fn a_long_code_line_stays_inside_a_block_that_scrolls_horizontally() {
    let long = "x".repeat(300);
    let mut folder = Folder::default();
    folder.apply(&chunk(1, "t1", "m1", &format!("```\n{long}\n```")));
    folder.apply(&stored(
        2,
        "t1",
        json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}}),
    ));
    let html = render_all(&folder);
    // The code is in a `pre` inside the Markdown body, not in the page flow ...
    let body = &html[html.find("md-body").expect("markdown body")..];
    let pre = &body[body.find("<pre class=\"hl-code\">").expect("pre block")..];
    assert!(pre[..pre.find("</pre>").unwrap()].contains(&long));
    // ... and the stylesheet makes exactly that block scroll.
    let css = crate::assets::app_css().expect("app.css is embedded");
    let rule = &css[css.find(".md-body pre{").expect("pre rule")..];
    assert!(rule[..rule.find('}').unwrap()].contains("overflow-x:auto"));
}

#[test]
fn an_item_of_an_earlier_run_that_shows_late_starts_no_divider() {
    let in_run = |run: i64, event: StoredEvent| StoredEvent {
        run_number: run,
        run_started_at: at(u32::try_from(run).unwrap() * 10),
        ..event
    };
    let mut folder = Folder::default();
    // A blank message of run 1 is hidden; run 2 shows its first item.
    folder.apply(&in_run(1, chunk(2, "t1", "m1", "\n\n")));
    folder.apply(&in_run(2, chunk(4, "t2", "m2", "two")));
    // The run 1 message gets text after run 2 started, then run 2 goes on.
    folder.apply(&in_run(1, chunk(2, "t1", "m1", "late")));
    folder.apply(&in_run(2, chunk(5, "t2", "m3", "three")));

    let ids: Vec<&str> = folder.items().iter().map(|i| i.dom_id.as_str()).collect();
    assert_eq!(ids, ["run-2", "item-4", "item-2", "item-5"]);
}

#[test]
fn each_run_starts_with_a_divider_before_its_first_item() {
    let in_run = |_id: i64, run: i64, event: StoredEvent| StoredEvent {
        run_number: run,
        run_started_at: at(u32::try_from(run).unwrap() * 10),
        ..event
    };
    let mut folder = Folder::default();
    // TurnStarted produces no item: the divider waits for the first one.
    let started = folder.apply(&in_run(1, 1, stored(1, "t1", json!({"turnStarted": {}}))));
    assert!(started.is_empty());
    folder.apply(&in_run(2, 1, chunk(2, "t1", "m1", "one")));
    folder.apply(&in_run(3, 1, chunk(3, "t1", "m1", " more")));
    let second = folder.apply(&in_run(4, 2, chunk(4, "t2", "m2", "two")));

    let ids: Vec<&str> = folder.items().iter().map(|i| i.dom_id.as_str()).collect();
    assert_eq!(ids, ["run-1", "item-2", "run-2", "item-4"]);
    assert_eq!(
        second
            .iter()
            .map(|c| (c.index, c.added))
            .collect::<Vec<_>>(),
        [(2, true), (3, true)]
    );
    let divider = render_item(&folder.items()[2], Panel::Load(TASK_PAGE)).into_string();
    assert!(
        divider.contains("Run #2 started") && divider.contains("10:20"),
        "{divider}"
    );
}

fn assignment(blocks: Value) -> StoredEvent {
    stored(
        2,
        "t",
        json!({"userMessage": {"promptId": "p1", "content": blocks}}),
    )
}

#[test]
fn hidden_blocks_are_left_out_and_an_all_hidden_message_is_skipped() {
    let mut folder = Folder::new("Linus");
    let changes = folder.apply(&assignment(json!([
        {"text": {"text": "Fix login"}},
        {"hidden": true, "text": {"text": "call set_task_title"}},
    ])));
    assert_eq!(changes.len(), 2, "run divider and message");
    let html = render_all(&folder);
    assert!(html.contains("Fix login"), "{html}");
    assert!(
        !html.contains("set_task_title") && !html.contains("Instruction"),
        "{html}"
    );

    let mut folder = Folder::new("Linus");
    let changes = folder.apply(&assignment(
        json!([{"hidden": true, "text": {"text": "secret"}}]),
    ));
    assert!(changes.is_empty());
    assert!(folder.items().is_empty());
}

#[test]
fn hidden_blocks_are_shown_muted_with_the_option() {
    let mut folder = Folder::new("Linus").with_hidden_blocks(true);
    folder.apply(&assignment(json!([
        {"text": {"text": "Fix login"}},
        {"hidden": true, "text": {"text": "call set_task_title"}},
    ])));
    let html = render_all(&folder);
    assert!(
        html.contains("Fix login") && html.contains("call set_task_title"),
        "{html}"
    );
    assert!(html.contains("Instruction for the agent"), "{html}");

    let mut folder = Folder::new("Linus").with_hidden_blocks(true);
    let changes = folder.apply(&assignment(
        json!([{"hidden": true, "text": {"text": "secret"}}]),
    ));
    assert_eq!(
        changes.len(),
        2,
        "an all-hidden message is rendered with the option"
    );
}

#[test]
fn agent_items_carry_the_persona_name_and_the_time_of_their_first_event() {
    let mut folder = Folder::new("Linus");
    folder.apply(&chunk(7, "t", "m1", "Hi"));
    folder.apply(&chunk(9, "t", "m1", " there"));
    let item = &folder.items()[1];
    assert_eq!(item.author, "Linus");
    assert_eq!(item.at, at(7));
    let html = render_item(item, Panel::Load(TASK_PAGE)).into_string();
    assert!(
        html.contains("Linus · <time") && html.contains(">10:07<"),
        "{html}"
    );
    // Without a name the bubble says "Agent".
    let mut anonymous = Folder::default();
    anonymous.apply(&chunk(1, "t", "m1", "Hi"));
    assert!(
        render_item(&anonymous.items()[1], Panel::Load(TASK_PAGE))
            .into_string()
            .contains("Agent · <time")
    );
}

#[test]
fn an_agent_message_shows_the_persona_as_display_name_handle_and_avatar() {
    let id = uuid::Uuid::from_u128(0x0192_a000_0000_7000_8000_0000_0000_0007);
    let mut folder = Folder::new(PersonaLabel {
        id: Some(id),
        display_name: "Code Reviewer".to_owned(),
        handle: "reviewer".to_owned(),
    });
    folder.apply(&chunk(7, "t", "m1", "Hi"));

    let html = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();

    assert!(
        html.contains("Code Reviewer <span class=\"text-faint\">@reviewer</span> · <time"),
        "{html}"
    );
    assert!(
        html.contains("aria-label=\"Code Reviewer\"")
            && html.contains(">CR<")
            && html.contains("size-8")
            && html.contains(&crate::components::persona_avatar::color_class(id)),
        "{html}"
    );
}

#[test]
fn tool_calls_sit_between_agent_messages_as_agent_items() {
    let mut folder = Folder::new("Linus");
    for event in every_kind().iter().take(7) {
        folder.apply(event);
    }
    let html = render_all(&folder);
    // Messages, the tool group and its row are `agent`, the board member's message `human`: CSS
    // groups them.
    assert_eq!(html.matches("data-author=\"agent\"").count(), 4, "{html}");
    assert_eq!(html.matches("data-author=\"human\"").count(), 1);
}

#[test]
#[cfg_attr(
    not(df_web_styles),
    ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
)]
fn agent_writes_twice_with_a_collapsed_tool_row_between_and_css_that_hides_the_first_avatar() {
    let mut folder = Folder::new("Linus");
    folder.apply(&chunk(1, "t", "m1", "first"));
    folder.apply(&stored(
        2,
        "t",
        json!({"toolCall": {"toolCallId": "c1", "title": "Run tests", "kind": "TOOL_KIND_EXECUTE"}}),
    ));
    folder.apply(&chunk(3, "t", "m2", "second"));

    let ids: Vec<&str> = folder.items().iter().map(|i| i.dom_id.as_str()).collect();
    assert_eq!(ids, ["run-1", "item-1", "item-2", "item-3"]);
    let tool = render_item(&folder.items()[2], Panel::Load(TASK_PAGE)).into_string();
    assert!(
        tool.starts_with("<details ") && !tool.contains(" open"),
        "{tool}"
    );
    for message in [1, 3] {
        let html = render_item(&folder.items()[message], Panel::Load(TASK_PAGE)).into_string();
        assert!(html.contains("data-author=\"agent\"") && html.contains("class=\"avatar "));
    }
    // The stylesheet hides an avatar when the next item is by the same author.
    let css = crate::assets::app_css().expect("app.css is embedded");
    assert!(css.contains(":has(+[data-author=agent]) .avatar"), "{css}");
}

#[test]
fn message_ids_restart_per_run_and_stay_separate_items() {
    let in_run = |id, run, text| {
        let event = json!({"schemaVersion": 1, "turnId": "turn_1", "agentMessageChunk": {"messageId": "msg-1", "content": {"text": {"text": text}}}});
        stored_in_run(
            id,
            run,
            Some(serde_json::from_value(event).expect("fixture decodes")),
        )
    };
    let folder = fold(&[in_run(1, 1, "first"), in_run(2, 2, "second")]);
    let texts: Vec<_> = folder
        .items()
        .iter()
        .filter_map(|i| match &i.kind {
            ItemKind::Agent { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["first", "second"]);
    let ids: std::collections::HashSet<_> = folder.items().iter().map(|i| &i.dom_id).collect();
    assert_eq!(ids.len(), folder.items().len(), "dom ids must be unique");
}

#[test]
fn a_card_goes_before_an_item_recorded_at_the_same_time() {
    assert!(card_goes_before(at(5), at(5)));
    assert!(card_goes_before(at(5), at(6)));
    assert!(!card_goes_before(at(6), at(5)));
}

/// A forge activity event as the control plane stores it (no turn).
fn forge(id: i64, activity: Value) -> StoredEvent {
    stored(id, "", json!({"forgeActivity": activity}))
}

fn pushed(verdict: &str, old: &str, reason: &str) -> Value {
    json!({"branchPushed": {"ref": "refs/heads/factory/task/DF-1", "oldSha": old,
        "newSha": "def5678901234567890123456789012345678901", "verdict": verdict, "reason": reason}})
}

const OLD: &str = "abc1234567890123456789012345678901234567";

fn forge_row(event: &StoredEvent) -> String {
    let folder = fold(std::slice::from_ref(event));
    // The run divider comes first.
    render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string()
}

#[test]
fn accepted_push_row_shows_the_branch_and_the_short_shas_with_the_commit_icon() {
    let html = forge_row(&forge(1, pushed("PUSH_VERDICT_ACCEPTED", OLD, "")));

    assert!(html.contains("id=\"item-1\""), "{html}");
    assert!(html.contains(&c_icon(Icon::GitCommit)), "{html}");
    assert!(
        html.contains("Pushed factory/task/DF-1 abc1234..def5678"),
        "{html}"
    );
    assert!(
        html.contains("text-accent-strong") && !html.contains("text-failed"),
        "{html}"
    );
}

#[test]
fn push_that_created_the_branch_shows_the_new_sha_alone() {
    let html = forge_row(&forge(
        1,
        pushed("PUSH_VERDICT_ACCEPTED", &"0".repeat(40), ""),
    ));

    assert!(html.contains("Pushed factory/task/DF-1 def5678"), "{html}");
    assert!(!html.contains(".."), "{html}");
}

#[test]
fn rejected_and_failed_pushes_are_tinted_as_errors_and_name_the_reason() {
    for verdict in ["PUSH_VERDICT_REJECTED", "PUSH_VERDICT_UPSTREAM_FAILED"] {
        let html = forge_row(&forge(1, pushed(verdict, OLD, "df:non-fast-forward")));

        assert!(html.contains(&c_icon(Icon::GitCommit)), "{html}");
        assert!(
            html.contains("Push to factory/task/DF-1 rejected df:non-fast-forward"),
            "{html}"
        );
        assert!(
            html.contains("text-failed") && !html.contains("text-accent-strong"),
            "{html}"
        );
    }
}

#[test]
fn pull_request_rows_have_their_own_icon_text_and_link() {
    let url = "https://git.example.org/o/r/pulls/12";
    let draft = forge_row(&forge(
        1,
        json!({"pullRequestOpened": {"number": "12", "url": url, "draft": true}}),
    ));
    assert!(draft.contains(&c_icon(Icon::PullRequestDraft)), "{draft}");
    assert!(draft.contains("Opened draft PR "), "{draft}");
    assert!(
        draft.contains(&format!("<a href=\"{url}\"")) && draft.contains(">#12</a>"),
        "{draft}"
    );

    let open = forge_row(&forge(
        1,
        json!({"pullRequestOpened": {"number": "12", "url": url}}),
    ));
    assert!(open.contains(&c_icon(Icon::PullRequest)), "{open}");
    assert!(open.contains("Opened PR "), "{open}");

    let ready = forge_row(&forge(
        1,
        json!({"pullRequestReady": {"number": "12", "url": url}}),
    ));
    assert!(ready.contains(&c_icon(Icon::PullRequest)), "{ready}");
    assert!(ready.contains(">#12</a> ready for review"), "{ready}");
    assert!(ready.contains("text-accent-strong"), "{ready}");
}

#[test]
fn a_pull_request_url_that_is_not_http_is_shown_without_a_link() {
    let html = forge_row(&forge(
        1,
        json!({"pullRequestReady": {"number": "12", "url": "javascript:alert(1)"}}),
    ));

    assert!(html.contains("#12 ready for review"), "{html}");
    assert!(
        !html.contains("<a ") && !html.contains("javascript"),
        "{html}"
    );
}

#[test]
fn forge_rows_share_divider_lines_with_tool_and_notice_rows() {
    let html = forge_row(&forge(1, pushed("PUSH_VERDICT_ACCEPTED", OLD, "")));

    assert!(html.contains("data-system"), "{html}");
}

#[test]
fn forge_rows_sit_in_order_between_the_agent_messages() {
    let folder = fold(&[
        chunk(1, "t1", "m1", "before"),
        forge(2, pushed("PUSH_VERDICT_ACCEPTED", OLD, "")),
        chunk(3, "t2", "m2", "after"),
    ]);

    let ids: Vec<&str> = folder.items().iter().map(|i| i.dom_id.as_str()).collect();
    assert_eq!(ids, ["run-1", "item-1", "item-2", "item-3"]);
}

fn c_icon(glyph: Icon) -> String {
    crate::components::icon(glyph).into_string()
}

#[test]
fn code_is_highlighted_only_after_the_turn_ends() {
    let mut folder = fold(&[chunk(1, "t", "m1", "```rust\nlet x = 1;\n```")]);
    let streaming = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();
    assert!(!streaming.contains("hl-"), "{streaming}");
    folder.apply(&stored(
        2,
        "t",
        json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}}),
    ));
    let complete = render_item(&folder.items()[1], Panel::Load(TASK_PAGE)).into_string();
    assert!(complete.contains("hl-keyword"), "{complete}");
}

#[test]
fn an_interrupted_turn_ends_with_the_row_naming_who_interrupted() {
    let folder = fold(&[
        chunk(1, "t1", "m1", "working"),
        stored(
            2,
            "t1",
            json!({"turnEnded": {"stopReason": "STOP_REASON_CANCELLED",
                "detail": "Interrupted by Peter Kurfer", "interruptedBy": "Peter Kurfer"}}),
        ),
        chunk(3, "t2", "m2", "next turn"),
    ]);

    let ids: Vec<&str> = folder.items().iter().map(|i| i.dom_id.as_str()).collect();
    assert_eq!(ids, ["run-1", "item-1", "item-2", "item-3"]);
    let row = render_item(&folder.items()[2], Panel::Load(TASK_PAGE)).into_string();
    assert!(row.contains("Interrupted by Peter Kurfer"), "{row}");
    assert!(row.contains("data-system"), "{row}");
}

#[test]
fn a_turn_that_was_not_interrupted_adds_no_row() {
    let folder = fold(&[
        chunk(1, "t1", "m1", "working"),
        stored(
            2,
            "t1",
            json!({"turnEnded": {"stopReason": "STOP_REASON_CANCELLED"}}),
        ),
    ]);

    assert_eq!(folder.items().len(), 2);
}

/// An artifact-written event as the control plane stores it (no turn).
fn artifact_written(id: i64, name: &str, mime_type: &str) -> StoredEvent {
    stored(
        id,
        "",
        json!({"factoryActivity": {"artifactWritten": {
            "name": name, "kind": "ARTIFACT_KIND_TEXT", "mimeType": mime_type, "size": "12"}}}),
    )
}

#[test]
fn a_memory_loaded_event_is_an_activity_row_with_the_counts_and_a_link_to_the_runs_memory_section()
{
    let folder = fold(&[stored(
        1,
        "",
        json!({"factoryActivity": {"memoryLoaded": {"pinned": 1, "indexed": 37}}}),
    )]);

    let html = render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string();

    assert!(html.contains("id=\"item-1\""), "{html}");
    assert!(
        html.contains("Memory loaded: 1 pinned, 37 in index"),
        "{html}"
    );
    assert!(html.contains("href=\"#run-memory-1\""), "{html}");
    assert!(html.contains(">Show in run #1<"), "{html}");
    assert!(html.contains("data-memory-loaded"), "{html}");
    assert!(
        !html.contains("data-author=\"user\""),
        "not a message: {html}"
    );
    assert!(!html.contains("left out"), "{html}");
}

#[test]
fn a_memory_loaded_event_names_the_memories_left_out_of_the_block() {
    let folder = fold(&[stored(
        1,
        "",
        json!({"factoryActivity": {"memoryLoaded": {"pinned": 2, "indexed": 40, "leftOut": 4}}}),
    )]);

    let html = render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string();

    assert!(
        html.contains("Memory loaded: 2 pinned, 40 in index, 4 left out"),
        "{html}"
    );
}

#[test]
fn the_memory_loaded_row_follows_the_run_separator_and_comes_before_the_first_message() {
    let folder = fold(&[
        stored(
            1,
            "",
            json!({"factoryActivity": {"memoryLoaded": {"pinned": 1, "indexed": 2}}}),
        ),
        stored(
            2,
            "t1",
            json!({"userMessage": {"promptId": "p1",
            "author": {"human": {"userId": "u1", "displayName": "Peter"}},
            "content": [{"text": {"text": "go"}}]}}),
        ),
    ]);

    let kinds: Vec<&str> = folder
        .items()
        .iter()
        .map(|item| match item.kind {
            ItemKind::RunStart { .. } => "run",
            ItemKind::MemoryLoaded { .. } => "memory",
            ItemKind::User { .. } => "user",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["run", "memory", "user"]);
}

#[test]
fn an_artifact_written_event_renders_the_artifact_row_with_the_label_of_its_mime_type() {
    let folder = fold(&[artifact_written(1, "findings.md", "text/markdown")]);

    let html = render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string();

    assert!(html.contains("id=\"item-1\""), "{html}");
    assert!(
        html.contains("data-artifact-written=\"findings.md\""),
        "{html}"
    );
    assert!(
        html.contains("x-on:click=\"open('findings.md')\""),
        "{html}"
    );
    assert!(html.contains("\u{b7} Markdown"), "{html}");
}

#[test]
fn an_artifact_written_event_of_an_unknown_kind_renders_as_a_text_row() {
    let folder = fold(&[stored(
        1,
        "",
        json!({"factoryActivity": {"artifactWritten": {
            "name": "notes.txt", "kind": "ARTIFACT_KIND_UNSPECIFIED", "mimeType": "text/plain"}}}),
    )]);

    let html = render_item(folder.items().last().unwrap(), Panel::Load(TASK_PAGE)).into_string();

    assert!(
        html.contains("data-artifact-written=\"notes.txt\""),
        "{html}"
    );
    assert!(!html.contains("<circle"), "{html}");
}

#[test]
fn an_artifact_written_event_with_an_invalid_name_adds_no_row() {
    let folder = fold(&[artifact_written(1, "x');alert(1);('", "text/markdown")]);

    assert!(
        folder
            .items()
            .iter()
            .all(|i| !matches!(i.kind, ItemKind::ArtifactWritten(_)))
    );
}

/// The `write_artifact` call as Claude Code and `OpenCode` (inside its `execute` tool) report it.
fn write_artifact_harness_calls() -> [(&'static str, String); 2] {
    [
        (
            "mcp__factory__write_artifact",
            json!({"name": "findings.md", "content": "x"}).to_string(),
        ),
        (
            "execute",
            json!({"code": "await tools.factory.write_artifact({name: 'findings.md'})"})
                .to_string(),
        ),
    ]
}

fn write_artifact_tool_call(title: &str, input: &str, status: &str) -> StoredEvent {
    stored(
        1,
        "t1",
        json!({"toolCall": {"toolCallId": "c1", "title": title, "kind": "TOOL_KIND_OTHER",
            "status": status, "rawInputJson": input}}),
    )
}

#[test]
fn a_failed_write_artifact_call_shows_only_its_tool_row() {
    for (title, input) in write_artifact_harness_calls() {
        let html = render_all(&fold(&[write_artifact_tool_call(
            title,
            &input,
            "TOOL_CALL_STATUS_FAILED",
        )]));

        assert!(html.contains(title), "{html}");
        assert!(!html.contains("data-artifact-written"), "{html}");
    }
}

#[test]
fn write_artifact_tool_calls_of_every_harness_keep_their_tool_row_above_the_artifact_row() {
    for (title, input) in write_artifact_harness_calls() {
        let written = render_all(&fold(&[
            write_artifact_tool_call(title, &input, "TOOL_CALL_STATUS_COMPLETED"),
            artifact_written(2, "findings.md", "text/markdown"),
        ]));
        let tool_at = written.find(title).expect("tool row");
        let artifact_at = written
            .find("data-artifact-written=\"findings.md\"")
            .expect("artifact row");
        assert!(tool_at < artifact_at, "{written}");
        assert!(written.contains("\u{b7} Markdown"), "{written}");
    }
}

const COMPLETED: &str = "TOOL_CALL_STATUS_COMPLETED";

fn tool_call_with_origin(title: &str, origin: &str) -> StoredEvent {
    stored(
        1,
        "t1",
        json!({"toolCall": {"toolCallId": "c1", "title": title, "kind": "TOOL_KIND_OTHER",
            "status": COMPLETED, "origin": origin}}),
    )
}

#[test]
fn a_factory_tool_titled_mcp_factory_ask_question_reads_factory_ask_question() {
    let html = render_all(&fold(&[tool_call_with_origin(
        "mcp_factory.ask_question",
        "TOOL_ORIGIN_FACTORY",
    )]));
    assert!(html.contains("factory: ask_question"), "{html}");
    assert!(!html.contains("mcp_factory.ask_question"), "{html}");
}

#[test]
fn a_factory_tool_titled_factory_ask_question_keeps_that_title() {
    let html = render_all(&fold(&[tool_call_with_origin(
        "factory: ask_question",
        "TOOL_ORIGIN_FACTORY",
    )]));
    assert!(html.contains("factory: ask_question"), "{html}");
    assert!(!html.contains("factory: factory"), "{html}");
}

#[test]
fn a_harness_tool_of_another_mcp_server_keeps_its_title() {
    let html = render_all(&fold(&[tool_call_with_origin(
        "mcp_ext.kaneo_search",
        "TOOL_ORIGIN_HARNESS",
    )]));
    assert!(html.contains("mcp_ext.kaneo_search"), "{html}");
    assert!(!html.contains("factory:"), "{html}");
}

/// A `create_task` call that arrives as a factory tool (origin `FACTORY`, Vibe's raw title)
/// keeps the delegation row's own title: the normalized `factory: create_task` must not
/// replace it (spec `task-ui`, "Factory tool call titles alike for every harness").
#[test]
fn a_factory_create_task_call_from_vibe_shows_the_delegation_title() {
    let html = render_all(&fold(&[
        stored(
            1,
            "t1",
            json!({"toolCall": {"toolCallId": "c1", "title": "mcp_factory.create_task",
                "kind": "TOOL_KIND_OTHER", "status": COMPLETED, "origin": "TOOL_ORIGIN_FACTORY",
                "rawInputJson": json!({"persona": "Linus", "title": "Implement dependencies",
                    "prompt": "Do it."}).to_string()}}),
        ),
        stored(
            2,
            "t1",
            json!({"toolCallUpdate": {"toolCallId": "c1", "rawOutputJson":
                json!("Created DF-20 with status queued. End your turn.").to_string()}}),
        ),
    ]));
    assert!(
        html.contains("Created DF-20 · Implement dependencies · Linus"),
        "{html}"
    );
    assert!(!html.contains("factory: create_task"), "{html}");
    assert!(!html.contains("mcp_factory.create_task"), "{html}");
}

mod groups;
mod interrupted;
mod render_spans;
mod tool_output;
mod webhook_rows;
