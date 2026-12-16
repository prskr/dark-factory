//! The Overview of a read-only subtask (`task-ui` "Read-only marker" and "Composer").

use crate::testkit::{TestApp, new_read_only_subtask, new_task, seed, text};

/// The Now section of the details: from its heading to the next section.
fn now_section(html: &str) -> &str {
    let heading = html.find(">Now</h2>").expect("a Now section");
    let start = html[..heading].rfind("<section").expect("a section");
    let from = &html[start..];
    &from[..from.find("</section>").expect("the section ends")]
}

/// The property list of the details.
fn properties(html: &str) -> &str {
    let dl = &html[html.find("<dl ").expect("a property list")..];
    &dl[..dl.find("</dl>").expect("the list ends")]
}

// Scenario "Read-only subtask".
#[tokio::test]
async fn a_read_only_subtask_shows_the_chip_on_the_now_row_and_no_branch_row() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let base = new_task(&app.pool, &seed, "Implement").await;
    new_read_only_subtask(&app.pool, &seed, "Look", &base).await;

    let html = text(app.get("/tasks/DF-2", &cookie).await).await;

    let now = now_section(&html);
    // The chip sits on the row of the "Now" label, right-aligned; the status line is below.
    let chip = now.find(">Read-only</span>").expect("the chip");
    let row = &now[..chip];
    assert!(
        row.contains("justify-between") && row.contains(">Now</h2>"),
        "{now}"
    );
    assert!(
        row.contains("rounded-full bg-sunk"),
        "the neutral chip: {now}"
    );
    assert!(
        chip < now.find("<p class=").unwrap(),
        "the chip comes before the status line: {now}"
    );
    let properties = properties(&html);
    assert!(
        properties.contains("<dt class=\"text-faint\">Base task</dt>")
            && properties.contains("href=\"/tasks/DF-1\""),
        "{properties}"
    );
    assert!(!properties.contains(">Branch</dt>"), "{properties}");
    assert!(
        !html.contains("factory/task/DF-2"),
        "no branch name anywhere"
    );
}

// Scenario "Writable task".
#[tokio::test]
async fn a_writable_task_with_a_base_task_shows_its_branch_and_no_chip() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let base = new_task(&app.pool, &seed, "Implement").await;
    df_db::create_task_on(
        &app.pool,
        df_db::NewTask {
            project_id: df_core::ProjectId::from_uuid(seed.project),
            persona_id: df_core::PersonaId::from_uuid(seed.persona),
            title: Some("Continue".into()),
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
    .unwrap();

    let html = text(app.get("/tasks/DF-2", &cookie).await).await;

    assert!(!now_section(&html).contains("Read-only"), "{html}");
    let properties = properties(&html);
    assert!(
        properties.contains(">Branch</dt>") && properties.contains("factory/task/DF-2"),
        "{properties}"
    );
    assert!(properties.contains("href=\"/tasks/DF-1\""), "{properties}");
}
