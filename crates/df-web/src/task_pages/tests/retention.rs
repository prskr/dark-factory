//! The Retention block of the task details and the Keep exemption (`task-retention` 7.4, spec
//! `task-ui`, "Deletion date on the task page" and `task-retention`, "Deletion preview", "Keep a
//! task"; design D8).

use axum::http::StatusCode;
use df_core::{Principal, TaskStatus, UserId};

use crate::testkit::{
    Seed, TestApp, form, insert_run, new_subtask, new_task, seed, set_task_status, text,
};

/// A completed task with a terminal run, closed `days` ago.
async fn closed_task(app: &TestApp, seed: &Seed, title: &str, days: i64) -> df_db::TaskRow {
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

/// Sets the instance retention period, changed `changed_days_ago` days ago (0: just now).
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

/// The Retention block of the page, from its heading to the end of the details.
fn block(html: &str) -> Option<&str> {
    let at = html.find(">Retention<")?;
    let start = html[..at].rfind("<div").unwrap();
    Some(&html[start..])
}

// Without a retention period the block is absent (design D8: "absent when retention does not
// apply").
#[tokio::test]
async fn the_retention_block_is_absent_without_a_period() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    closed_task(&app, &seed, "t", 25).await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;

    assert!(block(&html).is_none(), "{html}");
}

// Scenario "Due in five days" (`task-retention`, "Deletion preview"): a task due within 7 days
// shows "Will be deleted on <date>" in the limited tone, with the Keep action.
#[tokio::test]
async fn the_block_shows_the_due_date_within_seven_days() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 100).await;
    closed_task(&app, &seed, "t", 25).await;
    // The expected date, read from the database clock: closed 25 days ago + 30 days.
    let expected: String =
        sqlx::query_scalar("SELECT to_char(now() + interval '5 days', 'YYYY-MM-DD')")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let block = block(&html).expect("the Retention block");

    assert!(
        block.contains(&format!("Will be deleted on {expected}")),
        "{block}"
    );
    assert!(block.contains("text-status-limited-fg"), "{block}");
    assert!(block.contains(">Keep<"), "{block}");
    assert!(
        block.contains("hx-post=\"/tasks/DF-1/retention-hold\""),
        "{block}"
    );
    // The block sits below the properties list.
    assert!(
        html.find(">Retention<").unwrap() > html.find("</dl>").unwrap(),
        "{html}"
    );
}

// A task due further out shows the block with the Keep action, but no date yet (the preview
// starts 7 days before the due date).
#[tokio::test]
async fn the_block_shows_no_date_further_out() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 100).await;
    closed_task(&app, &seed, "t", 10).await;

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let block = block(&html).expect("the Retention block");

    assert!(!block.contains("Will be deleted on"), "{block}");
    assert!(block.contains(">Keep<"), "{block}");
}

// The grace of a change: the due date never lies earlier than 7 days after the period was
// turned on (scenario "Retention turned on").
#[tokio::test]
async fn the_block_shows_the_grace_date_after_turning_retention_on() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 0).await;
    closed_task(&app, &seed, "t", 400).await;
    let expected: String =
        sqlx::query_scalar("SELECT to_char(now() + interval '7 days', 'YYYY-MM-DD')")
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let html = text(app.get("/tasks/DF-1", &cookie).await).await;
    let block = block(&html).expect("the Retention block");

    assert!(
        block.contains(&format!("Will be deleted on {expected}")),
        "{block}"
    );
}

