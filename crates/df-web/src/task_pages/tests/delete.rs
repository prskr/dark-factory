//! The task menu, the delete confirmation with "Export first", the export warning and the
//! deleted task page (`task-retention` 7.1, spec `task-ui` "Task menu", "Delete action",
//! "Export action", "Deleted task page"; spec `task-export` "Export warning").

use axum::http::StatusCode;
use df_core::{TaskStatus, UserId};

use crate::testkit::{
    Seed, TestApp, insert_run, new_subtask, new_task, seed, set_task_status, text,
};

/// Deletes the task `key` as a board member would from its page.
async fn delete(app: &TestApp, key: &df_core::TaskKey) {
    let mut tx = app.pool.begin().await.unwrap();
    df_db::task_retention::delete_task(
        &mut tx,
        key,
        &df_core::Principal::human(UserId::new(), "Peter"),
        df_db::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// A completed task with a terminal run.
async fn completed_task(app: &TestApp, seed: &Seed, title: &str) -> df_db::TaskRow {
    let task = new_task(&app.pool, seed, title).await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    task
}

/// The tag of the button with this label inside `html`.
fn button_with_label<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html
        .find(&format!(">{label}<"))
        .unwrap_or_else(|| panic!("no button labeled {label}: {html}"));
    let start = html[..at].rfind("<button").unwrap();
    let end = html[at..].find('>').unwrap() + at;
    &html[start..end]
}

// Scenario "Menu of a completed task" and "Delete without retention" (`task-ui`): the menu
// lists Export, Reset workspace and Delete in this order, and Delete is enabled on an instance
// without a retention period.
#[tokio::test]
async fn the_task_menu_lists_export_reset_workspace_and_delete_enabled_without_retention() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    completed_task(&app, &seed, "t").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;

    assert!(html.contains("aria-label=\"Task menu\""), "{html}");
    let export = html.find(">Export<").unwrap();
    let reset = html.find(">Reset workspace<").unwrap();
    let delete = html.find(">Delete<").unwrap();
    assert!(export < reset && reset < delete, "{html}");
    let delete_button = button_with_label(&html, "Delete");
    assert!(!delete_button.contains("disabled"), "{delete_button}");
    assert!(
        delete_button.contains("$refs.deleteDialog.showModal()"),
        "{delete_button}"
    );
    // No retention period is configured: the Delete action is offered and enabled all the same.
    let days: i32 = sqlx::query_scalar("SELECT delete_after_days FROM instance_retention")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(days, 0, "the instance period is off by default");
}

// Scenario "Delete disabled in the menu" (`task-ui`): a running subtask disables Delete with a
// tooltip that names it.
#[tokio::test]
async fn delete_is_disabled_with_a_tooltip_while_a_subtask_runs() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = completed_task(&app, &seed, "p").await;
    let subtask = new_subtask(&app.pool, &seed, "s", parent.id).await;
    insert_run(&app.pool, subtask.id, 1, "running").await;
    set_task_status(&app.pool, subtask.id, TaskStatus::Running).await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;

    let delete_button = button_with_label(&html, "Delete");
    assert!(delete_button.contains("disabled"), "{delete_button}");
    assert!(
        delete_button.contains("aria-describedby=\"task-delete-reason\""),
        "the disabled button names the reason: {delete_button}"
    );
    assert!(
        html.contains("id=\"task-delete-reason\""),
        "the tooltip carries the id: {html}"
    );
    assert!(
        html.contains("DF-2 is still running"),
        "the tooltip names the blocking subtask: {html}"
    );
    assert!(!html.contains("$refs.deleteDialog.showModal()"), "{html}");
}

