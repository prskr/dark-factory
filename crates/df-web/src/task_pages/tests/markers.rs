//! The "deleted" marker on links to deleted tasks (`task-retention` 7.3, spec `task-ui`,
//! "Links to deleted tasks"): parent, base task, subtasks tab, dependencies, and the Memory
//! section of a deleted task's run without counts and "Show block".

use df_core::{DependencyKind, TaskStatus, UserId};
use df_db::NewDependency;

use crate::testkit::{
    Seed, TestApp, insert_run, new_subtask, new_task, seed, set_task_status, text,
};

/// A completed task with a terminal run, so that it is deletable.
async fn completed_task(app: &TestApp, seed: &Seed, title: &str) -> df_db::TaskRow {
    let task = new_task(&app.pool, seed, title).await;
    insert_run(&app.pool, task.id, 1, "succeeded").await;
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    task
}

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

/// The part of the page that is the properties list.
fn properties(html: &str) -> &str {
    let dl = &html[html.find("<dl ").unwrap()..];
    &dl[..dl.find("</dl>").unwrap()]
}

// A deleted task's page still links its parent, with the "deleted" marker and a muted link.
#[tokio::test]
async fn a_deleted_parent_keeps_its_link_with_the_deleted_marker() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = completed_task(&app, &seed, "p").await;
    let subtask = new_subtask(&app.pool, &seed, "s", parent.id).await;
    insert_run(&app.pool, subtask.id, 1, "succeeded").await;
    set_task_status(&app.pool, subtask.id, TaskStatus::Completed).await;
    delete(&app, &parent.key).await;

    let html = text(app.get(&format!("/tasks/{}", subtask.key), &cookie).await).await;
    let dl = properties(&html);

    let parent_at = dl.find("Parent").unwrap();
    let row = &dl[parent_at..];
    assert!(
        row.contains(&format!("href=\"/tasks/{}\"", parent.key)),
        "{row}"
    );
    assert!(row.contains(">deleted<"), "the marker: {row}");
    assert!(row.contains("text-muted"), "the muted link: {row}");
}

// A live task whose base task was deleted keeps the link with the marker ("related tasks").
#[tokio::test]
async fn a_deleted_base_task_keeps_its_link_with_the_deleted_marker() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let base = new_task(&app.pool, &seed, "base").await;
    // A live task that builds on the base task's branch, without being its subtask. The base
    // must still be open when the based task is created (`task-branches`).
    let task = df_db::create_task_on(
        &app.pool,
        df_db::NewTask {
            project_id: df_core::ProjectId::from_uuid(seed.project),
            persona_id: df_core::PersonaId::from_uuid(seed.persona),
            title: Some("based".into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
        df_db::TaskPlacement {
            base_task: Some(base.key.clone()),
            ..df_db::TaskPlacement::default()
        },
    )
    .await
    .unwrap()
    .0;
    // The base task is closed and deleted afterwards; the based task stays.
    insert_run(&app.pool, base.id, 1, "succeeded").await;
    set_task_status(&app.pool, base.id, TaskStatus::Completed).await;
    delete(&app, &base.key).await;

    let html = text(app.get(&format!("/tasks/{}", task.key), &cookie).await).await;
    let dl = properties(&html);

    let base_at = dl.find("Base task").unwrap();
    let row = &dl[base_at..];
    assert!(
        row.contains(&format!("href=\"/tasks/{}\"", base.key)),
        "{row}"
    );
    assert!(row.contains(">deleted<"), "the marker: {row}");
    assert!(row.contains("text-muted"), "the muted link: {row}");
}

// The Subtasks tab of a live task marks a subtask that was deleted on its own; a live subtask
// stays unmarked.
#[tokio::test]
async fn the_subtasks_tab_marks_a_deleted_subtask() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = new_task(&app.pool, &seed, "p").await;
    let gone = new_subtask(&app.pool, &seed, "gone subtask", parent.id).await;
    let live = new_subtask(&app.pool, &seed, "live subtask", parent.id).await;
    insert_run(&app.pool, gone.id, 1, "succeeded").await;
    set_task_status(&app.pool, gone.id, TaskStatus::Completed).await;
    set_task_status(&app.pool, live.id, TaskStatus::Waiting).await;
    delete(&app, &gone.key).await;

    let html = text(app.get(&format!("/tasks/{}", parent.key), &cookie).await).await;
    let panel = &html[html.find("id=\"panel-subtasks\"").unwrap()..];

    let gone_at = panel.find("gone subtask").unwrap();
    let gone_row = &panel[panel[..gone_at].rfind("<li").unwrap()..];
    let gone_row = &gone_row[..gone_row.find("</li>").unwrap()];
    assert!(gone_row.contains(">deleted<"), "{gone_row}");
    assert!(
        gone_row.contains(&format!("href=\"/tasks/{}\"", gone.key)),
        "{gone_row}"
    );
    // The marker sits right after the title, before the key and status line (design boards).
    let marker_at = gone_row.find(">deleted<").unwrap();
    let key_at = gone_row.find(&format!(">{}<", gone.key)).unwrap();
    assert!(
        marker_at < key_at,
        "the marker follows the title: {gone_row}"
    );

    let live_at = panel.find("live subtask").unwrap();
    let live_row = &panel[panel[..live_at].rfind("<li").unwrap()..];
    let live_row = &live_row[..live_row.find("</li>").unwrap()];
    assert!(!live_row.contains(">deleted<"), "{live_row}");
}

