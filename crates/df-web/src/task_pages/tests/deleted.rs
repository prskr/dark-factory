//! Content endpoints and actions of a deleted task or chat answer `410 Gone` (`task-retention`
//! 5.3, design D9, "Deleted tasks are final"): the live stream, the messages, the artifacts,
//! the artifact images and the memory block are no longer served, and rename, done, cancel,
//! archive and unarchive are refused, also before the purge removed the content. The task page
//! renders the deleted task view since section 7.1 (tested in `delete.rs`), the chat page the
//! deleted chat page since section 7.5 (tested in `chat_pages::tests`).

use axum::http::StatusCode;
use df_core::memory::MemoryText;
use df_core::{Principal, ProjectId, RunId, TaskStatus, UserId};
use df_db::catalog::Actor;
use df_db::memories::{self, NewMemory};

use crate::testkit::{
    Seed, TestApp, form, insert_run, new_chat, new_task, seed, set_task_status, text,
};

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

/// A completed task with a terminal run, deleted; its content is still stored (not purged).
async fn deleted_task(app: &TestApp, seed: &Seed) -> df_db::TaskRow {
    let task = new_task(&app.pool, seed, "t").await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    delete(app, &task.key).await;
    task
}

/// An archived chat without runs, deleted.
async fn deleted_chat(app: &TestApp, seed: &Seed) -> df_db::TaskRow {
    let chat = new_chat(&app.pool, seed, "Plan it").await;
    set_task_status(&app.pool, chat.id, TaskStatus::Waiting).await;
    df_db::chats::archive_chat(&app.pool, chat.id, crate::testkit::actor().0)
        .await
        .unwrap();
    delete(app, &chat.key).await;
    chat
}

#[tokio::test]
async fn the_page_of_a_deleted_task_renders_the_deleted_view() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = deleted_task(&app, &seed).await;

    let response = app.get(&format!("/tasks/{}", task.key), &cookie).await;

    // Section 7.1 replaced the 410 of the page with the deleted task view; the content
    // endpoints below keep answering 410.
    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("Deleted on "), "{html}");
    assert!(!html.contains("id=\"message\""), "no message input: {html}");
    // The content is still stored; the endpoints refuse to serve it, not because it is gone.
    let messages: i64 = sqlx::query_scalar("SELECT count(*) FROM task_messages WHERE task_id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(messages > 0, "the purge has not run");
}

#[tokio::test]
async fn the_page_of_a_deleted_chat_renders_the_deleted_chat_page() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = deleted_chat(&app, &seed).await;

    let response = app.get(&format!("/chats/{}", chat.key), &cookie).await;

    // Section 7.5 replaced the 410 of the page with the deleted chat page; the content
    // endpoints keep answering 410 (tested below).
    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("Deleted on "), "{html}");
    assert!(
        html.contains("transcript, messages and artifacts were removed"),
        "{html}"
    );
}

#[tokio::test]
async fn the_live_stream_of_a_deleted_task_answers_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = deleted_task(&app, &seed).await;

    let response = app
        .get(&format!("/tasks/{}/events", task.key), &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::GONE);
}

#[tokio::test]
async fn the_message_endpoints_of_a_deleted_task_answer_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = deleted_task(&app, &seed).await;
    let message = df_db::list_undelivered_messages(&app.pool, task.id)
        .await
        .unwrap()
        .remove(0);

    let post = app
        .post(
            &format!("/tasks/{}/messages", task.key),
            &form(&[("message", "are you there?")]),
            &cookie,
        )
        .await;
    assert_eq!(post.status(), StatusCode::GONE);

    let uri = format!("/tasks/{}/messages/{}", task.key, message.id);
    let patch = app
        .patch(&uri, &form(&[("message", "edited")]), &cookie)
        .await;
    assert_eq!(patch.status(), StatusCode::GONE);

    let delete = app.delete(&uri, &cookie).await;
    assert_eq!(delete.status(), StatusCode::GONE);

    // Nothing was queued, edited or removed.
    let stored = df_db::list_undelivered_messages(&app.pool, task.id)
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, message.id);
}

