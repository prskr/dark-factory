//! Stream tests of the lazy tool call content (`OpenSpec` change `lazy-tool-call-content`,
//! design D2 and D3): a new row arrives without its content and carries the button that loads
//! it; a changed row arrives with its new content.

use super::*;

/// A finished call with the output `41 passed`, for the tests below.
fn finished_call(output: &str) -> serde_json::Value {
    json!({"toolCall": {"toolCallId": "c1", "title": "Run tests", "kind": "TOOL_KIND_EXECUTE",
        "status": "TOOL_CALL_STATUS_COMPLETED", "rawInputJson": "{}",
        "content": [{"content": {"text": {"text": output}}}]}})
}

#[tokio::test]
async fn a_new_tool_call_arrives_without_its_content() {
    let f = fixture().await;
    let mut sse = f.events("/tasks/DF-1/events").await;

    let call = f.add(1, "t1", finished_call("41 passed")).await;
    let frame = sse.next_within(LIVE).await;

    // Title, kind and status arrive; the content does not (design D3).
    assert!(
        frame.data.contains("Run tests") && frame.data.contains("completed"),
        "{}",
        frame.data
    );
    assert!(!frame.data.contains("41 passed"), "{}", frame.data);
    // The row carries the button that loads its content (design D2).
    assert!(
        frame
            .data
            .contains(&format!("hx-get=\"/tasks/DF-1/tool-calls/{call}\"")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_new_group_arrives_without_its_content() {
    let f = fixture().await;
    f.add(1, "t1", finished_call("41 passed")).await;
    f.add(
        2,
        "t1",
        json!({"toolCall": {"toolCallId": "c2", "title": "Read values.yaml",
            "status": "TOOL_CALL_STATUS_COMPLETED", "rawOutputJson": "\"replicas-7f3a\""}}),
    )
    .await;

    let frame = f.events("/tasks/DF-1/events?after=r0").await.next().await;

    // The first frame also carries the page regions, so the output text must occur nowhere
    // else on the page (the export dialog of the task head mentions "secrets").
    assert!(frame.data.contains("2 tool calls"), "{}", frame.data);
    assert!(!frame.data.contains("41 passed"), "{}", frame.data);
    assert!(!frame.data.contains("replicas-7f3a"), "{}", frame.data);
    // One load button per call of the group.
    assert_eq!(
        frame.data.matches("tool-calls/").count(),
        2,
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_changed_tool_call_arrives_with_its_new_content() {
    let f = fixture().await;
    let call = f
        .add(
            1,
            "t1",
            json!({"toolCall": {"toolCallId": "c1", "title": "Run tests",
                "status": "TOOL_CALL_STATUS_IN_PROGRESS"}}),
        )
        .await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    sse.next().await;

    f.add(
        2,
        "t1",
        json!({"toolCallUpdate": {"toolCallId": "c1", "status": "TOOL_CALL_STATUS_COMPLETED",
            "rawOutputJson": "\"41 passed\""}}),
    )
    .await;
    let frame = sse.next_within(LIVE).await;

    // The morph carries the new content (design D3); the loaded row has no button left.
    assert!(
        frame.data.contains(&format!(
            "hx-target=\"#item-{call}\" hx-swap=\"outerMorph\""
        )),
        "{}",
        frame.data
    );
    assert!(frame.data.contains("41 passed"), "{}", frame.data);
    assert!(
        !frame
            .data
            .contains(&format!("hx-get=\"/tasks/DF-1/tool-calls/{call}\"")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_call_changed_while_the_page_was_away_arrives_with_its_content_after_the_reconnect() {
    let f = fixture().await;
    let call = f
        .add(
            1,
            "t1",
            json!({"toolCall": {"toolCallId": "c1", "title": "Run tests",
                "status": "TOOL_CALL_STATUS_IN_PROGRESS"}}),
        )
        .await;
    let seen = f.newest().await;
    f.add(
        2,
        "t1",
        json!({"toolCallUpdate": {"toolCallId": "c1", "status": "TOOL_CALL_STATUS_COMPLETED",
            "rawOutputJson": "\"41 passed\""}}),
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
    assert!(frame.data.contains("41 passed"), "{}", frame.data);
}

#[tokio::test]
async fn a_call_new_since_the_cursor_arrives_without_its_content() {
    let f = fixture().await;
    f.add(1, "t1", chunk("m1", "one")).await;
    let seen = f.newest().await;
    let call = f.add(2, "t1", finished_call("41 passed")).await;

    let frame = f
        .events(&format!("/tasks/DF-1/events?after={seen}"))
        .await
        .next()
        .await;

    assert!(
        frame.data.contains(&format!("id=\"item-{call}\"")),
        "{}",
        frame.data
    );
    assert!(!frame.data.contains("41 passed"), "{}", frame.data);
    assert!(
        frame
            .data
            .contains(&format!("hx-get=\"/tasks/DF-1/tool-calls/{call}\"")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn an_old_cursor_gets_the_whole_transcript_without_tool_call_content() {
    let f = fixture().await;
    let call = f.add(1, "t1", finished_call("41 passed")).await;

    // The id of an event of the former `transcript_events`: no `r` in front.
    let frame = f.events("/tasks/DF-1/events?after=7").await.next().await;

    assert!(
        frame
            .data
            .contains(r##"hx-target="#transcript" hx-swap="outerMorph""##),
        "{}",
        frame.data
    );
    assert!(
        frame.data.contains(&format!("id=\"item-{call}\"")),
        "{}",
        frame.data
    );
    assert!(!frame.data.contains("41 passed"), "{}", frame.data);
    assert!(
        frame
            .data
            .contains(&format!("hx-get=\"/tasks/DF-1/tool-calls/{call}\"")),
        "{}",
        frame.data
    );
}