// Scenario "Confirmation layout" and "Confirm names the subtasks" (`task-ui`): the dialog names
// what is removed and what stays, lists the subtasks deleted with the task and offers
// "Export first".
#[tokio::test]
async fn the_delete_confirmation_names_removed_stays_and_the_subtasks() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = completed_task(&app, &seed, "p").await;
    for title in ["s1", "s2"] {
        let subtask = new_subtask(&app.pool, &seed, title, parent.id).await;
        insert_run(&app.pool, subtask.id, 1, "succeeded").await;
        set_task_status(&app.pool, subtask.id, TaskStatus::Completed).await;
    }

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let dialog = &html[html.find("x-ref=\"deleteDialog\"").unwrap()..];
    let dialog = &dialog[..dialog.find("</dialog>").unwrap()];

    assert!(dialog.contains("Delete DF-1?"), "{dialog}");
    assert!(
        dialog.contains("Deletes DF-1 and its subtasks. This cannot be undone."),
        "{dialog}"
    );
    assert!(dialog.contains("Removed"), "{dialog}");
    assert!(
        dialog.contains("Transcript, messages, artifacts, workspace"),
        "{dialog}"
    );
    assert!(dialog.contains("Stays"), "{dialog}");
    assert!(
        dialog.contains("Title, status, PR link, run numbers"),
        "{dialog}"
    );
    assert!(dialog.contains("Deleted with it"), "{dialog}");
    assert!(dialog.contains("DF-2"), "{dialog}");
    assert!(dialog.contains("DF-3"), "{dialog}");
    assert!(dialog.contains("href=\"/tasks/DF-2\""), "{dialog}");
    assert!(dialog.contains("href=\"/tasks/DF-2/export\""), "{dialog}");
    assert!(
        dialog.contains("“Export first” exports DF-1 only, not its subtasks."),
        "{dialog}"
    );
    assert!(dialog.contains(">Export first<"), "{dialog}");
    assert!(dialog.contains(">Cancel<"), "{dialog}");
    assert!(dialog.contains(">Delete<"), "{dialog}");
    assert!(
        dialog.contains("hx-post=\"/tasks/DF-1/delete\""),
        "{dialog}"
    );
}

// A task without subtasks has no "Deleted with it" block.
#[tokio::test]
async fn the_delete_confirmation_without_subtasks_has_no_deleted_with_it_block() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    completed_task(&app, &seed, "t").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let dialog = &html[html.find("x-ref=\"deleteDialog\"").unwrap()..];
    let dialog = &dialog[..dialog.find("</dialog>").unwrap()];

    assert!(
        dialog.contains("Deletes DF-1. This cannot be undone."),
        "{dialog}"
    );
    assert!(!dialog.contains("Deleted with it"), "{dialog}");
}

// The delete confirmation lists the whole subtree a delete removes, grandchildren included
// (spec `task-ui`, "Delete action": list the subtasks deleted with the task).
#[tokio::test]
async fn the_delete_confirmation_lists_the_whole_subtree_with_grandchildren() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = completed_task(&app, &seed, "p").await;
    let subtask = new_subtask(&app.pool, &seed, "s", parent.id).await;
    insert_run(&app.pool, subtask.id, 1, "succeeded").await;
    set_task_status(&app.pool, subtask.id, TaskStatus::Completed).await;
    let grandchild = new_subtask(&app.pool, &seed, "g", subtask.id).await;
    insert_run(&app.pool, grandchild.id, 1, "succeeded").await;
    set_task_status(&app.pool, grandchild.id, TaskStatus::Completed).await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let dialog = &html[html.find("x-ref=\"deleteDialog\"").unwrap()..];
    let dialog = &dialog[..dialog.find("</dialog>").unwrap()];

    assert!(dialog.contains("Deleted with it"), "{dialog}");
    assert!(dialog.contains("DF-2"), "the subtask: {dialog}");
    assert!(dialog.contains("DF-3"), "the grandchild: {dialog}");
    assert!(dialog.contains("href=\"/tasks/DF-3\""), "{dialog}");
    assert!(dialog.contains("href=\"/tasks/DF-3/export\""), "{dialog}");
}

