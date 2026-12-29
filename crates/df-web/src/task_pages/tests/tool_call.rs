//! The content of a tool call, loaded when its row is opened (`task-ui`, "Tool call content
//! loads when its row is opened" and "Access to tool call content", design D1 of
//! `lazy-tool-call-content`): the endpoint under the task or chat, and the pages that send the
//! row without its content.

use axum::http::StatusCode;
use df_core::{Principal, TaskStatus, UserId};

use crate::testkit::{
    Seed, TestApp, add_event, insert_run, new_chat, new_task, seed, set_task_status, text,
};

/// A task with one run and a finished tool call "Run tests" with the output `41 passed`.
/// Returns the task and the id of the call's item.
async fn task_with_call(app: &TestApp, seed: &Seed) -> (df_db::TaskRow, i64) {
    let task = new_task(&app.pool, seed, "t").await;
    let run = insert_run(&app.pool, task.id, 1, "succeeded").await;
    let call = add_event(
        &app.pool,
        task.id,
        run,
        1,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Run tests",
            "kind": "TOOL_KIND_EXECUTE", "status": "TOOL_CALL_STATUS_COMPLETED",
            "rawInputJson": "{\"command\":\"cargo test\"}",
            "content": [{"content": {"text": {"text": "41 passed"}}}],
            "rawOutputJson": "{\"exit\":0}"}}),
    )
    .await;
    (task, call)
}

/// Deletes the task or chat `key` as a board member would from its page.
async fn delete(app: &TestApp, key: &df_core::TaskKey) {
    let mut tx = app.pool.begin().await.unwrap();
    df_db::task_retention::delete_task(
        &mut tx,
        key,
        &Principal::human(UserId::new(), "Peter"),
        df_db::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn the_content_of_a_tool_call_is_served_under_its_task() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let (task, call) = task_with_call(&app, &seed).await;

    let response = app
        .get_htmx(&format!("/tasks/{}/tool-calls/{call}", task.key), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    // The content of "Readable tool input and output": input, Markdown output and result. The
    // input is the command as a highlighted shell line, without a JSON block (command only).
    assert!(html.contains(">Input<"), "{html}");
    assert!(
        html.contains(r#"<span class="hl-function">cargo</span> test"#),
        "{html}"
    );
    assert_eq!(
        html.matches("<pre class=\"hl-code\">").count(),
        2,
        "the shell line of the input and the JSON of the result, no JSON block for the command: {html}"
    );
    assert!(html.contains(">Output<"), "{html}");
    assert!(html.contains("<p>41 passed</p>"), "{html}");
    assert!(html.contains(">Result<"), "{html}");
    assert!(html.contains("exit"), "{html}");
    // The fragment replaces the button; it is not a whole row.
    assert!(!html.contains("<summary"), "{html}");
    assert!(!html.contains("Load content"), "{html}");
}

#[tokio::test]
async fn the_content_of_a_call_with_a_diff_is_served() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    let run = insert_run(&app.pool, task.id, 1, "succeeded").await;
    let call = add_event(
        &app.pool,
        task.id,
        run,
        1,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Edit",
            "kind": "TOOL_KIND_EDIT", "status": "TOOL_CALL_STATUS_COMPLETED",
            "content": [{"diff": {"path": "a.rs", "oldText": "old\n", "newText": "new\n"}}]}}),
    )
    .await;

    let response = app
        .get_htmx(&format!("/tasks/{}/tool-calls/{call}", task.key), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("a.rs"), "{html}");
    assert!(
        html.contains("diff-del") && html.contains("diff-add"),
        "{html}"
    );
    // A call with a diff leaves out input and raw result.
    assert!(
        !html.contains(">Input<") && !html.contains(">Result<"),
        "{html}"
    );
}

#[tokio::test]
async fn a_tool_call_of_a_chat_is_served_under_its_chat() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = new_chat(&app.pool, &seed, "Plan it").await;
    let run = insert_run(&app.pool, chat.id, 1, "succeeded").await;
    let call = add_event(
        &app.pool,
        chat.id,
        run,
        1,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Run tests",
            "kind": "TOOL_KIND_EXECUTE", "status": "TOOL_CALL_STATUS_COMPLETED",
            "content": [{"content": {"text": {"text": "41 passed"}}}]}}),
    )
    .await;
    let key = chat.key.to_string();

    let response = app
        .get_htmx(&format!("/chats/{key}/tool-calls/{call}"), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(text(response).await.contains("41 passed"));
}

