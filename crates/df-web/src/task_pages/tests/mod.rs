//! Shared fixtures of the tests; the tests themselves live in the topic modules.

use crate::testkit::TestApp;

mod create;
mod delete;
mod deleted;
mod dependencies;
mod detail;
mod existing_branch;
mod image_wait;
mod layout;
mod list;
mod mark_done;
mod markers;
mod memory;
mod messages;
mod read_only;
mod reset_workspace;
mod resume;
mod retention;
mod sidecars;
mod stop_cancel;
mod subtasks;
mod telemetry;
mod tool_call;
mod tree;

async fn set_status(app: &TestApp, status: &str) {
    sqlx::query("UPDATE tasks SET status = $1")
        .bind(status)
        .execute(&app.pool)
        .await
        .unwrap();
}