// Scenario "Export running" and "Export failed text" (`task-ui`): while "Export first" downloads,
// Delete is disabled and the hint says when it is enabled again; a failed export says so and
// offers "Export first" again.
#[tokio::test]
#[expect(
    deprecated,
    reason = "legacy: compares script text, to be replaced by a browser test"
)]
async fn export_first_disables_delete_while_exporting_and_offers_it_again_after_a_failure() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    completed_task(&app, &seed, "t").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let dialog = &html[html.find("x-ref=\"deleteDialog\"").unwrap()..];
    let dialog = &dialog[..dialog.find("</dialog>").unwrap()];

    // The component and its state drive the button labels, the hints and the disabled Delete.
    assert!(dialog.contains("x-data=\"deleteDialog("), "{dialog}");
    assert!(
        dialog.contains("&quot;exportUrl&quot;:&quot;/tasks/DF-1/export&quot;"),
        "{dialog}"
    );
    let export_first = button_with_label(dialog, "Export first");
    assert!(
        export_first.contains(":disabled=\"exporting\""),
        "{export_first}"
    );
    assert!(export_first.contains("exportFirst()"), "{export_first}");
    let delete = button_with_label(dialog, "Delete");
    assert!(delete.contains(":disabled=\"exporting\""), "{delete}");
    assert!(dialog.contains("Exporting…"), "{dialog}");
    assert!(
        dialog.contains("Preparing DF-1.zip. Delete is enabled when the download is complete."),
        "{dialog}"
    );
    assert!(
        dialog.contains("Export failed. Nothing was deleted. Press “Export first” to try again."),
        "{dialog}"
    );

    // The component downloads the archive and reports a failure.
    let script = crate::assets::script_source("deleteDialog.ts");
    assert!(script.contains("fetch(args.exportUrl)"), "{script}");
    assert!(script.contains("this.failed = true"), "{script}");
}

// Scenario "Export dialog" (`task-export`): the warning names the secrets and that no import is
// promised, and its Download button loads the archive.
#[tokio::test]
async fn the_export_warning_names_the_secrets_and_the_missing_import() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    completed_task(&app, &seed, "t").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let dialog = &html[html.find("x-ref=\"exportDialog\"").unwrap()..];
    let dialog = &dialog[..dialog.find("</dialog>").unwrap()];

    assert!(dialog.contains("Export DF-1?"), "{dialog}");
    assert!(
        dialog.contains("including secrets that were pasted or printed"),
        "{dialog}"
    );
    assert!(
        dialog.contains("there is no way to read an archive back into Dark Factory"),
        "{dialog}"
    );
    assert!(dialog.contains(">Cancel<"), "{dialog}");
    assert!(dialog.contains("href=\"/tasks/DF-1/export\""), "{dialog}");
    assert!(dialog.contains(">Download<"), "{dialog}");
}

// Scenario "Confirm delete" (`task-ui`): the delete tombstones the task in the same request and
// the page reloads as the deleted task page.
#[tokio::test]
async fn deleting_a_completed_task_tombstones_it_and_reloads_the_deleted_page() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "Plan the release").await;

    let response = app.post("/tasks/DF-1/delete", "", &cookie).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        crate::testkit::header_str(&response, "HX-Redirect"),
        "/tasks/DF-1"
    );

    // The tombstone: deleted_at and deleted_by are set, the long texts are cleared.
    let (deleted, description): (bool, String) =
        sqlx::query_as("SELECT deleted_at IS NOT NULL, description FROM tasks WHERE id = $1")
            .bind(task.id.as_uuid())
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(deleted);
    assert!(description.is_empty());
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'task.delete' AND resource_id = 'DF-1'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(audits, 1);

    // Scenario "Open a deleted task" (`task-ui`): the page shows the banner, the title and the
    // runs, and no transcript, message input or task menu.
    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    assert_eq!(
        app.get("/tasks/DF-1", &cookie).await.status(),
        StatusCode::OK
    );
    assert!(html.contains("Deleted on "), "{html}");
    assert!(html.contains("by Peter"), "{html}");
    assert!(
        html.contains("transcript, messages and artifacts were removed"),
        "{html}"
    );
    assert!(html.contains("Plan the release"), "{html}");
    assert!(html.contains("run-card-"), "{html}");
    assert!(!html.contains("aria-label=\"Task menu\""), "{html}");
    assert!(!html.contains("id=\"message\""), "no message input: {html}");
    assert!(
        !html.contains("hx-sse:connect=\"/tasks/DF-1/events"),
        "{html}"
    );
    assert!(!html.contains("Rename task"), "{html}");
}