#[tokio::test]
async fn the_artifact_endpoints_of_a_deleted_task_answer_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    // An artifact of the task, stored before the deletion.
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)\n         VALUES ($1, 'findings.md', 'text', 'text/markdown', 10, convert_to('# Findings', 'UTF8'), $2)",
    )
    .bind(task.id.as_uuid())
    .bind(format!("{:0>64}", 10))
    .execute(&app.pool)
    .await
    .unwrap();
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    delete(&app, &task.key).await;

    for uri in [
        format!("/tasks/{}/artifacts", task.key),
        format!("/tasks/{}/artifacts/findings.md", task.key),
        format!("/tasks/{}/artifacts/findings.md/raw", task.key),
    ] {
        let response = app.get(&uri, &cookie).await;
        assert_eq!(response.status(), StatusCode::GONE, "{uri}");
    }
    // The artifact row is still stored; the endpoints refuse to serve it.
    let artifacts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM task_artifacts WHERE task_id = $1")
            .bind(task.id.as_uuid())
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(artifacts, 1, "the purge has not run");
}

// The stored memory block of a deleted task's run is content of the deleted task: the endpoint
// answers 410 Gone, also before the purge removed it (spec `agent-memory`, design D9).
#[tokio::test]
async fn the_memory_block_of_a_deleted_task_answers_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    let run = RunId::from_uuid(insert_run(&app.pool, task.id, 1, "succeeded").await);
    // A stored block, so the endpoint would serve it without the deleted-task guard.
    let user = df_db::users::upsert_user(&app.pool, "https://idp.test", "sub-1", "Peter")
        .await
        .unwrap();
    let peter = Principal::human(user, "Peter");
    let text = MemoryText::parse("Runner is cold", "Some content").unwrap();
    memories::create(
        &app.pool,
        Actor {
            principal: &peter,
            roles: &[],
        },
        &NewMemory {
            project: ProjectId::from_uuid(seed.project),
            persona: None,
            text: &text,
            pinned: true,
        },
    )
    .await
    .unwrap();
    memories::ensure_run_memory_context(&app.pool, run)
        .await
        .unwrap();
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    delete(&app, &task.key).await;

    let response = app
        .get_htmx(
            &format!("/tasks/{}/runs/{run}/memory-block", task.key),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::GONE);
    // The block is still stored; the endpoint refuses to serve it, not because it is gone.
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM run_memory_context WHERE run_id = $1")
            .bind(run.as_uuid())
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(stored, 1, "the purge has not run");
}

// The actions of a deleted task are refused like its content endpoints: `410 Gone` instead of
// an error page (`task-retention`, "Deleted tasks are final").
#[tokio::test]
async fn the_actions_of_a_deleted_task_answer_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = deleted_task(&app, &seed).await;

    let rename = app
        .post(
            &format!("/tasks/{}/title", task.key),
            &form(&[("title", "new title")]),
            &cookie,
        )
        .await;
    assert_eq!(rename.status(), StatusCode::GONE);

    let done = app
        .post(&format!("/tasks/{}/done", task.key), &form(&[]), &cookie)
        .await;
    assert_eq!(done.status(), StatusCode::GONE);

    let cancel = app
        .post(&format!("/tasks/{}/cancel", task.key), &form(&[]), &cookie)
        .await;
    assert_eq!(cancel.status(), StatusCode::GONE);
}

// The actions of a deleted chat answer `410 Gone` too (spec `task-retention`, "Deleted tasks
// are final").
#[tokio::test]
async fn the_actions_of_a_deleted_chat_answer_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = deleted_chat(&app, &seed).await;

    let rename = app
        .post(
            &format!("/chats/{}/title", chat.key),
            &form(&[("title", "new topic")]),
            &cookie,
        )
        .await;
    assert_eq!(rename.status(), StatusCode::GONE);

    let unarchive = app
        .post(
            &format!("/chats/{}/unarchive", chat.key),
            &form(&[]),
            &cookie,
        )
        .await;
    assert_eq!(unarchive.status(), StatusCode::GONE);
}