#[tokio::test]
async fn an_archived_chat_serves_the_content_of_its_tool_calls() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = new_chat(&app.pool, &seed, "Plan it").await;
    let run = insert_run(&app.pool, chat.id, 1, "succeeded").await;
    let call = add_event(
        &app.pool,
        chat.id,
        run,
        1,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Run tests",
            "kind": "TOOL_KIND_EXECUTE", "status": "TOOL_CALL_STATUS_COMPLETED",
            "content": [{"content": {"text": {"text": "41 passed"}}}]}}),
    )
    .await;
    // A chat is archivable only once it waits for input.
    set_task_status(&app.pool, chat.id, TaskStatus::Waiting).await;
    df_db::chats::archive_chat(&app.pool, chat.id, crate::testkit::actor().0)
        .await
        .unwrap();
    let key = chat.key.to_string();

    let response = app
        .get_htmx(&format!("/chats/{key}/tool-calls/{call}"), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(text(response).await.contains("41 passed"));
}

#[tokio::test]
async fn a_tool_call_is_not_served_under_the_wrong_section_task_or_item() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let (task, call) = task_with_call(&app, &seed).await;
    let other = new_task(&app.pool, &seed, "other").await;
    let chat = new_chat(&app.pool, &seed, "Plan it").await;
    // An agent message of the task, not a tool call.
    let run = insert_run(&app.pool, task.id, 2, "succeeded").await;
    let message = add_event(
        &app.pool,
        task.id,
        run,
        1,
        "t2",
        serde_json::json!({"agentMessageChunk": {"messageId": "m1",
            "content": {"text": {"text": "done"}}}}),
    )
    .await;

    let other_task = app
        .get_htmx(&format!("/tasks/{}/tool-calls/{call}", other.key), &cookie)
        .await;
    let as_chat = app
        .get_htmx(&format!("/chats/{}/tool-calls/{call}", task.key), &cookie)
        .await;
    let chat_key_under_tasks = app
        .get_htmx(&format!("/tasks/{}/tool-calls/{call}", chat.key), &cookie)
        .await;
    let not_a_tool_call = app
        .get_htmx(
            &format!("/tasks/{}/tool-calls/{message}", task.key),
            &cookie,
        )
        .await;
    let unknown = app
        .get_htmx(&format!("/tasks/{}/tool-calls/999999", task.key), &cookie)
        .await;
    let not_a_number = app
        .get_htmx(&format!("/tasks/{}/tool-calls/abc", task.key), &cookie)
        .await;

    assert_eq!(other_task.status(), StatusCode::NOT_FOUND);
    assert_eq!(as_chat.status(), StatusCode::NOT_FOUND);
    assert_eq!(chat_key_under_tasks.status(), StatusCode::NOT_FOUND);
    assert_eq!(not_a_tool_call.status(), StatusCode::NOT_FOUND);
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    assert_eq!(not_a_number.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_deleted_task_answers_gone_without_content() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let (task, call) = task_with_call(&app, &seed).await;
    // A task is deletable only once it is completed.
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    delete(&app, &task.key).await;

    let response = app
        .get_htmx(&format!("/tasks/{}/tool-calls/{call}", task.key), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::GONE);
    assert!(!text(response).await.contains("41 passed"));
}

#[tokio::test]
async fn a_request_without_htmx_is_redirected_to_the_page() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let (task, call) = task_with_call(&app, &seed).await;

    let response = app
        .get(&format!("/tasks/{}/tool-calls/{call}", task.key), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("/tasks/{}", task.key)
    );
}

#[tokio::test]
async fn a_visitor_who_is_not_signed_in_is_sent_to_the_sign_in() {
    let app = TestApp::new().await;
    let seed = seed(&app.pool).await;
    let (task, call) = task_with_call(&app, &seed).await;

    let response = app
        .get_htmx(&format!("/tasks/{}/tool-calls/{call}", task.key), "")
        .await;

    // An htmx request without a session is told to log in with `HX-Redirect`, not a redirect
    // (`auth::login_redirect`).
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response
            .headers()
            .get("hx-redirect")
            .unwrap()
            .to_str()
            .unwrap(),
        "/login"
    );
    assert!(!text(response).await.contains("41 passed"));
}

