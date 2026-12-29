use std::collections::HashMap;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, header};
use df_core::{TaskId, TaskStatus};
use serde_json::json;

use crate::testkit::{
    Seed, SseReader, TestApp, add_event, chunk, insert_run, new_subtask, new_task, row, seed,
};

mod lazy_content;

/// Deadline for updates that a notification triggers; it must stay well below the poll, which
/// would otherwise mask a missing notification arm.
const LIVE: Duration = Duration::from_secs(1);
const _: () = assert!(LIVE.as_millis() * 2 <= super::POLL.as_millis());

struct Fixture {
    app: TestApp,
    cookie: String,
    seed: Seed,
    task: TaskId,
    run: uuid::Uuid,
}

async fn fixture() -> Fixture {
    fixture_with(TestApp::new().await).await
}

async fn fixture_with(app: TestApp) -> Fixture {
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await.id;
    let run = insert_run(&app.pool, task, 1, "running").await;
    Fixture {
        app,
        cookie,
        seed,
        task,
        run,
    }
}

impl Fixture {
    async fn events(&self, uri: &str) -> SseReader {
        SseReader::new(self.app.get(uri, &self.cookie).await)
    }

    /// Queues a message of a board member.
    async fn queue(&self, text: &str) -> df_core::PromptId {
        let content = vec![df_proto::transcript::v1::ContentBlock::text(text)];
        let (actor, _) = crate::testkit::actor();
        df_db::queue_message(&self.app.pool, self.task, actor, content)
            .await
            .unwrap()
            .id
    }

    async fn human_messages(&self) -> Vec<df_db::TaskMessageRow> {
        let all = df_db::list_undelivered_messages(&self.app.pool, self.task)
            .await
            .unwrap();
        all.into_iter()
            .filter(|m| matches!(m.author, df_core::Principal::Human { .. }))
            .collect()
    }

    /// Stores the event and returns the id of the item it created or changed.
    async fn add(&self, seq: i64, turn: &str, body: serde_json::Value) -> i64 {
        add_event(&self.app.pool, self.task, self.run, seq, turn, body).await
    }

    /// The revision of the item `id` now.
    async fn revision(&self, id: i64) -> i64 {
        sqlx::query_scalar("SELECT revision FROM transcript_items WHERE id = $1")
            .bind(id)
            .fetch_one(&self.app.pool)
            .await
            .unwrap()
    }

    /// The SSE id of the newest change of the task's transcript.
    async fn newest(&self) -> String {
        let revision: i64 =
            sqlx::query_scalar("SELECT max(revision) FROM transcript_items WHERE task_id = $1")
                .bind(self.task.as_uuid())
                .fetch_one(&self.app.pool)
                .await
                .unwrap();
        format!("r{revision}")
    }
}

fn ended() -> serde_json::Value {
    json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}})
}

