//! Resetting the workspace of a task (`iter2-task-volume-lifecycle`, design D2).

use axum::http::StatusCode;
use df_core::TaskVolumeSpec;
use df_core::testing::SandboxCall;

use super::set_status;
use crate::testkit::{TestApp, insert_run, new_read_only_subtask, new_task, seed, text};

async fn count(app: &TestApp, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(&app.pool).await.unwrap()
}

async fn volume_deleted(app: &TestApp) -> bool {
    count(
        app,
        "SELECT count(*) FROM tasks WHERE volume_deleted_at IS NOT NULL",
    )
    .await
        == 1
}

async fn reset_audits(app: &TestApp) -> i64 {
    count(
        app,
        "SELECT count(*) FROM audit_log WHERE action = 'task.reset_workspace'",
    )
    .await
}

/// The status entry of the details list.
fn status_entry(html: &str) -> &str {
    let dl = &html[html.find("<dl ").unwrap()..];
    &dl[..dl.find("</dl>").unwrap()]
}

#[tokio::test]
async fn resetting_a_waiting_task_deletes_its_volume_audits_and_marks_it() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_status(&app, "waiting").await;

    let response = app.post("/tasks/DF-1/reset-workspace", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(text(response).await.contains("id=\"task-details\""));
    assert_eq!(
        app.provider.calls(),
        vec![SandboxCall::DeleteTaskVolume(TaskVolumeSpec::for_task(
            "DF-1".parse().unwrap()
        ))]
    );
    assert_eq!(reset_audits(&app).await, 1);
    assert!(volume_deleted(&app).await);
}

#[tokio::test]
async fn resetting_is_refused_while_a_run_is_preparing_and_keeps_the_volume() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    insert_run(&app.pool, task.id, 1, "preparing").await;
    set_status(&app, "running").await;

    let response = app.post("/tasks/DF-1/reset-workspace", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(text(response).await.contains("id=\"task-details\""));
    assert!(app.provider.calls().is_empty());
    assert_eq!(reset_audits(&app).await, 0);
    assert!(!volume_deleted(&app).await);
}

// Scenario "Reset request for a read-only subtask" (`task-management`).
#[tokio::test]
async fn resetting_a_read_only_subtask_is_a_conflict_without_audit_or_deletion() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let base = new_task(&app.pool, &seed, "t").await;
    let task = new_read_only_subtask(&app.pool, &seed, "look", &base).await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_status(&app, "waiting").await;

    let response = app.post("/tasks/DF-2/reset-workspace", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(text(response).await.contains("id=\"task-details\""));
    assert!(app.provider.calls().is_empty());
    assert_eq!(reset_audits(&app).await, 0);
    assert!(!volume_deleted(&app).await);
}

#[tokio::test]
async fn resetting_an_unknown_task_is_not_found() {
    let app = TestApp::new().await;
    let cookie = app.login().await;

    let response = app.post("/tasks/DF-9/reset-workspace", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn resetting_a_task_deleted_meanwhile_is_not_found() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "t").await;
    // The task is gone once the reset waits for its row lock.
    let mut delete = app.pool.begin().await.unwrap();
    sqlx::query("DELETE FROM tasks WHERE key = 'DF-1'")
        .execute(&mut *delete)
        .await
        .unwrap();

    let (response, ()) = tokio::join!(
        app.post("/tasks/DF-1/reset-workspace", "", &cookie),
        async {
            df_test_postgres::wait_for_lock_wait(&app.pool).await;
            delete.commit().await.unwrap();
        }
    );

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(app.provider.calls().is_empty());
    assert_eq!(reset_audits(&app).await, 0);
}

#[tokio::test]
async fn a_failed_volume_deletion_shows_an_inline_error_and_writes_neither_marker_nor_audit_entry()
{
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "t").await;
    set_status(&app, "waiting").await;
    app.provider
        .push_delete_volume_result(Err(df_core::ProviderError::Backend("down".into())));

    let response = app.post("/tasks/DF-1/reset-workspace", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let html = text(response).await;
    assert!(html.starts_with("<div id=\"task-details\""), "{html}");
    assert!(
        html.contains("role=\"alert\">The workspace could not be reset. Try again later.<"),
        "{html}"
    );
    assert!(!volume_deleted(&app).await);
    assert_eq!(reset_audits(&app).await, 0);
}

