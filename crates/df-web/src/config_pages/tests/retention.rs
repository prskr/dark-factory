//! Tests of the "Task retention" group of the project settings and its endpoint
//! (`task-retention` 7.4, spec `task-ui`, "Retention settings of a project"; design D8): the
//! period select for admins, the read-only state and the `403` for other board members, the due
//! list with its Keep action, and the save confirmation that names the newly due tasks.

use axum::http::StatusCode;
use df_core::TaskStatus;

use super::audit;
use crate::testkit::{
    TestApp, form, header_str, insert_run, new_chat, new_task, seed, set_task_status, text,
};

/// A completed task with a terminal run, closed `days` ago.
async fn closed_task(
    app: &TestApp,
    seed: &crate::testkit::Seed,
    title: &str,
    days: i64,
) -> df_db::TaskRow {
    let task = new_task(&app.pool, seed, title).await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    sqlx::query("UPDATE tasks SET closed_at = now() - $2 * interval '1 day' WHERE id = $1")
        .bind(task.id.as_uuid())
        .bind(days)
        .execute(&app.pool)
        .await
        .unwrap();
    task
}

/// Sets the instance retention period, changed `changed_days_ago` days ago.
async fn set_instance_period(app: &TestApp, days: i32, changed_days_ago: i64) {
    sqlx::query(
        "UPDATE instance_retention SET delete_after_days = $1, changed_at = now() - $2 * interval '1 day'",
    )
    .bind(days)
    .bind(changed_days_ago)
    .execute(&app.pool)
    .await
    .unwrap();
}

/// The stored own period of the project.
async fn stored_period(app: &TestApp) -> Option<i32> {
    sqlx::query_scalar("SELECT task_retention_days FROM projects WHERE key = 'DF'")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

// The General tab shows the group with the select and the hint to an admin.
#[tokio::test]
async fn the_group_shows_the_period_select_and_the_hint_to_an_admin() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    seed(&app.pool).await;
    set_instance_period(&app, 180, 30).await;

    let html = text(app.get("/projects/DF", &cookie).await).await;

    assert!(html.contains("Task retention"), "{html}");
    assert!(html.contains("Delete closed tasks after"), "{html}");
    for option in ["Instance default", "Own period", "Never"] {
        assert!(html.contains(option), "{option}: {html}");
    }
    assert!(
        html.contains("Instance default: 180 days."),
        "the hint names the instance period: {html}"
    );
    assert!(
        html.contains("A shorter period never deletes earlier than 7 days after saving."),
        "{html}"
    );
    assert!(
        html.contains("hx-post=\"/projects/DF/retention\""),
        "the Save button posts to the endpoint: {html}"
    );
    assert!(
        html.contains("<form id=\"retention-form\"></form>"),
        "the anchor form sits next to the project form: {html}"
    );
}

// Scenario "Board member without admin" (spec `task-ui`): the period is read-only, the hint says
// only an admin can change it, the due list with Keep is available, and a save answers 403.
#[tokio::test]
async fn a_board_member_sees_the_period_read_only_and_cannot_save() {
    let app = TestApp::new().await;
    let member = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 180, 30).await;
    closed_task(&app, &seed, "Due soon", 175).await;

    let html = text(app.get("/projects/DF", &member).await).await;

    assert!(
        html.contains("Instance default · 180 days"),
        "the dimmed select shows the effective period: {html}"
    );
    assert!(
        html.contains("Only an admin can change the period."),
        "{html}"
    );
    assert!(
        html.contains("<label for=\"retention-mode\""),
        "the read-only select has an accessible name: {html}"
    );
    assert!(
        html.contains("Due in the next 7 days"),
        "the due list is available: {html}"
    );
    assert!(html.contains("Keep"), "{html}");

    let response = app
        .post(
            "/projects/DF/retention",
            &form(&[("action", "save"), ("mode", "own"), ("days", "30")]),
            &member,
        )
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(stored_period(&app).await, None, "nothing was stored");
}

// The due list shows the trees due within 7 days with key, title link, due date and Keep; a tree
// due later is not listed (spec `task-retention`, "Deletion preview").
#[tokio::test]
async fn the_due_list_shows_the_trees_due_within_seven_days() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 30).await;
    let due = closed_task(&app, &seed, "Due soon", 25).await;
    let later = closed_task(&app, &seed, "Due later", 10).await;

    let html = text(app.get("/projects/DF", &cookie).await).await;

    assert!(html.contains("Due in the next 7 days"), "{html}");
    assert!(html.contains(&due.key.to_string()), "{html}");
    assert!(
        html.contains(&format!("href=\"/tasks/{}\"", due.key)),
        "the title links to the task page: {html}"
    );
    assert!(html.contains("Due soon"), "{html}");
    assert!(
        !html.contains(&later.key.to_string()),
        "a tree due in 20 days is not listed: {html}"
    );
}