// Scenario "Keep a task" (`task-retention`): Keep exempts the task, audited as
// `task.retention_hold`, and the block shows the kept state with the action to remove it.
#[tokio::test]
async fn keeping_a_task_shows_the_kept_state_and_audits() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 100).await;
    let task = closed_task(&app, &seed, "t", 25).await;

    let response = app
        .post(
            "/tasks/DF-1/retention-hold",
            &form(&[("hold", "on")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("id=\"task-details\""), "{html}");
    assert!(html.contains("Kept; not deleted automatically"), "{html}");
    assert!(html.contains(">Remove exemption<"), "{html}");
    assert!(!html.contains("Will be deleted on"), "{html}");
    let held: bool = sqlx::query_scalar("SELECT retention_hold FROM tasks WHERE id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(held);
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'task.retention_hold'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(audits, 1);

    // The page shows the kept state too, and the task stays out of the due trees.
    let page = text(app.get("/tasks/DF-1", &cookie).await).await;
    assert!(page.contains("Kept; not deleted automatically"), "{page}");
    let due: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks WHERE retention_hold")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(due, 1);
}

// Removing the exemption restores the due date (design D8).
#[tokio::test]
async fn removing_the_exemption_restores_the_due_date() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 100).await;
    let task = closed_task(&app, &seed, "t", 25).await;
    df_db::task_retention::set_retention_hold(
        &app.pool,
        task.id,
        true,
        &Principal::human(UserId::new(), "Peter"),
    )
    .await
    .unwrap();

    let response = app
        .post(
            "/tasks/DF-1/retention-hold",
            &form(&[("hold", "off")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("Will be deleted on"), "{html}");
    assert!(html.contains(">Keep<"), "{html}");
    let held: bool = sqlx::query_scalar("SELECT retention_hold FROM tasks WHERE id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(!held);
}

// A deleted task refuses the Keep change: its content endpoints answer 410 Gone.
#[tokio::test]
async fn the_hold_of_a_deleted_task_answers_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 100).await;
    let task = closed_task(&app, &seed, "t", 25).await;
    let mut tx = app.pool.begin().await.unwrap();
    df_db::task_retention::delete_task(
        &mut tx,
        &task.key,
        &Principal::human(UserId::new(), "Peter"),
        df_db::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let response = app
        .post(
            "/tasks/DF-1/retention-hold",
            &form(&[("hold", "on")]),
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::GONE);
}

// A task of a tree whose exemption another task holds names the holder with a link and offers
// Keep too: the Keep it sets is its own exemption (spec `task-ui`, "Deletion date on the task
// page"; `task-retention` D8).
#[tokio::test]
async fn a_task_of_a_tree_kept_elsewhere_names_the_holder_and_offers_keep() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    set_instance_period(&app, 30, 100).await;
    let parent = closed_task(&app, &seed, "p", 25).await;
    let subtask = new_subtask(&app.pool, &seed, "s", parent.id).await;
    insert_run(&app.pool, subtask.id, 1, "succeeded").await;
    set_task_status(&app.pool, subtask.id, TaskStatus::Completed).await;
    // The parent holds the exemption of the whole tree.
    df_db::task_retention::set_retention_hold(
        &app.pool,
        parent.id,
        true,
        &Principal::human(UserId::new(), "Peter"),
    )
    .await
    .unwrap();

    let html = text(app.get(&format!("/tasks/{}", subtask.key), &cookie).await).await;
    let block = block(&html).expect("the Retention block");

    assert!(block.contains("Kept by"), "{block}");
    assert!(
        block.contains(&format!("href=\"/tasks/{}\"", parent.key)),
        "the holder is linked: {block}"
    );
    assert!(block.contains(&parent.key.to_string()), "{block}");
    assert!(!block.contains("Remove exemption"), "{block}");
    assert!(block.contains(">Keep<"), "{block}");
    assert!(
        block.contains(&format!(
            "hx-post=\"/tasks/{}/retention-hold\"",
            subtask.key
        )),
        "Keep sets the task's own exemption: {block}"
    );
    assert!(!block.contains("Will be deleted on"), "{block}");

    // Keep on the subtask: it holds the exemption itself now and offers to remove it.
    let response = app
        .post(
            &format!("/tasks/{}/retention-hold", subtask.key),
            &form(&[("hold", "on")]),
            &cookie,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("Kept; not deleted automatically"), "{html}");
    assert!(html.contains(">Remove exemption<"), "{html}");
    let held: bool = sqlx::query_scalar("SELECT retention_hold FROM tasks WHERE id = $1")
        .bind(subtask.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(held, "the subtask holds its own exemption");
}