#[tokio::test]
async fn the_task_page_shows_the_row_without_its_content() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let (task, call) = task_with_call(&app, &seed).await;

    let html = text(app.get(&format!("/tasks/{}", task.key), &cookie).await).await;

    // Scenario "Page without tool call content": the collapsed row with title, kind and status.
    assert!(html.contains("Run tests"), "{html}");
    assert!(html.contains("execute"), "{html}");
    assert!(html.contains("completed"), "{html}");
    assert!(!html.contains("41 passed"), "{html}");
    assert!(!html.contains("cargo test"), "{html}");
    // The panel holds the button that loads the content of this call.
    assert!(
        html.contains(&format!("hx-get=\"/tasks/{}/tool-calls/{call}\"", task.key)),
        "{html}"
    );
}

#[tokio::test]
async fn the_chat_page_shows_the_row_without_its_content() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = new_chat(&app.pool, &seed, "Plan it").await;
    let run = insert_run(&app.pool, chat.id, 1, "succeeded").await;
    let call = add_event(
        &app.pool,
        chat.id,
        run,
        1,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Run tests",
            "kind": "TOOL_KIND_EXECUTE", "status": "TOOL_CALL_STATUS_COMPLETED",
            "content": [{"content": {"text": {"text": "41 passed"}}}]}}),
    )
    .await;
    let key = chat.key.to_string();

    let html = text(app.get(&format!("/chats/{key}"), &cookie).await).await;

    assert!(
        html.contains("Run tests") && html.contains("completed"),
        "{html}"
    );
    assert!(!html.contains("41 passed"), "{html}");
    assert!(
        html.contains(&format!("hx-get=\"/chats/{key}/tool-calls/{call}\"")),
        "{html}"
    );
}

#[tokio::test]
async fn the_archived_chat_shows_the_row_without_its_content() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = new_chat(&app.pool, &seed, "Plan it").await;
    let run = insert_run(&app.pool, chat.id, 1, "succeeded").await;
    let call = add_event(
        &app.pool,
        chat.id,
        run,
        1,
        "t1",
        serde_json::json!({"toolCall": {"toolCallId": "c1", "title": "Run tests",
            "kind": "TOOL_KIND_EXECUTE", "status": "TOOL_CALL_STATUS_COMPLETED",
            "content": [{"content": {"text": {"text": "41 passed"}}}]}}),
    )
    .await;
    // A chat is archivable only once it waits for input.
    set_task_status(&app.pool, chat.id, TaskStatus::Waiting).await;
    df_db::chats::archive_chat(&app.pool, chat.id, crate::testkit::actor().0)
        .await
        .unwrap();
    let key = chat.key.to_string();

    let html = text(
        app.get_htmx(
            &format!("/chats/archive?project=DF&part=body&chat={key}"),
            &cookie,
        )
        .await,
    )
    .await;

    assert!(
        html.contains("Run tests") && html.contains("completed"),
        "{html}"
    );
    assert!(!html.contains("41 passed"), "{html}");
    assert!(
        html.contains(&format!("hx-get=\"/chats/{key}/tool-calls/{call}\"")),
        "{html}"
    );
}

#[tokio::test]
async fn the_page_html_has_the_row_and_no_content_without_scripts() {
    // Scenario "Tool call with scripts disabled" (`markdown-rendering`, "Diagrams without
    // JavaScript"): the HTML of the page has the closed row with title, kind and status, and
    // its content is not available.
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let (task, call) = task_with_call(&app, &seed).await;

    let html = text(app.get(&format!("/tasks/{}", task.key), &cookie).await).await;

    let row = &html[html
        .find(&format!("<details id=\"item-{call}\""))
        .unwrap_or_else(|| panic!("no row: {html}"))..];
    let row = &row[..row.find("</details>").unwrap()];
    assert!(!row.contains(" open"), "the row is collapsed: {row}");
    assert!(
        row.contains("Run tests") && row.contains("execute") && row.contains("completed"),
        "{row}"
    );
    assert!(!row.contains("41 passed"), "{row}");
    assert!(!row.contains("cargo test"), "{row}");
}