// Scenario "Open subtask" (`task-retention`, "Deletable tasks"): the delete is refused with the
// reason naming the blocking subtask, and nothing is deleted.
#[tokio::test]
async fn deleting_a_task_with_a_running_subtask_is_refused_with_the_reason() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = completed_task(&app, &seed, "p").await;
    let subtask = new_subtask(&app.pool, &seed, "s", parent.id).await;
    insert_run(&app.pool, subtask.id, 1, "running").await;
    set_task_status(&app.pool, subtask.id, TaskStatus::Running).await;

    let response = app.post("/tasks/DF-1/delete", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = text(response).await;
    assert!(body.contains("DF-2"), "{body}");
    let deleted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tasks WHERE deleted_at IS NOT NULL")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(deleted, 0, "a refused delete changes nothing");
}

// A deleted task is final: a second delete is refused.
#[tokio::test]
async fn deleting_an_already_deleted_task_is_refused() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "t").await;
    delete(&app, &task.key).await;

    let response = app.post("/tasks/DF-1/delete", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
}

// The deleted page shows the runs with their outcome, times and usage, and no run detail text
// (spec `task-ui`, "Deleted task page"; the Memory section without counts and "Show block" is
// covered in `memory.rs`).
#[tokio::test]
async fn the_deleted_page_shows_runs_and_usage_without_detail_text() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    let run = insert_run(&app.pool, task.id, 1, "succeeded").await;
    crate::testkit::add_usage(&app.pool, run, Some("opus"), [10, 5, 2, 1]).await;
    sqlx::query("UPDATE runs SET detail = 'a long failure reason', ended_at = now() WHERE id = $1")
        .bind(run)
        .execute(&app.pool)
        .await
        .unwrap();
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    delete(&app, &task.key).await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;

    assert!(html.contains("#1"), "{html}");
    assert!(html.contains("opus"), "{html}");
    assert!(
        !html.contains("a long failure reason"),
        "the tombstone cleared the detail text: {html}"
    );
    assert!(!html.contains("Stop run"), "{html}");
}

// Scenario "Deleted failed task" (spec `task-ui`): the deleted page of a failed task shows its
// final status, without a menu.
#[tokio::test]
async fn the_deleted_page_of_a_failed_task_shows_its_final_status() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    insert_run(&app.pool, task.id, 1, "failed").await;
    set_task_status(&app.pool, task.id, TaskStatus::Failed).await;
    delete(&app, &task.key).await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;

    assert!(html.contains("Deleted on "), "{html}");
    assert!(
        html.contains(">Failed<") || html.contains(">failed<"),
        "the final status: {html}"
    );
    assert!(
        !html.contains("aria-label=\"Task menu\""),
        "no task menu: {html}"
    );
}

// The delete endpoint serves the chat section too (design D9); the chat page itself still
// answers 410 until section 7.5 renders the deleted chat page.
#[tokio::test]
async fn the_delete_endpoint_serves_chats() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = crate::testkit::new_chat(&app.pool, &seed, "Plan it").await;
    set_task_status(&app.pool, chat.id, TaskStatus::Waiting).await;
    df_db::chats::archive_chat(&app.pool, chat.id, crate::testkit::actor().0)
        .await
        .unwrap();

    let response = app
        .post(&format!("/chats/{}/delete", chat.key), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        crate::testkit::header_str(&response, "HX-Redirect"),
        format!("/chats/{}", chat.key)
    );
    let deleted: bool =
        sqlx::query_scalar("SELECT deleted_at IS NOT NULL FROM tasks WHERE id = $1")
            .bind(chat.id.as_uuid())
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(deleted);
}

// A key of the other section is not found.
#[tokio::test]
async fn the_delete_endpoint_refuses_a_key_of_the_other_section() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = crate::testkit::new_chat(&app.pool, &seed, "Plan it").await;

    let response = app
        .post(&format!("/tasks/{}/delete", chat.key), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