#[tokio::test]
async fn hidden_blocks_are_labelled_in_the_stream_only_with_the_option() {
    for (app, shown) in [
        (TestApp::with_hidden_blocks().await, true),
        (TestApp::new().await, false),
    ] {
        let f = fixture_with(app).await;
        f.add(
            1,
            "t1",
            json!({"userMessage": {"promptId": "p", "content": [
                {"text": {"text": "Fix login"}},
                {"hidden": true, "text": {"text": "call set_task_title"}},
            ]}}),
        )
        .await;
        let frame = f.events("/tasks/DF-1/events").await.next().await;
        assert!(frame.data.contains("Fix login"), "{}", frame.data);
        assert_eq!(
            frame.data.contains("Instruction for the agent"),
            shown,
            "{}",
            frame.data
        );
        assert_eq!(
            frame.data.contains("call set_task_title"),
            shown,
            "{}",
            frame.data
        );
    }
}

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
async fn a_page_from_before_the_upgrade_gets_the_whole_transcript_once_and_then_follows_live() {
    let f = fixture().await;
    let e1 = f.add(1, "t1", chunk("m1", "old one")).await;
    f.add(2, "t1", ended()).await;
    // The id of an event of the former `transcript_events`: no `r` in front.
    let mut sse = f.events("/tasks/DF-1/events?after=7").await;

    let first = sse.next().await;
    assert!(
        first
            .data
            .contains(r##"hx-target="#transcript" hx-swap="outerMorph""##),
        "{}",
        first.data
    );
    assert_eq!(first.data.matches(&format!("id=\"item-{e1}\"")).count(), 1);
    assert_eq!(first.id, Some(f.newest().await));

    let e3 = f.add(3, "t2", chunk("m2", "new one")).await;
    let next = sse.next_within(LIVE).await;
    assert!(
        next.data
            .contains(r##"hx-target="#transcript" hx-swap="beforeend""##)
            && next.data.contains(&format!("id=\"item-{e3}\""))
            && !next.data.contains(&format!("id=\"item-{e1}\"")),
        "{}",
        next.data
    );
}

/// Publishes the live text `delta` of item `id` that follows the first `offset` bytes.
async fn publish_delta(f: &Fixture, id: i64, offset: usize, delta: &str) {
    df_db::notify::publish_delta(
        &f.app.pool,
        &df_db::notify::TranscriptDelta {
            task_id: f.task,
            item_id: id,
            offset,
            delta: delta.to_owned(),
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_streaming_message_grows_from_live_text_before_its_draft_is_written() {
    let f = fixture().await;
    let message = f.add(1, "t1", chunk("m1", "Hello")).await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    assert!(sse.next().await.data.contains("Hello"));

    publish_delta(&f, message, "Hello".len(), ", world").await;
    let frame = sse.next_within(LIVE).await;

    assert!(frame.data.contains("Hello, world"), "{}", frame.data);
    assert_eq!(frame.id, Some(f.newest().await), "a delta moves no cursor");
}

#[tokio::test]
async fn a_viewer_on_another_replica_sees_the_live_text_grow() {
    let f = fixture().await;
    // The second replica shares the database and the sessions and has its own listeners.
    let other = TestApp::replica_of(&f.app).await;
    let message = f.add(1, "t1", chunk("m1", "Hello")).await;
    let mut here = f.events("/tasks/DF-1/events?after=r0").await;
    let mut there = SseReader::new(other.get("/tasks/DF-1/events?after=r0", &f.cookie).await);
    assert!(here.next().await.data.contains("Hello"));
    assert!(there.next().await.data.contains("Hello"));

    // What the session does: the live text first, then the draft write that contains it.
    publish_delta(&f, message, "Hello".len(), ", world").await;
    f.add(2, "t1", chunk("m1", ", world")).await;

    for stream in [&mut here, &mut there] {
        let frame = stream.next_within(LIVE).await;
        assert!(frame.data.contains("Hello, world"), "{}", frame.data);
        assert_eq!(frame.data.matches("Hello, world").count(), 1);
    }
}

#[tokio::test]
async fn text_missed_on_this_replica_shows_within_a_second_without_a_repeat() {
    let f = fixture().await;
    let message = f.add(1, "t1", chunk("m1", "AB")).await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    assert!(sse.next().await.data.contains("AB"));

    // The delta of "C" got lost; the one of "D" skips it. The draft does not contain either yet.
    publish_delta(&f, message, 3, "D").await;
    assert!(tokio::time::timeout(LIVE, sse.next()).await.is_err());

    // The draft write that contains both arrives.
    f.add(2, "t1", chunk("m1", "CD")).await;
    let frame = sse.next_within(LIVE).await;
    assert!(frame.data.contains("ABCD"), "{}", frame.data);
    assert_eq!(frame.data.matches("ABCD").count(), 1, "{}", frame.data);
}

#[tokio::test]
async fn a_draft_write_behind_the_shown_text_does_not_move_the_text_back() {
    let f = fixture().await;
    let message = f.add(1, "t1", chunk("m1", "AB")).await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    assert!(sse.next().await.data.contains("AB"));
    publish_delta(&f, message, 2, "CD").await;
    assert!(sse.next_within(LIVE).await.data.contains("ABCD"));

    // A draft write that holds only "AB": a new revision, nothing else changed.
    sqlx::query(
        "UPDATE transcript_items SET revision = nextval('transcript_item_revisions') WHERE id = $1",
    )
    .bind(message)
    .execute(&f.app.pool)
    .await
    .unwrap();
    df_db::publish(
        &f.app.pool,
        &df_db::Notification::TranscriptItem {
            task_id: f.task,
            revision: f.newest().await.trim_start_matches('r').parse().unwrap(),
        },
    )
    .await
    .unwrap();
    // The text on the page is not sent again.
    assert!(
        tokio::time::timeout(LIVE, async {
            loop {
                let frame = sse.next().await;
                if frame.data.contains(&format!("id=\"item-{message}\"")) {
                    return frame;
                }
            }
        })
        .await
        .is_err()
    );

    // The text goes on from what the page shows.
    publish_delta(&f, message, 4, "E").await;
    let frame = sse.next_within(LIVE).await;
    assert!(frame.data.contains("ABCDE"), "{}", frame.data);
    assert_eq!(frame.data.matches("ABCDE").count(), 1);
}

fn tool(call: &str) -> serde_json::Value {
    json!({"toolCall": {"toolCallId": call, "title": format!("Call {call}")}})
}

#[tokio::test]
async fn consecutive_tool_calls_grow_one_group_by_appending_and_morphing_its_head() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events").await;

    // The first call arrives as a group of one: the wrapper with a hidden head.
    let e1 = f.add(1, "t1", tool("c1")).await;
    let first = sse.next_within(LIVE).await;
    assert!(
        first
            .data
            .contains(r##"hx-target="#transcript" hx-swap="beforeend""##)
            && first.data.contains(&format!("id=\"grp-item-{e1}\""))
            && first.data.contains("data-single"),
        "{}",
        first.data
    );

    // The second only appends to the items and morphs the head; the wrapper stays untouched.
    let e2 = f.add(2, "t1", tool("c2")).await;
    let second = sse.next_within(LIVE).await;
    assert!(
        second.data.contains(&format!(
            "hx-target=\"#grp-item-{e1}-items\" hx-swap=\"beforeend\""
        )) && second.data.contains(&format!("id=\"item-{e2}\"")),
        "{}",
        second.data
    );
    assert!(
        second.data.contains(&format!(
            "hx-target=\"#grp-item-{e1}-head\" hx-swap=\"outerMorph\""
        )) && second.data.contains("2 tool calls")
            && !second.data.contains("data-single"),
        "{}",
        second.data
    );
    assert!(
        !second
            .data
            .contains(&format!("hx-target=\"#grp-item-{e1}\"")),
        "the wrapper is never targeted: {}",
        second.data
    );

    f.add(3, "t1", tool("c3")).await;
    let third = sse.next_within(LIVE).await;
    assert!(third.data.contains("3 tool calls"), "{}", third.data);
    assert_eq!(third.data.matches("data-tool-group").count(), 0);
}

#[tokio::test]
async fn a_failed_call_updates_the_group_head() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events").await;
    f.add(1, "t1", tool("c1")).await;
    sse.next_within(LIVE).await;
    let e2 = f.add(2, "t1", tool("c2")).await;
    sse.next_within(LIVE).await;

    f.add(
        3,
        "t1",
        json!({"toolCallUpdate": {"toolCallId": "c2", "status": "TOOL_CALL_STATUS_FAILED"}}),
    )
    .await;
    let frame = sse.next_within(LIVE).await;

    assert!(
        frame
            .data
            .contains(&format!("hx-target=\"#item-{e2}\" hx-swap=\"outerMorph\"")),
        "{}",
        frame.data
    );
    assert!(
        frame.data.contains("-head\" hx-swap=\"outerMorph\"") && frame.data.contains("1 failed"),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_streak_stored_before_the_stream_starts_arrives_as_one_group() {
    let f = fixture().await;
    let e1 = f.add(1, "t1", tool("c1")).await;
    f.add(2, "t1", tool("c2")).await;
    f.add(3, "t1", tool("c3")).await;

    let frame = f.events("/tasks/DF-1/events?after=r0").await.next().await;

    assert_eq!(
        frame.data.matches(&format!("id=\"grp-item-{e1}\"")).count(),
        1,
        "{}",
        frame.data
    );
    assert!(frame.data.contains("3 tool calls"), "{}", frame.data);
    assert!(
        !frame.data.contains("-items\" hx-swap=\"beforeend\""),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_call_after_a_message_starts_a_new_group() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events").await;
    f.add(1, "t1", tool("c1")).await;
    sse.next_within(LIVE).await;
    f.add(2, "t1", chunk("m1", "done")).await;
    sse.next_within(LIVE).await;

    let e3 = f.add(3, "t1", tool("c3")).await;
    let frame = sse.next_within(LIVE).await;

    assert!(
        frame
            .data
            .contains(r##"hx-target="#transcript" hx-swap="beforeend""##)
            && frame.data.contains(&format!("id=\"grp-item-{e3}\"")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn forge_activity_written_by_the_control_plane_reaches_the_stream_in_order() {
    use df_proto::transcript::v1::{ForgeActivity, PullRequestOpened, forge_activity};

    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events").await;
    f.add(1, "t1", chunk("m1", "A")).await;
    sse.next().await;

    let opened = df_db::transcript::forge_event(ForgeActivity {
        kind: Some(forge_activity::Kind::PullRequestOpened(PullRequestOpened {
            number: 12,
            url: "https://forge.example.test/o/r/pulls/12".into(),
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
        .append_control(&mut tx, "pr-opened:12", &opened)
        .await
        .unwrap()
        .unwrap();
    writer.finish(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    let frame = tokio::time::timeout(LIVE, sse.next())
        .await
        .expect("the forge activity reaches the stream without waiting for the poll");
    assert_eq!(
        frame.id.as_deref(),
        Some(format!("r{}", f.revision(id).await).as_str())
    );
    assert!(
        frame.data.contains(&format!("id=\"item-{id}\"")),
        "{}",
        frame.data
    );
    assert!(frame.data.contains("Opened draft PR "), "{}", frame.data);

    let after = f.add(2, "t1", chunk("m2", "B")).await;
    let next = sse.next().await;
    assert!(after > id);
    assert_eq!(
        next.id.as_deref(),
        Some(format!("r{}", f.revision(after).await).as_str())
    );
}

#[tokio::test]
async fn an_artifact_written_event_reaches_the_stream_as_a_row_in_order_with_the_agent_output() {
    use df_proto::transcript::v1::{
        ArtifactKind, ArtifactWritten, FactoryActivity, factory_activity,
    };

    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events").await;
    let before = f.add(1, "t1", chunk("m1", "A")).await;
    sse.next().await;
    let written = df_db::transcript::factory_event(FactoryActivity {
        kind: Some(factory_activity::Kind::ArtifactWritten(ArtifactWritten {
            name: "findings.md".into(),
            kind: ArtifactKind::Text.into(),
            mime_type: "text/markdown".into(),
            size: 12,
        })),
    });
    let mut tx = f.app.pool.begin().await.unwrap();
    let lock =
        df_db::transcript::lock_run_and_task(&mut tx, df_core::RunId::from_uuid(f.run), f.task)
            .await
            .unwrap();
    let mut writer = df_db::transcript::ItemWriter::new(&lock);
    let id = writer
        .append_control(&mut tx, "artifact:c1", &written)
        .await
        .unwrap()
        .unwrap();
    writer.finish(&mut tx).await.unwrap();
    tx.commit().await.unwrap();

    let frame = tokio::time::timeout(LIVE, sse.next())
        .await
        .expect("the event reaches the stream without waiting for the poll");

    assert!(before < id);
    assert_eq!(
        frame.id.as_deref(),
        Some(format!("r{}", f.revision(id).await).as_str())
    );
    assert!(
        frame.data.contains("data-artifact-written=\"findings.md\""),
        "{}",
        frame.data
    );

    let after = f.add(2, "t1", chunk("m2", "B")).await;
    let next = sse.next().await;
    assert!(after > id);
    assert_eq!(
        next.id.as_deref(),
        Some(format!("r{}", f.revision(after).await).as_str())
    );
}

#[tokio::test]
async fn last_event_id_header_takes_precedence_over_the_query() {
    let f = fixture().await;
    let e1 = f.add(1, "t1", chunk("m1", "one")).await;
    let e2 = f
        .add(
            2,
            "t1",
            json!({"toolCall": {"toolCallId": "c1", "title": "tool"}}),
        )
        .await;
    let request = Request::get("/tasks/DF-1/events?after=r0")
        .header(header::COOKIE, &f.cookie)
        .header("Last-Event-ID", format!("r{}", f.revision(e1).await))
        .body(Body::empty())
        .unwrap();
    let mut sse = SseReader::new(f.app.send(request).await);
    let frame = sse.next().await;
    assert_eq!(frame.id, Some(f.newest().await));
    assert!(frame.data.contains(&format!("id=\"item-{e2}\"")));
    assert!(
        !frame.data.contains(&format!("id=\"item-{e1}\"")),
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

#[tokio::test]
async fn chunks_of_one_message_are_coalesced_into_few_updates() {
    let f = fixture().await;
    // Already stored chunks arrive as one element with the full text.
    let mut message = 0;
    for seq in 1..=30 {
        message = f.add(seq, "t1", chunk("m1", &format!("w{seq} "))).await;
    }
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let frame = sse.next().await;
    assert_eq!(
        frame
            .data
            .matches(&format!("id=\"item-{message}\""))
            .count(),
        1
    );
    assert!(frame.data.contains("w1 w2 w3") && frame.data.contains("w30 "));

    // Chunks that arrive while connected are merged into few morphs of the same element.
    let total = 20;
    for seq in 31..31 + total {
        f.add(seq, "t1", chunk("m1", &format!("x{seq} "))).await;
    }
    let mut frames = 0;
    loop {
        let frame = sse.next().await;
        assert!(
            frame.data.contains(&format!(
                "hx-target=\"#item-{message}\" hx-swap=\"outerMorph\""
            )),
            "{}",
            frame.data
        );
        frames += 1;
        if frame.data.contains(&format!("x{} ", 30 + total)) {
            break;
        }
    }
    assert!(
        frames < usize::try_from(total).unwrap(),
        "{frames} updates for {total} chunks"
    );
}

#[tokio::test]
async fn message_is_rerendered_as_markdown_when_the_turn_ends() {
    let f = fixture().await;
    let message = f.add(1, "t1", chunk("m1", "**bold**")).await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(first.data.contains("**bold**") && !first.data.contains("<strong>"));

    f.add(2, "t1", ended()).await;
    let second = sse.next().await;
    assert!(second.data.contains(&format!(
        "hx-target=\"#item-{message}\" hx-swap=\"outerMorph\""
    )));
    assert!(
        second.data.contains("<strong>bold</strong>"),
        "{}",
        second.data
    );
}

#[tokio::test]
async fn pull_request_link_and_pending_messages_update_live() {
    let f = fixture().await;
    f.queue("go on").await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(!first.data.contains("PR #"));
    assert!(first.data.contains("go on"), "{}", first.data);

    sqlx::query("UPDATE tasks SET pr_number = 5, pr_url = 'https://git.example.org/o/r/pulls/5'")
        .execute(&f.app.pool)
        .await
        .unwrap();
    df_db::publish(
        &f.app.pool,
        &df_db::Notification::TaskChanged { task_id: f.task },
    )
    .await
    .unwrap();
    // Well below POLL, so only the notification can have triggered the update.
    let frame = sse.next_within(LIVE).await;
    assert!(frame.data.contains(r##"hx-target="#task-details""##));
    assert!(
        frame
            .data
            .contains("href=\"https://git.example.org/o/r/pulls/5\"")
            && frame.data.contains("PR #5")
    );

    // A message leaves the pending list as soon as the transcript shows it, even before
    // `delivered_at` is committed (nothing is published for that).
    let queued = f.human_messages().await;
    assert_eq!(queued.len(), 1);
    f.add(1, "t1", json!({"userMessage": {"promptId": queued[0].id.to_string(), "content": [{"text": {"text": "go on"}}]}})).await;
    let frame = sse.next().await;
    // The message is in the transcript now and left the stack.
    assert!(frame.data.contains("id=\"item-"), "{}", frame.data);
    let stack = &frame.data[frame.data.find(r##"hx-target="#pending""##).expect("stack")..];
    assert!(!stack.contains("Queued"), "{stack}");
}

/// The send response no longer carries the stack, so a message queued while the page is open
/// reaches `#pending` only through the stream.
#[tokio::test]
async fn a_message_queued_on_an_open_stream_shows_in_the_stack() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    assert!(!sse.next().await.data.contains("queued while open"));

    f.queue("queued while open").await;
    let frame = sse.next_within(LIVE).await;
    let stack = &frame.data[frame.data.find(r##"hx-target="#pending""##).expect("stack")..];
    assert!(stack.contains("queued while open"), "{}", frame.data);
}

#[tokio::test]
async fn editing_and_removing_a_queued_message_rerenders_the_stack() {
    let f = fixture().await;
    let message = f.queue("first").await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    assert!(sse.next().await.data.contains("first"));

    let (actor, _) = crate::testkit::actor();
    df_db::edit_queued_message(&f.app.pool, f.task, message, "second", actor.clone())
        .await
        .unwrap();
    let edited = sse.next_within(LIVE).await;
    assert!(
        edited.data.contains(r##"hx-target="#pending""##) && edited.data.contains("second"),
        "{}",
        edited.data
    );

    df_db::remove_queued_message(&f.app.pool, f.task, message, actor)
        .await
        .unwrap();
    let removed = sse.next_within(LIVE).await;
    assert!(
        removed.data.contains(r##"hx-target="#pending""##) && !removed.data.contains("second"),
        "{}",
        removed.data
    );
}

#[tokio::test]
async fn the_live_stack_follows_the_task_status_for_forwarded_messages() {
    let f = fixture().await;
    f.queue("go on").await;
    df_db::claim_held_back_messages(&f.app.pool, f.task)
        .await
        .unwrap();
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(
        first.data.contains("waiting for delivery"),
        "{}",
        first.data
    );

    // The task ends with the message still undelivered: the stack says so without a reload.
    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::Failed).await;
    let frame = sse.next_within(LIVE).await;
    let stack = &frame.data[frame.data.find(r##"hx-target="#pending""##).expect("stack")..];
    assert!(
        stack.contains("not delivered, sent with the next run")
            && !stack.contains("waiting for delivery"),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn run_changes_rerender_the_runs_region() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(first.data.contains(">Running<"), "{}", first.data);

    sqlx::query("UPDATE runs SET state = 'failed', outcome = 'failed' WHERE id = $1")
        .bind(f.run)
        .execute(&f.app.pool)
        .await
        .unwrap();
    df_db::publish(
        &f.app.pool,
        &df_db::Notification::RunChanged {
            run_id: df_core::RunId::from_uuid(f.run),
            task_id: f.task,
        },
    )
    .await
    .unwrap();
    let frame = sse.next_within(LIVE).await;
    assert!(
        frame.data.contains(r##"hx-target="#runs""##),
        "{}",
        frame.data
    );
    assert!(
        frame.data.contains(">Failed<") && !frame.data.contains(">Running<"),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn stopping_the_run_shows_it_finalizing_and_turns_interrupt_back_into_send() {
    let f = fixture().await;
    sqlx::query("UPDATE tasks SET status = 'running'")
        .execute(&f.app.pool)
        .await
        .unwrap();
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(
        first.data.contains("aria-label=\"Interrupt\""),
        "{}",
        first.data
    );

    let (actor, _) = crate::testkit::actor();
    df_db::stop_run(&f.app.pool, f.task, actor).await.unwrap();

    let frame = sse.next_within(LIVE).await;
    assert!(
        frame.data.contains(r##"hx-target="#runs""##) && frame.data.contains(">Finalizing<"),
        "{}",
        frame.data
    );
    assert!(
        frame.data.contains(r##"hx-target="#composer-action""##)
            && !frame.data.contains("aria-label=\"Interrupt\""),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn the_end_of_a_turn_turns_interrupt_back_into_send_without_a_reload() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(
        first.data.contains("aria-label=\"Interrupt\""),
        "{}",
        first.data
    );

    sqlx::query("UPDATE runs SET state = 'awaiting_input' WHERE id = $1")
        .bind(f.run)
        .execute(&f.app.pool)
        .await
        .unwrap();
    df_db::publish(
        &f.app.pool,
        &df_db::Notification::RunChanged {
            run_id: df_core::RunId::from_uuid(f.run),
            task_id: f.task,
        },
    )
    .await
    .unwrap();

    let frame = sse.next_within(LIVE).await;
    assert!(
        frame.data.contains(r##"hx-target="#composer-action""##)
            && !frame.data.contains("aria-label=\"Interrupt\""),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_turn_end_refreshes_the_runs_and_details_regions_without_adding_an_item() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(!first.data.contains("182k"), "{}", first.data);

    // The gateway's record was stored before the turn ended. Nothing is published: only the turn
    // end itself can trigger the refresh.
    crate::testkit::add_usage(&f.app.pool, f.run, Some("opus"), [182_345, 0, 0, 0]).await;
    let id = f
        .add(
            1,
            "t1",
            json!({"turnEnded": {"stopReason": "STOP_REASON_END_TURN"}}),
        )
        .await;
    let frame = sse.next_within(LIVE).await;
    assert!(
        frame.data.contains(r##"hx-target="#runs""##) && frame.data.contains(">182k<"),
        "{}",
        frame.data
    );
    assert!(!frame.data.contains(&format!("id=\"ev-{id}\"")));
}

// Scenario "Live update".
#[tokio::test]
async fn a_changed_context_usage_refreshes_the_runs_region_without_a_reload() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    let first = sse.next().await;
    assert!(!first.data.contains("142k / 200k"), "{}", first.data);

    let usage = df_db::runs::ContextUsage {
        used: 142_000,
        size: 200_000,
    };
    let run = df_core::RunId::from_uuid(f.run);
    assert!(
        df_db::runs::set_context_usage(&f.app.pool, run, usage)
            .await
            .unwrap()
    );
    df_db::publish(
        &f.app.pool,
        &df_db::Notification::TaskChanged { task_id: f.task },
    )
    .await
    .unwrap();

    let frame = sse.next_within(LIVE).await;
    assert!(
        frame.data.contains(r##"hx-target="#runs""##) && frame.data.contains("142k / 200k, 71%"),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_lost_notification_is_caught_by_the_poll() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    sse.next().await;

    // No notification is published: only the poll can notice the change.
    sqlx::query("UPDATE runs SET state = 'failed', outcome = 'failed' WHERE id = $1")
        .bind(f.run)
        .execute(&f.app.pool)
        .await
        .unwrap();
    let frame = sse.next_within(super::POLL + Duration::from_secs(3)).await;
    assert!(
        frame.data.contains(r##"hx-target="#runs""##),
        "{}",
        frame.data
    );
    assert!(frame.data.contains(">failed<"), "{}", frame.data);
}

#[tokio::test]
async fn task_list_stream_shows_status_changes_within_two_seconds() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/events").await;
    let first = sse.next().await;
    assert!(first.data.contains(r##"hx-target="#task-rows""##) && first.data.contains(">queued<"));

    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::Running).await;
    let frame = sse.next_within(Duration::from_secs(2)).await;
    // `running` has no badge: the row is still listed and lost the `queued` one.
    let row = row(&frame.data, "DF-1");
    assert!(!row.contains(">queued<"), "{row}");
}

/// Adds tasks DF-2, DF-3, … to the project of the fixture's task, in this order.
async fn add_tasks(f: &Fixture, titles: &[&str]) {
    let (project, persona): (uuid::Uuid, uuid::Uuid) =
        sqlx::query_as("SELECT project_id, persona_id FROM tasks")
            .fetch_one(&f.app.pool)
            .await
            .unwrap();
    for title in titles {
        df_db::create_task(
            &f.app.pool,
            df_db::NewTask {
                project_id: df_core::ProjectId::from_uuid(project),
                persona_id: df_core::PersonaId::from_uuid(persona),
                title: Some((*title).into()),
                description: String::new(),
                issue_number: None,
                created_by: df_core::Principal::system("test"),
                parent_id: None,
                depends_on: Vec::new(),
            },
        )
        .await
        .unwrap();
    }
}

/// Where the row of task `key` starts in a rendered list.
fn row_position(html: &str, key: &str) -> usize {
    html.find(&format!("id=\"row-{key}\""))
        .unwrap_or_else(|| panic!("no row {key}: {html}"))
}

#[tokio::test]
async fn a_status_change_of_an_older_task_keeps_its_place_in_a_list_sorted_by_creation() {
    let f = fixture().await;
    add_tasks(&f, &["newer", "newest"]).await;
    let mut sse = f.events("/tasks/events?sort=created").await;
    let first = sse.next().await;
    let order = |html: &str| {
        let mut keys = ["DF-1", "DF-2", "DF-3"];
        keys.sort_by_key(|key| row_position(html, key));
        keys
    };
    assert_eq!(
        order(&first.data),
        ["DF-3", "DF-2", "DF-1"],
        "{}",
        first.data
    );

    // The oldest task is updated last; the default sort would move it to the top.
    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::Running).await;

    let frame = sse.next_within(Duration::from_secs(2)).await;
    assert_eq!(
        order(&frame.data),
        ["DF-3", "DF-2", "DF-1"],
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_status_change_moves_the_task_to_the_top_of_the_live_list() {
    let f = fixture().await;
    add_tasks(&f, &["newer", "newest"]).await;
    let position = row_position;
    let mut sse = f.events("/tasks/events").await;
    let first = sse.next().await;
    assert!(
        position(&first.data, "DF-3") < position(&first.data, "DF-1"),
        "{}",
        first.data
    );

    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::Running).await;

    let frame = sse.next_within(Duration::from_secs(2)).await;
    assert!(
        position(&frame.data, "DF-1") < position(&frame.data, "DF-3")
            && position(&frame.data, "DF-1") < position(&frame.data, "DF-2"),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn the_live_list_keeps_the_chosen_sort() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/events?sort=updated-asc&status=all").await;
    sse.next().await;

    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::Running).await;

    let frame = sse.next_within(Duration::from_secs(2)).await;
    assert!(
        frame
            .data
            .contains("/tasks/DF-1?status=all&amp;sort=updated-asc"),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn filtered_list_stream_drops_a_task_that_leaves_the_filter() {
    let f = fixture().await;
    let mut active = f.events("/tasks/events").await;
    let first = active.next().await;
    assert!(first.data.contains("id=\"row-DF-1\""), "{}", first.data);
    let mut done = f.events("/tasks/events?status=done").await;
    assert!(!done.next().await.data.contains("row-DF-1"));

    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::Completed).await;

    // Well below POLL: only the notification can have triggered the updates.
    let left = active.next_within(LIVE).await;
    assert!(
        left.data.contains(r##"hx-target="#task-rows""##) && !left.data.contains("row-DF-1"),
        "{}",
        left.data
    );
    let joined = done.next_within(LIVE).await;
    assert!(joined.data.contains("id=\"row-DF-1\""), "{}", joined.data);
}

#[tokio::test]
async fn renaming_a_task_updates_the_list_live_in_regular_style() {
    let f = fixture().await;
    sqlx::query("UPDATE tasks SET title_source = 'placeholder'")
        .execute(&f.app.pool)
        .await
        .unwrap();
    let mut sse = f.events("/tasks/events").await;
    let first = sse.next().await;
    assert!(
        first.data.contains("italic text-muted\">t<"),
        "{}",
        first.data
    );

    let response = f
        .app
        .post(
            "/tasks/DF-1/title",
            &crate::testkit::form(&[("title", "Stop duplicate nightly backups")]),
            &f.cookie,
        )
        .await;
    assert_eq!(response.status(), axum::http::StatusCode::OK);

    let frame = sse.next_within(Duration::from_secs(2)).await;
    assert!(frame.data.contains(r##"hx-target="#task-rows""##));
    assert!(
        frame.data.contains(">Stop duplicate nightly backups<"),
        "{}",
        frame.data
    );
    assert!(!frame.data.contains("italic"), "{}", frame.data);
}

#[tokio::test]
async fn project_filtered_list_stream_only_shows_that_project() {
    let f = fixture().await;
    let mut other = f.events("/tasks/events?project=NOPE").await;
    assert!(!other.next().await.data.contains("row-DF-1"));
    let mut own = f.events("/tasks/events?project=DF").await;
    assert!(own.next().await.data.contains("row-DF-1"));
}

#[tokio::test]
async fn narrower_status_filter_of_the_list_stream_follows_status_changes() {
    let f = fixture().await;
    let mut queued = f.events("/tasks/events?status=queued").await;
    let mut running = f.events("/tasks/events?status=running").await;
    assert!(queued.next().await.data.contains("row-DF-1"));
    assert!(!running.next().await.data.contains("row-DF-1"));

    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::RateLimited).await;

    let left = queued.next_within(LIVE).await;
    assert!(!left.data.contains("row-DF-1"), "{}", left.data);
    let joined = running.next_within(LIVE).await;
    assert!(joined.data.contains("row-DF-1"), "{}", joined.data);
}

#[tokio::test]
async fn streams_of_unknown_tasks_are_404() {
    let f = fixture().await;
    let response = f.app.get("/tasks/DF-42/events", &f.cookie).await;
    assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn streams_require_login() {
    let f = fixture().await;
    let response = f.app.get("/tasks/DF-1/events", "").await;
    assert_eq!(response.status(), axum::http::StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn streams_end_when_the_session_token_is_due_for_refresh() {
    let f = fixture().await;
    for uri in ["/tasks/DF-1/events?after=r0", "/tasks/events"] {
        // The middleware's clock stops before seeding, so the token (due one second after
        // seeding, REFRESH_SKEW is 30 s) is not yet due when the stream opens, however slow the
        // request is, and the stream ends one or two seconds later.
        f.app.clock.freeze();
        let (cookie, _) = crate::auth::testing::seed_session(
            &f.app.pool,
            &["board-member"],
            31,
            Some("refresh-0"),
        )
        .await;
        // The stream may end before its first event on a slow machine; it only has to open.
        let response = f.app.get(uri, &cookie).await;
        assert_eq!(response.status(), axum::http::StatusCode::OK, "{uri}");
        let mut sse = SseReader::new(response);
        // The reconnect passes the auth middleware again, which refreshes the token and roles.
        assert!(
            sse.ends_within(Duration::from_secs(5)).await,
            "{uri} stayed open"
        );
    }
    // A fresh session keeps its stream open.
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    sse.next().await;
    assert!(!sse.ends_within(Duration::from_secs(2)).await);
}

/// `DF-2`, which waits for the completion of the fixture's task `DF-1`.
async fn waiting_task(f: &Fixture) -> df_db::TaskRow {
    let waiting = df_db::create_task(
        &f.app.pool,
        df_db::NewTask {
            project_id: df_core::ProjectId::from_uuid(
                sqlx::query_scalar("SELECT id FROM projects")
                    .fetch_one(&f.app.pool)
                    .await
                    .unwrap(),
            ),
            persona_id: df_core::PersonaId::from_uuid(
                sqlx::query_scalar("SELECT id FROM personas")
                    .fetch_one(&f.app.pool)
                    .await
                    .unwrap(),
            ),
            title: Some("Review".into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: vec![df_db::NewDependency {
                key: "DF-1".parse().unwrap(),
                kind: df_core::DependencyKind::Completion,
            }],
        },
    )
    .await
    .unwrap()
    .0;
    assert_eq!(waiting.status, TaskStatus::AwaitingDependencies);
    waiting
}

/// Marks the fixture's task done, which releases `DF-2`.
async fn finish_fixture_task(f: &Fixture) {
    crate::testkit::set_task_status(&f.app.pool, f.task, TaskStatus::Waiting).await;
    df_db::mark_task_done(
        &f.app.pool,
        f.task,
        &HashMap::new(),
        true,
        df_core::Principal::system("test"),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn releasing_a_waiting_task_marks_its_dependency_satisfied_and_queues_it_live() {
    let f = fixture().await;
    waiting_task(&f).await;
    let mut sse = f.events("/tasks/DF-2/events").await;
    let first = sse.next().await;
    assert!(
        first.data.contains(r##"hx-target="#dependencies""##),
        "{}",
        first.data
    );
    assert!(first.data.contains(">waiting<"), "{}", first.data);

    finish_fixture_task(&f).await;

    let mut seen = String::new();
    while !(seen.contains(">satisfied<") && seen.contains(">queued<")) {
        seen.push_str(&sse.next_within(LIVE).await.data);
    }
    assert!(!seen.contains("<details open"), "{seen}");
}

#[tokio::test]
async fn a_released_task_leaves_the_waiting_list_without_a_reload() {
    let f = fixture().await;
    waiting_task(&f).await;
    let mut waiting = f.events("/tasks/events?status=waiting").await;
    let first = waiting.next().await;
    assert!(first.data.contains("id=\"row-DF-2\""), "{}", first.data);

    finish_fixture_task(&f).await;

    let left = waiting.next_within(LIVE).await;
    assert!(!left.data.contains("row-DF-2"), "{}", left.data);
}

#[tokio::test]
async fn a_subtask_of_an_open_row_changes_live_and_stays_below_its_parent() {
    let f = fixture().await;
    let subtask = new_subtask(&f.app.pool, &f.seed, "subtask", f.task)
        .await
        .id;
    let mut sse = f.events("/tasks/events?open=DF-1").await;
    let first = sse.next().await;
    assert!(row_position(&first.data, "DF-1") < row_position(&first.data, "DF-2"));
    assert!(row(&first.data, "DF-2").contains(">queued<"));

    crate::testkit::set_task_status(&f.app.pool, subtask, TaskStatus::Running).await;

    let frame = sse.next_within(Duration::from_secs(2)).await;
    assert!(
        row_position(&frame.data, "DF-1") < row_position(&frame.data, "DF-2"),
        "{}",
        frame.data
    );
    assert!(
        !row(&frame.data, "DF-2").contains(">queued<"),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_subtask_two_levels_down_that_becomes_blocked_adds_the_dot_to_every_row_above_it() {
    let f = fixture().await;
    let middle = new_subtask(&f.app.pool, &f.seed, "middle", f.task).await.id;
    let nested = new_subtask(&f.app.pool, &f.seed, "nested", middle).await.id;
    let mut sse = f.events("/tasks/events?open=DF-1").await;
    let first = sse.next().await;
    assert!(
        !row(&first.data, "DF-1").contains("needs you")
            && !row(&first.data, "DF-2").contains("needs you"),
        "{}",
        first.data
    );

    crate::testkit::set_task_status(&f.app.pool, nested, TaskStatus::Blocked).await;

    let frame = sse.next_within(Duration::from_secs(2)).await;
    for key in ["DF-1", "DF-2"] {
        assert!(
            row(&frame.data, key).contains("aria-label=\"1 subtask needs you\""),
            "{key}: {}",
            frame.data
        );
    }
}

#[tokio::test]
async fn a_listed_subtask_of_a_scoped_list_changes_live() {
    let f = fixture().await;
    let subtask = new_subtask(&f.app.pool, &f.seed, "subtask", f.task)
        .await
        .id;
    let mut sse = f.events("/tasks/events?parent=DF-1").await;
    let first = sse.next().await;
    assert!(
        !row(&first.data, "DF-2").contains("Needs you"),
        "{}",
        first.data
    );

    crate::testkit::set_task_status(&f.app.pool, subtask, TaskStatus::Waiting).await;

    let frame = sse.next_within(Duration::from_secs(2)).await;
    assert!(
        row(&frame.data, "DF-2").contains("aria-label=\"Needs you\""),
        "{}",
        frame.data
    );
}