#[tokio::test]
async fn the_task_menu_offers_reset_workspace_between_export_and_delete_with_a_confirmation_that_names_the_loss()
 {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_status(&app, "waiting").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;

    // The menu lists Export, Reset workspace and Delete in this order (spec `task-ui`,
    // "Task menu"); Reset workspace left the status select ("Reset workspace action").
    let export = html.find(">Export<").unwrap();
    let reset = html.find(">Reset workspace<").unwrap();
    let delete = html.find(">Delete<").unwrap();
    assert!(export < reset && reset < delete, "{html}");
    let dl = status_entry(&html);
    assert!(!dl.contains("Reset workspace"), "{dl}");
    // Neutral, not red like "Delete".
    let item = &html[..reset];
    let item = &item[item.rfind("<button").unwrap()..];
    assert!(
        item.contains("text-text") && !item.contains("text-failed") && !item.contains("disabled"),
        "{item}"
    );
    assert!(item.contains("$refs.resetDialog.showModal()"), "{item}");
    let dialog = &html[html.find("x-ref=\"resetDialog\"").unwrap()..];
    let dialog = &dialog[..dialog.find("</dialog>").unwrap()];
    assert!(dialog.contains("Reset workspace of DF-1?"), "{dialog}");
    assert!(dialog.contains(
        "This deletes the task's volume with its clone and build caches. The next run clones the repository again and restores the WIP snapshot if there is one."
    ));
    assert!(dialog.contains(
        "Lost for good: commits that were not pushed and uncommitted changes without a WIP snapshot."
    ));
    assert!(dialog.contains(">Keep workspace<") && dialog.contains(">Reset workspace<"));
    // Both paragraphs in the normal text colour and weight, 15 px on a phone.
    let paragraphs: Vec<&str> = dialog
        .match_indices("<p ")
        .map(|(i, _)| &dialog[i..])
        .collect();
    assert_eq!(paragraphs.len(), 2, "{dialog}");
    for p in paragraphs {
        let tag = &p[..p.find('>').unwrap()];
        assert!(
            tag.contains("font-normal")
                && tag.contains("max-md:text-lead")
                && !tag.contains("text-muted"),
            "{tag}"
        );
    }
    // Nothing is posted before the button inside the dialog is used.
    assert_eq!(
        html.matches("hx-post=\"/tasks/DF-1/reset-workspace\"")
            .count(),
        1
    );
    assert_eq!(
        dialog
            .matches("hx-post=\"/tasks/DF-1/reset-workspace\"")
            .count(),
        1
    );
}

#[tokio::test]
#[cfg_attr(
    not(df_web_styles),
    ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
)]
async fn opening_the_status_menu_makes_the_phone_sheet_full_height() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "t").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let dl = status_entry(&html);

    let select = &dl[dl.find("aria-haspopup=\"true\"").unwrap()..];
    let select = &select[..select.find('>').unwrap()];
    assert!(
        select.contains("x-on:click=\"open = !open; if (open) sheet = 'full'\""),
        "{select}"
    );
    // The sheet the menu sits in: 90 % of the screen when full.
    assert!(
        crate::app_css()
            .unwrap()
            .contains(".ws-details[data-size=full]{height:90dvh}")
    );
}

#[tokio::test]
async fn a_task_with_a_read_only_workspace_offers_no_reset_workspace() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let base = new_task(&app.pool, &seed, "t").await;
    let task = new_read_only_subtask(&app.pool, &seed, "look", &base).await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_status(&app, "waiting").await;

    let html = text(app.get("/tasks/DF-2", &cookie).await).await;

    assert!(
        html.contains(">Export<"),
        "the rest of the menu stays: {html}"
    );
    assert!(html.contains(">Delete<"), "{html}");
    assert!(!html.contains("Reset workspace"), "{html}");
    assert!(!html.contains("resetDialog"), "{html}");
    assert!(!html.contains("/reset-workspace"), "{html}");
}

#[tokio::test]
async fn reset_workspace_is_disabled_with_a_hint_while_a_run_is_active() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    insert_run(&app.pool, task.id, 2, "running").await;
    set_status(&app, "running").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;

    let reset = html.find(">Reset workspace<").unwrap();
    let item = &html[..reset];
    let item = &item[item.rfind("<button").unwrap()..];
    assert!(item.contains("disabled"), "{item}");
    assert!(item.contains("title=\"Stop the run first\""), "{item}");
    assert!(!html.contains("resetDialog"), "{html}");
    assert!(!html.contains("/reset-workspace"), "{html}");
}

// Scenario "Plain status when completed" (`task-ui`, "Mark done action"): a completed task shows
// the plain status name without a menu; Reset workspace lives in the task menu.
#[tokio::test]
async fn a_completed_task_shows_the_plain_status_without_a_menu() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_status(&app, "completed").await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let dl = status_entry(&html);

    // The plain status name, as the badge shows it (lowercase, without underscores).
    assert!(dl.contains("<span>completed</span>"), "{dl}");
    assert!(!dl.contains("aria-haspopup"), "no status select: {dl}");
    assert!(
        !dl.contains(">Mark done<") && !dl.contains(">Cancel task…<"),
        "{dl}"
    );
    assert!(html.contains(">Reset workspace<"), "the task menu: {html}");
}