// Scenario "Dependency deleted" (`task-ui`, "Links to deleted tasks"): a task that waits for a
// deleted task shows it with its title and the "deleted" marker, linked to the deleted page.
#[tokio::test]
async fn a_deleted_dependency_keeps_its_link_with_the_deleted_marker() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let dependency = completed_task(&app, &seed, "the dependency").await;
    let task = df_db::create_task(
        &app.pool,
        df_db::NewTask {
            project_id: df_core::ProjectId::from_uuid(seed.project),
            persona_id: df_core::PersonaId::from_uuid(seed.persona),
            title: Some("waiting".into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: vec![NewDependency {
                key: dependency.key.clone(),
                kind: DependencyKind::Completion,
            }],
        },
    )
    .await
    .unwrap()
    .0;
    delete(&app, &dependency.key).await;

    let html = text(app.get(&format!("/tasks/{}", task.key), &cookie).await).await;
    let section = &html[html.find("id=\"dependencies\"").unwrap()..];

    assert!(section.contains("the dependency"), "{section}");
    assert!(
        section.contains(&format!("href=\"/tasks/{}\"", dependency.key)),
        "{section}"
    );
    assert!(section.contains(">deleted<"), "the marker: {section}");
    assert!(section.contains("text-muted"), "the muted link: {section}");
    // The marker sits right after the title (design boards), not after the key and kind.
    let title_at = section.find("the dependency").unwrap();
    let marker_at = section.find(">deleted<").unwrap();
    assert!(
        title_at < marker_at,
        "the marker follows the title: {section}"
    );
}

// The Memory section of a deleted task's run keeps the changed memories and the link to the
// Memory tab, and drops the counts and "Show block" (design-boards.md, "Board stack notes").
#[tokio::test]
async fn the_memory_section_of_a_deleted_tasks_run_drops_counts_and_show_block() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    let run = df_core::RunId::from_uuid(insert_run(&app.pool, task.id, 1, "succeeded").await);
    let agent = df_core::Principal::agent(
        df_core::PersonaId::from_uuid(seed.persona),
        "Linus",
        Some(run),
        task.id,
    );
    let memory_text =
        df_core::memory::MemoryText::parse("Test foo is flaky", "Some content").unwrap();
    df_db::memories::create(
        &app.pool,
        df_db::catalog::Actor {
            principal: &agent,
            roles: &[],
        },
        &df_db::memories::NewMemory {
            project: df_core::ProjectId::from_uuid(seed.project),
            persona: None,
            text: &memory_text,
            pinned: false,
        },
    )
    .await
    .unwrap();
    df_db::memories::ensure_run_memory_context(&app.pool, run)
        .await
        .unwrap();
    set_task_status(&app.pool, task.id, TaskStatus::Completed).await;
    delete(&app, &task.key).await;

    let html = text(app.get(&format!("/tasks/{}", task.key), &cookie).await).await;
    let start = html
        .find("id=\"run-memory-")
        .unwrap_or_else(|| panic!("no memory section: {html}"));
    let rest = &html[start..];
    let part =
        &rest[..rest.find("Open in Memory tab</a>").unwrap() + "Open in Memory tab</a>".len()];

    assert!(part.contains("Memory"), "{part}");
    assert!(part.contains("Test foo is flaky"), "{part}");
    assert!(part.contains("Open in Memory tab"), "{part}");
    assert!(!part.contains("Show block"), "{part}");
    assert!(!part.contains("pinned"), "{part}");
}
