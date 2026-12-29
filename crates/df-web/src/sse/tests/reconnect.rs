//! Stream tests of a page that reconnects with a cursor (design D5): what changed since the
//! cursor arrives once and in order, as a new item or as a morph of the element the page has.

use super::*;

#[tokio::test]
async fn replay_after_an_id_has_no_gaps_and_no_duplicates() {
    let f = fixture().await;
    let e1 = f
        .add(
            1,
            "t1",
            json!({"userMessage": {"promptId": "p", "content": [{"text": {"text": "go"}}]}}),
        )
        .await;
    let e2 = f.add(2, "t1", chunk("m1", "A")).await;
    let seen = format!("r{}", f.revision(e2).await);
    f.add(3, "t1", chunk("m1", "B")).await;
    let e4 = f
        .add(
            4,
            "t1",
            json!({"toolCall": {"toolCallId": "c1", "title": "Run tests"}}),
        )
        .await;
    let e5 = f.add(5, "t1", ended()).await;

    let mut sse = f.events(&format!("/tasks/DF-1/events?after={seen}")).await;
    let frame = sse.next().await;
    assert_eq!(frame.id, Some(f.newest().await));
    // What changed after the cursor arrives once. The message that grew is morphed in place,
    // already as Markdown.
    assert!(
        frame
            .data
            .contains(&format!("hx-target=\"#item-{e2}\" hx-swap=\"outerMorph\"")),
        "{}",
        frame.data
    );
    assert!(frame.data.contains("<p>AB</p>"), "{}", frame.data);
    assert_eq!(frame.data.matches(&format!("id=\"item-{e4}\"")).count(), 1);
    // The turn end is no row.
    assert_eq!(frame.data.matches(&format!("id=\"item-{e5}\"")).count(), 0);
    assert!(
        frame
            .data
            .contains(r##"hx-target="#transcript" hx-swap="beforeend""##)
    );
    // Nothing from before the cursor is sent again.
    assert!(!frame.data.contains(&format!("id=\"item-{e1}\"")));

    // A new item is delivered next, once.
    let e6 = f.add(6, "t2", chunk("m2", "C")).await;
    let next = sse.next().await;
    assert_eq!(next.id, Some(f.newest().await));
    assert_eq!(next.data.matches(&format!("id=\"item-{e6}\"")).count(), 1);
    assert!(
        !next.data.contains(&format!("id=\"item-{e2}\""))
            && !next.data.contains(&format!("id=\"item-{e4}\""))
    );
}

#[tokio::test]
async fn a_phone_that_reconnects_gets_the_items_of_its_minute_once_and_in_order() {
    let f = fixture().await;
    let e1 = f.add(1, "t1", chunk("m1", "before")).await;
    f.add(2, "t1", ended()).await;
    let seen = f.newest().await;
    // The minute the phone was away.
    let e3 = f.add(3, "t2", chunk("m2", "first away")).await;
    f.add(4, "t2", ended()).await;
    let e5 = f.add(5, "t3", chunk("m3", "second away")).await;

    let request = Request::get("/tasks/DF-1/events")
        .header(header::COOKIE, &f.cookie)
        .header("Last-Event-ID", seen)
        .body(Body::empty())
        .unwrap();
    let frame = SseReader::new(f.app.send(request).await).next().await;

    let at = |id: i64| frame.data.find(&format!("id=\"item-{id}\""));
    assert_eq!(frame.data.matches(&format!("id=\"item-{e3}\"")).count(), 1);
    assert_eq!(frame.data.matches(&format!("id=\"item-{e5}\"")).count(), 1);
    assert!(at(e3) < at(e5), "{}", frame.data);
    assert_eq!(at(e1), None, "{}", frame.data);
    assert_eq!(frame.id, Some(f.newest().await));
}

#[tokio::test]
async fn a_tool_call_finished_while_the_page_was_away_shows_completed_after_the_reconnect() {
    let f = fixture().await;
    let call = f
        .add(
            1,
            "t1",
            json!({"toolCall": {"toolCallId": "c1", "title": "Run tests", "status": "TOOL_CALL_STATUS_IN_PROGRESS"}}),
        )
        .await;
    let seen = f.newest().await;
    f.add(
        2,
        "t1",
        json!({"toolCallUpdate": {"toolCallId": "c1", "status": "TOOL_CALL_STATUS_COMPLETED"}}),
    )
    .await;

    let frame = f
        .events(&format!("/tasks/DF-1/events?after={seen}"))
        .await
        .next()
        .await;

    assert!(
        frame.data.contains(&format!(
            "hx-target=\"#item-{call}\" hx-swap=\"outerMorph\""
        )),
        "{}",
        frame.data
    );
    assert!(frame.data.contains("completed"), "{}", frame.data);
    assert!(!frame.data.contains("in progress"), "{}", frame.data);
}

#[tokio::test]
async fn a_blank_message_that_gets_text_while_the_page_is_away_arrives_as_a_new_item_on_the_reconnect()
 {
    let f = fixture().await;
    // The message streams only whitespace, so the page has no element for it.
    let blank = f.add(1, "t1", chunk("m1", "\n\n")).await;
    let seen = format!("r{}", f.revision(blank).await);
    // While the page is away, the next save of the draft holds text.
    f.add(2, "t1", chunk("m1", "Hi there")).await;

    let frame = f
        .events(&format!("/tasks/DF-1/events?after={seen}"))
        .await
        .next()
        .await;

    // The page never got the element, so the message arrives as a new item, not as a morph of
    // an element it does not have (D10).
    assert!(
        frame
            .data
            .contains(r##"hx-target="#transcript" hx-swap="beforeend""##),
        "{}",
        frame.data
    );
    assert!(
        frame.data.contains(&format!("id=\"item-{blank}\"")),
        "{}",
        frame.data
    );
    assert!(frame.data.contains("Hi there"), "{}", frame.data);
    assert!(
        !frame.data.contains(&format!(
            "hx-target=\"#item-{blank}\" hx-swap=\"outerMorph\""
        )),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_message_that_was_visible_when_the_page_left_is_morphed_not_appended_on_the_reconnect() {
    let f = fixture().await;
    // The message starts with whitespace and then gets text: the page saw the bubble appear.
    f.add(1, "t1", chunk("m1", "\n\n")).await;
    let message = f.add(2, "t1", chunk("m1", "Hi")).await;
    let seen = format!("r{}", f.revision(message).await);
    // While the page is away, the draft grows again.
    f.add(3, "t1", chunk("m1", " there")).await;

    let frame = f
        .events(&format!("/tasks/DF-1/events?after={seen}"))
        .await
        .next()
        .await;

    // The page has the element: the changed message is morphed in place, not appended again.
    assert!(
        frame.data.contains(&format!(
            "hx-target=\"#item-{message}\" hx-swap=\"outerMorph\""
        )),
        "{}",
        frame.data
    );
    assert!(frame.data.contains("Hi there"), "{}", frame.data);
    assert_eq!(
        frame
            .data
            .matches(&format!("id=\"item-{message}\""))
            .count(),
        1,
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn reconnect_without_new_events_only_refreshes_the_regions() {
    let f = fixture().await;
    f.add(1, "t1", chunk("m1", "one")).await;
    let after = f.newest().await;
    let mut sse = f.events(&format!("/tasks/DF-1/events?after={after}")).await;
    let frame = sse.next().await;
    assert_eq!(frame.id, None);
    for region in ["#task-head", "#task-details", "#runs", "#pending"] {
        assert!(
            frame.data.contains(&format!("hx-target=\"{region}\"")),
            "{region}"
        );
    }
    assert!(!frame.data.contains("#transcript"));
}

/// Appends a forge activity of the run as the control plane does; returns the id of its item.
async fn add_forge_activity(f: &Fixture, source_key: &str, number: u64) -> i64 {
    use df_proto::transcript::v1::{ForgeActivity, PullRequestOpened, forge_activity};

    let event = df_db::transcript::forge_event(ForgeActivity {
        kind: Some(forge_activity::Kind::PullRequestOpened(PullRequestOpened {
            number,
            url: format!("https://forge.example.test/o/r/pulls/{number}"),
            draft: true,
        })),
    });
    let mut tx = f.app.pool.begin().await.unwrap();
    let lock =
        df_db::transcript::lock_run_and_task(&mut tx, df_core::RunId::from_uuid(f.run), f.task)
            .await
            .unwrap();
    let mut writer = df_db::transcript::ItemWriter::new(&lock);
    let id = writer
        .append_control(&mut tx, source_key, &event)
        .await
        .unwrap()
        .unwrap();
    writer.finish(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    id
}

#[tokio::test]
async fn a_run_divider_the_page_has_is_not_appended_again_on_the_reconnect() {
    let f = fixture().await;
    // The run starts with a message that streams only whitespace: the page has no element for
    // it, and the run divider goes with the next visible item.
    let blank = f.add(1, "t1", chunk("m1", "\n\n")).await;
    // A forge activity of the same run is shown with the divider.
    let activity = add_forge_activity(&f, "pr-opened:12", 12).await;
    let seen = format!("r{}", f.revision(activity).await);
    // While the page is away, the message gets text: its created_revision moves past the cursor.
    f.add(2, "t1", chunk("m1", "Hi")).await;

    let frame = f
        .events(&format!("/tasks/DF-1/events?after={seen}"))
        .await
        .next()
        .await;

    // The message arrives as a new item; the divider the page already has is not appended again.
    assert!(
        frame.data.contains(&format!("id=\"item-{blank}\"")),
        "{}",
        frame.data
    );
    assert!(frame.data.contains("Hi"), "{}", frame.data);
    assert_eq!(
        frame.data.matches("id=\"run-1\"").count(),
        0,
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_run_whose_only_visible_item_is_new_brings_its_divider_on_the_reconnect() {
    let f = fixture().await;
    // The run's only item streams whitespace, then gets text while the page is away.
    let blank = f.add(1, "t1", chunk("m1", "\n\n")).await;
    let seen = format!("r{}", f.revision(blank).await);
    f.add(2, "t1", chunk("m1", "Hi")).await;

    let frame = f
        .events(&format!("/tasks/DF-1/events?after={seen}"))
        .await
        .next()
        .await;

    // The page has no visible item of the run, so the divider comes with the message.
    assert!(frame.data.contains("id=\"run-1\""), "{}", frame.data);
    assert!(
        frame.data.contains(&format!("id=\"item-{blank}\"")),
        "{}",
        frame.data
    );
}