// Scenario "Project sets its own period" (spec `task-ui`): saving a shorter period asks for
// confirmation first, naming how many tasks become due and when; nothing is stored yet.
#[tokio::test]
async fn a_shorter_period_asks_for_confirmation_with_the_count() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 180, 30).await;
    closed_task(&app, &seed, "One", 60).await;
    closed_task(&app, &seed, "Two", 60).await;
    // Closed 10 days ago: due in 20 days under 30, after the grace end — not counted.
    closed_task(&app, &seed, "Later", 10).await;

    let response = app
        .post(
            "/projects/DF/retention",
            &form(&[("action", "save"), ("mode", "own"), ("days", "30")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("Delete after 30 days?"), "{html}");
    assert!(
        html.contains("2 tasks of project DF become due on"),
        "{html}"
    );
    assert!(html.contains("7 days from now"), "{html}");
    assert!(
        html.contains("Nothing is deleted earlier. Tasks you keep are not deleted."),
        "{html}"
    );
    assert_eq!(
        stored_period(&app).await,
        None,
        "the confirmation stores nothing yet"
    );
}

// The confirmed save stores the period, answers with the re-rendered group and closes the dialog;
// the settings then show the own period and the due list.
#[tokio::test]
async fn the_confirmed_save_stores_the_period_and_shows_the_due_list() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 180, 30).await;
    let task = closed_task(&app, &seed, "Due soon", 60).await;

    let response = app
        .post(
            "/projects/DF/retention",
            &form(&[
                ("action", "save"),
                ("mode", "own"),
                ("days", "30"),
                ("confirm", "true"),
            ]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(header_str(&response, "hx-retarget"), "#project-retention");
    assert_eq!(header_str(&response, "hx-reswap"), "outerHTML");
    assert_eq!(header_str(&response, "hx-trigger"), "modal-close");
    let html = text(response).await;
    assert!(
        html.contains("value=\"own\" selected"),
        "the select shows the own period: {html}"
    );
    assert!(html.contains("Due in the next 7 days"), "{html}");
    assert!(html.contains(&task.key.to_string()), "{html}");
    assert_eq!(stored_period(&app).await, Some(30));
    let audits = audit(&app, "project.update").await;
    assert_eq!(audits.len(), 1, "the change is audited: {audits:?}");
    assert_eq!(
        audits[0]["after"]["task_retention_days"],
        serde_json::json!(30)
    );
}

// A lengthening starts no grace: it saves at once, without a confirmation.
#[tokio::test]
async fn a_lengthening_saves_without_a_confirmation() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 180, 30).await;
    closed_task(&app, &seed, "Due soon", 60).await;
    app.post(
        "/projects/DF/retention",
        &form(&[
            ("action", "save"),
            ("mode", "own"),
            ("days", "30"),
            ("confirm", "true"),
        ]),
        &cookie,
    )
    .await;

    let response = app
        .post(
            "/projects/DF/retention",
            &form(&[("action", "save"), ("mode", "own"), ("days", "90")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(!html.contains("<dialog"), "no confirmation: {html}");
    assert_eq!(stored_period(&app).await, Some(90));
}

// "Own period" without a number of days is refused with the message in place.
#[tokio::test]
async fn own_period_without_days_is_refused() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    seed(&app.pool).await;
    set_instance_period(&app, 180, 30).await;

    let response = app
        .post(
            "/projects/DF/retention",
            &form(&[("action", "save"), ("mode", "own")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let html = text(response).await;
    assert!(
        html.contains("Own period needs a number of days above 0."),
        "{html}"
    );
    assert_eq!(stored_period(&app).await, None);
}

// Scenario "Kept task" (spec `task-retention`, "Keep a task"): a board member keeps a due tree
// from the list; it leaves the list and the exemption is audited.
#[tokio::test]
async fn a_board_member_keeps_a_due_tree() {
    let app = TestApp::new().await;
    let member = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 30).await;
    let task = closed_task(&app, &seed, "Due soon", 25).await;

    let response = app
        .post(
            "/projects/DF/retention",
            &form(&[("action", "keep"), ("task", &task.key.to_string())]),
            &member,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(header_str(&response, "hx-retarget"), "#project-retention");
    let html = text(response).await;
    assert!(
        !html.contains(&task.key.to_string()),
        "the kept tree leaves the list: {html}"
    );
    let held: bool = sqlx::query_scalar("SELECT retention_hold FROM tasks WHERE id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(held, "the exemption is stored");
    let audits = audit(&app, "task.retention_hold").await;
    assert_eq!(audits.len(), 1, "the Keep is audited: {audits:?}");
    assert_eq!(audits[0]["hold"], serde_json::json!(true));
}

// An archived chat due soon is listed with a link to its chat page.
#[tokio::test]
async fn an_archived_chat_due_soon_links_to_the_chat_page() {
    let app = TestApp::new().await;
    let cookie = app.login_admin().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 30).await;
    let chat = new_chat(&app.pool, &seed, "Plan the release").await;
    set_task_status(&app.pool, chat.id, TaskStatus::Waiting).await;
    df_db::chats::archive_chat(&app.pool, chat.id, crate::testkit::actor().0)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET closed_at = now() - interval '25 days' WHERE id = $1")
        .bind(chat.id.as_uuid())
        .execute(&app.pool)
        .await
        .unwrap();

    let html = text(app.get("/projects/DF", &cookie).await).await;

    assert!(html.contains("Due in the next 7 days"), "{html}");
    assert!(
        html.contains(&format!("href=\"/chats/{}\"", chat.key)),
        "the row links to the chat page: {html}"
    );
}
