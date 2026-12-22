//! The task list: rows, filters, project menu and empty states.

use super::set_status;
use crate::testkit::{TestApp, new_task, row, seed, tag_around, text};

#[tokio::test]
async fn task_list_shows_status_and_status_line_in_the_default_order() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "first").await;
    let second = new_task(&app.pool, &seed, "second").await;
    sqlx::query("UPDATE tasks SET status = 'running', status_line = 'compiling' WHERE id = $1")
        .bind(second.id.as_uuid())
        .execute(&app.pool)
        .await
        .unwrap();

    let html = text(app.get("/tasks", &cookie).await).await;
    assert!(
        html.contains("compiling")
            && html.contains(">queued<")
            && html.contains("Linus")
            && html.contains("Dark Factory")
    );
    assert!(html.contains("hx-sse:connect=\"/tasks/events\""));
}

/// Keys of the rows in the order the page shows them.
fn row_keys(html: &str) -> Vec<String> {
    let rows = &html[html.find("<ul id=\"task-rows\"").unwrap()..];
    let rows = &rows[..rows.find("</ul>").unwrap()];
    rows.split("<li id=\"row-")
        .skip(1)
        .map(|r| r[..r.find('"').unwrap()].to_string())
        .collect()
}

/// Three tasks; DF-1, the oldest, was updated last.
async fn tasks_with_the_oldest_updated_last(app: &TestApp) {
    let seed = seed(&app.pool).await;
    for title in ["a", "b", "c"] {
        new_task(&app.pool, &seed, title).await;
    }
    sqlx::query("UPDATE tasks SET updated_at = now() + interval '1 hour' WHERE key = 'DF-1'")
        .execute(&app.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_default_list_is_ordered_by_last_update_newest_first() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    tasks_with_the_oldest_updated_last(&app).await;

    let html = text(app.get("/tasks", &cookie).await).await;

    assert_eq!(row_keys(&html), ["DF-1", "DF-3", "DF-2"]);
    let oldest = text(app.get("/tasks?sort=updated-asc", &cookie).await).await;
    assert_eq!(row_keys(&oldest), ["DF-2", "DF-3", "DF-1"]);
}

#[tokio::test]
async fn sort_created_orders_by_creation_and_appears_in_chip_project_and_row_links() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    tasks_with_the_oldest_updated_last(&app).await;

    let html = text(app.get("/tasks?sort=created", &cookie).await).await;

    assert_eq!(row_keys(&html), ["DF-3", "DF-2", "DF-1"]);
    assert!(
        html.contains("hx-get=\"/tasks/DF-3?sort=created\""),
        "{html}"
    );
    // Status chips and the project menu keep it; the default sort is left out of links.
    assert!(
        html.contains("href=\"/tasks?status=done&amp;sort=created\""),
        "{html}"
    );
    assert!(
        html.contains("href=\"/tasks?project=DF&amp;sort=created\""),
        "{html}"
    );
    let default = text(app.get("/tasks?sort=updated&status=done", &cookie).await).await;
    assert!(default.contains("href=\"/tasks?status=all\""), "{default}");
    assert!(!default.contains("sort=updated\""), "{default}");
    assert!(!default.contains("sort=updated&"), "{default}");
}

#[tokio::test]
async fn an_unknown_sort_falls_back_to_the_default() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    tasks_with_the_oldest_updated_last(&app).await;

    let html = text(app.get("/tasks?sort=bogus", &cookie).await).await;

    assert_eq!(row_keys(&html), ["DF-1", "DF-3", "DF-2"]);
    assert!(!html.contains("sort=bogus"), "{html}");
}

#[tokio::test]
async fn the_sort_menu_marks_the_current_option_and_names_it_on_the_button() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    tasks_with_the_oldest_updated_last(&app).await;

    for (uri, current) in [
        ("/tasks", "Recently updated"),
        ("/tasks?sort=updated-asc", "Least recently updated"),
        ("/tasks?sort=created", "Newest created"),
    ] {
        let html = text(app.get(uri, &cookie).await).await;
        let button = tag_around(&html, &format!("aria-label=\"{current}\""));
        assert!(
            button.starts_with("<button") && button.contains(&format!("title=\"{current}\"")),
            "{uri}: {button}"
        );
        let menu = &html[html.find("role=\"menu\"").unwrap()..];
        let menu = &menu[..menu.find("</div>").unwrap()];
        assert_eq!(menu.matches("role=\"menuitemradio\"").count(), 3, "{menu}");
        assert_eq!(menu.matches("aria-checked=\"true\"").count(), 1, "{menu}");
        let checked = tag_around(menu, "aria-checked=\"true\"");
        assert!(
            menu[menu.find(checked).unwrap()..].contains(current),
            "{uri}: {menu}"
        );
        assert_eq!(menu.matches("<svg").count(), 1, "one check icon: {menu}");
    }
    // Options link to the same list with the other sort; the default is left out.
    let html = text(app.get("/tasks?status=done&sort=created", &cookie).await).await;
    for href in [
        "href=\"/tasks?status=done\"",
        "href=\"/tasks?status=done&amp;sort=updated-asc\"",
    ] {
        assert!(html.contains(href), "{href}: {html}");
    }
}

#[tokio::test]
async fn the_sort_menu_sits_in_the_title_row_at_every_width_before_the_project_menu() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let html = text(app.get("/tasks", &cookie).await).await;

    let list = &html[html.find("class=\"ws-list\"").unwrap()..];
    let title_row = &list[..list.find("flex flex-wrap items-center gap-2").unwrap()];
    let sort = title_row
        .find("aria-label=\"Recently updated\"")
        .expect("sort button");
    let projects = title_row.find("All projects").expect("project menu");
    assert!(
        title_row.find(">Tasks</h1>").unwrap() < sort && sort < projects,
        "{title_row}"
    );
    // Only the project menu is desktop-only.
    let button = tag_around(title_row, "aria-label=\"Recently updated\"");
    assert!(!button.contains("hidden"), "{button}");
}

#[tokio::test]
async fn the_event_stream_url_carries_the_sort() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let html = text(app.get("/tasks?sort=created&status=all", &cookie).await).await;
    assert!(
        html.contains("hx-sse:connect=\"/tasks/events?status=all&amp;sort=created\""),
        "{html}"
    );
}

#[tokio::test]
#[cfg_attr(
    not(df_web_styles),
    ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
)]
async fn task_rows_are_keyboard_reachable_links_in_list_order() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    for title in ["a", "b", "c"] {
        new_task(&app.pool, &seed, title).await;
    }
    let html = text(app.get("/tasks", &cookie).await).await;
    let rows = &html[html.find("<ul id=\"task-rows\"").unwrap()..];
    let rows = &rows[..rows.find("</ul>").unwrap()];
    let items: Vec<&str> = rows.split("<li ").skip(1).collect();
    assert_eq!(items.len(), 3);
    for (item, key) in items.iter().zip(["DF-3", "DF-2", "DF-1"]) {
        assert_eq!(item.matches("<a ").count(), 1, "{item}");
        assert!(
            item.contains(&format!("<a href=\"/tasks/{key}\"")),
            "{item}"
        );
        assert!(!item.contains("tabindex"), "{item}");
    }
    // The focus indicator: rows never switch it off and the base stylesheet draws it.
    assert!(
        !html.contains(concat!("out", "line-none")),
        "a control hides its focus indicator"
    );
    let css = crate::app_css().unwrap();
    assert!(
        css.contains(concat!(
            ":focus-visible{out",
            "line:2px solid var(--accent-strong)"
        )),
        "{css}"
    );
}

async fn other_project(app: &TestApp, key: &str, name: &str) -> uuid::Uuid {
    let id = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO projects (id, key, name, repo_url, image) VALUES ($1, $2, $3, 'https://g/o/r.git', 'img')")
        .bind(id)
        .bind(key)
        .bind(name)
        .execute(&app.pool)
        .await
        .unwrap();
    id
}

async fn task_in(
    app: &TestApp,
    seed: &crate::testkit::Seed,
    project: uuid::Uuid,
    title: &str,
    status: &str,
) {
    let (task, _) = df_db::create_task(
        &app.pool,
        df_db::NewTask {
            project_id: df_core::ProjectId::from_uuid(project),
            persona_id: df_core::PersonaId::from_uuid(seed.persona),
            title: Some(title.into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
        .bind(task.id.as_uuid())
        .bind(status)
        .execute(&app.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn list_filters_by_status_group_and_project_and_keeps_them_in_the_urls() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let web = other_project(&app, "WEB", "Website").await;
    new_task(&app.pool, &seed, "queued df").await;
    task_in(&app, &seed, web, "waiting web", "waiting").await;
    task_in(&app, &seed, web, "done web", "completed").await;

    let default = text(app.get("/tasks", &cookie).await).await;
    assert!(
        default.contains("queued df")
            && default.contains("waiting web")
            && !default.contains("done web")
    );
    // Chips for every group, the current one marked; the project menu lists projects with counts.
    for label in ["Active", "Done", "All"] {
        assert!(default.contains(&format!(">{label}</a>")), "{label}");
    }
    assert!(!default.contains(">Waiting</a>"));
    assert!(default.contains("href=\"/tasks?status=done\""));
    // Counts follow the status filter: WEB has one active task (the waiting one), not the done one.
    assert!(
        default.contains("data-search=\"website web · 1\""),
        "{default}"
    );

    let waiting = text(app.get("/tasks?status=waiting", &cookie).await).await;
    assert!(waiting.contains("waiting web") && !waiting.contains("queued df"));
    let all = text(app.get("/tasks?status=all", &cookie).await).await;
    assert!(all.contains("queued df") && all.contains("waiting web") && all.contains("done web"));

    let web_only = text(app.get("/tasks?status=all&project=WEB", &cookie).await).await;
    assert!(web_only.contains("waiting web") && !web_only.contains("queued df"));
    assert!(
        web_only.contains("hx-sse:connect=\"/tasks/events?status=all&amp;project=WEB\""),
        "{web_only}"
    );
    assert!(web_only.contains("href=\"/tasks?status=done&amp;project=WEB\""));
    assert!(
        web_only.contains("hx-get=\"/tasks/WEB-1?status=all&amp;project=WEB\""),
        "{web_only}"
    );
    // The composer opened from here defaults to the filtered project.
    assert!(web_only.contains("hx-get=\"/tasks/compose?project=WEB\""));
}

#[tokio::test]
async fn project_menu_lists_every_project_with_search_data() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    other_project(&app, "WEB", "Website").await;
    new_task(&app.pool, &seed, "t").await;

    let html = text(app.get("/tasks", &cookie).await).await;
    assert!(
        html.contains("data-search=\"dark factory df · 1\""),
        "{html}"
    );
    assert!(html.contains("data-search=\"website web · 0\""));
    assert!(html.contains("x-model=\"q\"") && html.contains("data-search=\"all projects \""));
}

#[tokio::test]
async fn task_list_title_row_holds_the_project_menu_and_the_phone_profile_menu() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "t").await;
    let html = text(app.get("/tasks", &cookie).await).await;

    let list = &html[html.find("class=\"ws-list\"").unwrap()..];
    let title_row_end = list
        .find("flex flex-wrap items-center gap-2")
        .expect("chips row");
    let title_row = &list[..title_row_end];
    // Project menu from 768 px, profile menu below; both in the row of the title.
    assert!(
        title_row.contains(">Tasks</h1>")
            && title_row.contains("hidden md:block")
            && title_row.contains("All projects"),
        "{title_row}"
    );
    assert!(
        title_row.contains("aria-label=\"Account menu of Peter\"") && title_row.contains(">P<")
    );
    assert!(title_row.contains("hx-post=\"/logout\"") && title_row.contains("board member"));
    // No active project filter, so no removable chip.
    assert!(!list.contains("Remove project filter"));
}

#[tokio::test]
async fn a_project_filter_shows_as_a_removable_chip_on_phones() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "t").await;
    let html = text(app.get("/tasks?project=DF&status=waiting", &cookie).await).await;

    let at = html
        .find("aria-label=\"Remove project filter Dark Factory\"")
        .expect("chip");
    let chip = &html[html[..at].rfind("<a ").unwrap()..];
    let chip = &chip[..chip.find("</a>").unwrap()];
    assert!(
        chip.contains("md:hidden") && chip.contains("min-h-11") && chip.contains("Dark Factory"),
        "{chip}"
    );
    // Removing keeps the other filters.
    assert!(chip.contains("href=\"/tasks?status=waiting\""), "{chip}");
    // The status chips still work and keep the project.
    assert!(html.contains("href=\"/tasks?status=done&amp;project=DF\""));
}

#[tokio::test]
async fn empty_list_and_empty_workspace_have_their_own_states() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let web = other_project(&app, "WEB", "Website").await;
    task_in(&app, &seed, web, "done", "completed").await;

    let html = text(app.get("/tasks", &cookie).await).await;
    assert!(html.contains("No active tasks"), "{html}");
    assert!(html.contains("href=\"/tasks?status=all\"") && html.contains("Show all tasks"));
    assert!(html.contains("No task selected"));
    let at = html.find("No task selected").unwrap();
    assert!(
        html[at..].contains(">New task</button>")
            && html[at..].contains("hx-get=\"/tasks/compose\"")
    );
    // The way out drops the project filter too.
    let filtered = text(app.get("/tasks?project=WEB", &cookie).await).await;
    let link_at = filtered.find("Show all tasks").unwrap();
    let link = &filtered[filtered[..link_at].rfind("<a ").unwrap()..link_at];
    assert!(link.contains("href=\"/tasks?status=all\""), "{link}");
    other_project(&app, "NONE", "No tasks here").await;
    let project_only = text(app.get("/tasks?status=all&project=NONE", &cookie).await).await;
    assert!(
        project_only.contains("Show all tasks") && project_only.contains("No tasks"),
        "{project_only}"
    );
    assert!(!project_only.contains("No tasks yet"));
    // With all tasks shown and none existing there is nothing to show instead.
    sqlx::query("DELETE FROM tasks")
        .execute(&app.pool)
        .await
        .unwrap();
    let none = text(app.get("/tasks?status=all", &cookie).await).await;
    assert!(none.contains("No tasks yet") && !none.contains("Show all tasks"));
    let narrow = text(app.get("/tasks?status=queued", &cookie).await).await;
    assert!(narrow.contains("No queued tasks"));
}

#[tokio::test]
async fn narrower_status_filters_from_links_select_their_statuses_and_no_chip() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    task_in(&app, &seed, seed.project, "queued one", "queued").await;
    task_in(&app, &seed, seed.project, "running one", "running").await;
    task_in(&app, &seed, seed.project, "limited one", "rate_limited").await;
    task_in(&app, &seed, seed.project, "waiting one", "waiting").await;

    let queued = text(app.get("/tasks?status=queued", &cookie).await).await;
    assert!(
        queued.contains("queued one")
            && !queued.contains("running one")
            && !queued.contains("limited one")
    );
    assert_no_status_chip_is_current(&queued);
    assert!(queued.contains("hx-sse:connect=\"/tasks/events?status=queued\""));
    let running = text(app.get("/tasks?status=running", &cookie).await).await;
    assert!(running.contains("running one") && running.contains("limited one"));
    assert!(!running.contains("queued one") && !running.contains("waiting one"));
}

#[tokio::test]
async fn a_list_row_has_key_status_and_time_on_the_top_line_before_the_title() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "Hello World").await;
    sqlx::query("UPDATE tasks SET status = 'failed', status_line = 'tests red' WHERE id = $1")
        .bind(task.id.as_uuid())
        .execute(&app.pool)
        .await
        .unwrap();
    let html = text(app.get("/tasks?status=all", &cookie).await).await;
    let row = row(&html, "DF-1");
    let at = |needle: &str| {
        row.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {row}"))
    };
    let key = at(">DF-1<");
    let badge = at(">failed<");
    let time = at("<time ");
    let title = at(">Hello World<");
    assert!(key < badge && badge < time && time < title, "{row}");
    // The time is pushed to the right; the status line stays below the title.
    assert!(row.contains("ml-auto"), "{row}");
    assert!(title < at(">tests red<"));
}

#[tokio::test]
async fn the_empty_states_follow_the_mockup() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let web = other_project(&app, "WEB", "Website").await;
    task_in(&app, &seed, web, "done", "completed").await;
    let html = text(app.get("/tasks", &cookie).await).await;

    // List: title, one sentence about what shows up here, and a text link (not a button).
    let list = &html[html.find("No active tasks").unwrap()..];
    let list = &list[..list.find("</li>").unwrap()];
    assert!(
        list.contains("Tasks that are queued, running or waiting show up here."),
        "{list}"
    );
    let link = tag_around(list, "Show all tasks");
    assert!(
        link.contains("text-accent-strong") && !link.contains("border"),
        "{link}"
    );
    for (status, sentence) in [
        (
            "waiting",
            "Tasks that wait for you or hit a limit show up here.",
        ),
        (
            "done",
            "Completed, cancelled and failed tasks show up here.",
        ),
        ("queued", "Tasks waiting for a run show up here."),
        ("running", "Running and rate-limited tasks show up here."),
    ] {
        sqlx::query("DELETE FROM tasks")
            .execute(&app.pool)
            .await
            .unwrap();
        let page = text(app.get(&format!("/tasks?status={status}"), &cookie).await).await;
        assert!(page.contains(sentence), "{status}: {sentence}");
    }

    // Workspace: a round accent icon, title, sentence and a primary button with a plus.
    let workspace = &html[html.find("flex max-w-sm").unwrap()..];
    let workspace = &workspace[..workspace.find("</section>").unwrap()];
    assert!(
        workspace.contains("size-14")
            && workspace.contains("rounded-full")
            && workspace.contains("bg-accent-soft"),
        "{workspace}"
    );
    assert!(
        workspace.contains(
            "Pick a task from the list, or describe a new one and a persona starts on it."
        ),
        "{workspace}"
    );
    let button = &workspace[workspace.find("<button").unwrap()..];
    assert!(
        button.find("<svg").unwrap() < button.find("New task").unwrap(),
        "plus icon before the label: {button}"
    );
    assert!(button.contains("bg-accent"));
}

#[tokio::test]
async fn the_phone_empty_list_has_the_mockup_sizes_and_the_new_task_hint() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let html = text(app.get("/tasks", &cookie).await).await;
    let panel = &html[html[..html.find("No active tasks").unwrap()]
        .rfind("<div")
        .unwrap()..];
    let panel = &panel[..panel.find("</li>").unwrap()];
    assert!(
        !panel.contains("max-md:text-base"),
        "the sentence stays 14 px"
    );
    for class in ["max-md:py-16", "max-md:gap-2.5", "max-md:text-lead-lg"] {
        assert!(panel.contains(class), "{class}: {panel}");
    }
    assert!(
        panel.contains("Tap New task to start one.") && panel.contains("md:hidden"),
        "{panel}"
    );
}

#[tokio::test]
async fn a_list_row_title_is_one_truncated_line_with_the_full_title_on_hover() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(
        &app.pool,
        &seed,
        "A very long title that would wrap in the narrow list column",
    )
    .await;
    let html = text(app.get("/tasks?status=all", &cookie).await).await;
    let row = row(&html, "DF-1");
    let title = tag_around(row, "A very long title");
    assert!(
        title.contains("truncate") && !title.contains("break-words"),
        "{title}"
    );
    assert!(
        title.contains("title=\"A very long title that would wrap in the narrow list column\""),
        "{title}"
    );
}

#[tokio::test]
#[cfg_attr(
    not(df_web_styles),
    ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
)]
async fn the_selected_row_has_an_accent_edge_and_the_others_a_transparent_one() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "first").await;
    new_task(&app.pool, &seed, "second").await;
    let html = text(app.get("/tasks/DF-2", &cookie).await).await;
    let row = row(&html, "DF-1");
    let a_tag = tag_around(row, "hx-push-url");
    for class in [
        "border-l-[3px]",
        "border-l-transparent",
        "pl-[35px]",
        "pr-5",
        "aria-[current=page]:border-l-accent",
        "aria-[current=page]:bg-accent-soft",
    ] {
        assert!(a_tag.contains(class), "{class}: {a_tag}");
    }
    // Title 15 px, key and time mono.
    assert!(row.contains("text-lead font-medium"), "{row}");
    let css = crate::app_css().unwrap();
    assert!(
        css.contains("aria-current=page"),
        "the selected-row rule is in the stylesheet"
    );
    assert!(
        css.contains("border-left-color:var(--accent)")
            || css.contains("border-left-color:var(--color-accent)"),
        "accent edge"
    );
}

#[tokio::test]
async fn a_top_level_task_in_review_needs_you_and_belongs_to_the_waiting_filter() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "review me").await;
    set_status(&app, "in_review").await;

    let waiting = text(app.get("/tasks?status=waiting", &cookie).await).await;
    assert!(waiting.contains("review me"), "{waiting}");
    assert!(
        waiting.contains("aria-label=\"Needs you\"") && !waiting.contains(">in review<"),
        "{waiting}"
    );
    let active = text(app.get("/tasks", &cookie).await).await;
    assert!(active.contains("review me"));
}

#[tokio::test]
async fn active_lists_running_waiting_blocked_and_in_review_tasks_but_not_done_ones() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    for (title, status) in [
        ("is running", "running"),
        ("is waiting", "waiting"),
        ("is blocked", "blocked"),
        ("is in review", "in_review"),
        ("is finished", "completed"),
    ] {
        task_in(&app, &seed, seed.project, title, status).await;
    }
    let html = text(app.get("/tasks", &cookie).await).await;
    for title in ["is running", "is waiting", "is blocked", "is in review"] {
        assert!(html.contains(title), "{title}");
    }
    assert!(!html.contains("is finished"));
}

#[tokio::test]
async fn a_live_update_from_running_to_waiting_keeps_the_row_in_the_active_list() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    task_in(&app, &seed, seed.project, "keeps its row", "running").await;
    let mut sse = crate::testkit::SseReader::new(app.get("/tasks/events", &cookie).await);
    let first = sse.next().await;
    assert!(first.data.contains("keeps its row"), "{}", first.data);

    let task: df_core::TaskId = sqlx::query_scalar("SELECT id FROM tasks")
        .fetch_one(&app.pool)
        .await
        .map(df_core::TaskId::from_uuid)
        .unwrap();
    crate::testkit::set_task_status(&app.pool, task, df_core::TaskStatus::Waiting).await;
    let frame = sse.next_within(std::time::Duration::from_secs(2)).await;
    let row = row(&frame.data, "DF-1");
    assert!(
        row.contains("keeps its row") && row.contains("aria-label=\"Needs you\""),
        "{row}"
    );
}

/// The status chips (Active, Done, All, Deleted) of a list page: none carries `aria-current`.
fn assert_no_status_chip_is_current(html: &str) {
    for label in ["Active", "Done", "All", "Deleted"] {
        let at = html.find(&format!(">{label}</a>")).unwrap();
        let chip = &html[html[..at].rfind("<a ").unwrap()..at];
        assert!(!chip.contains("aria-current"), "{label} is current: {chip}");
    }
}

#[tokio::test]
async fn the_waiting_link_filter_lists_only_the_waiting_group_and_marks_no_chip() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    task_in(&app, &seed, seed.project, "is running", "running").await;
    task_in(&app, &seed, seed.project, "is waiting", "waiting").await;
    let html = text(app.get("/tasks?status=waiting", &cookie).await).await;
    assert!(html.contains("is waiting") && !html.contains("is running"));
    assert_no_status_chip_is_current(&html);
}

#[tokio::test]
async fn the_scrolling_task_list_leaves_room_for_the_floating_create_button_on_phones_only() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let html = text(app.get("/tasks", &cookie).await).await;

    let list = &html[html.find("class=\"ws-list\"").unwrap()..];
    assert!(
        list.contains("class=\"ws-list-full min-h-0 flex-1 overflow-y-auto pb-22 md:pb-0\""),
        "{list}"
    );
}

// --- Section 7.2: the Deleted filter ---

/// A completed task with a terminal run, so that it is deletable.
async fn completed_task(app: &TestApp, seed: &crate::testkit::Seed, title: &str) -> df_db::TaskRow {
    let task = new_task(&app.pool, seed, title).await;
    crate::testkit::insert_run(&app.pool, task.id, 1, "succeeded").await;
    crate::testkit::set_task_status(&app.pool, task.id, df_core::TaskStatus::Completed).await;
    task
}

/// Deletes the task `key` as a board member would from its page.
async fn delete(app: &TestApp, key: &df_core::TaskKey) {
    let mut tx = app.pool.begin().await.unwrap();
    df_db::task_retention::delete_task(
        &mut tx,
        key,
        &df_core::Principal::human(df_core::UserId::new(), "Peter"),
        df_db::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn the_chips_are_active_done_all_and_deleted_in_that_order() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    new_task(&app.pool, &seed, "any").await;
    let html = text(app.get("/tasks", &cookie).await).await;
    let at: Vec<_> = ["Active", "Done", "All", "Deleted"]
        .iter()
        .map(|l| html.find(&format!(">{l}</a>")).unwrap())
        .collect();
    assert!(at[0] < at[1] && at[1] < at[2] && at[2] < at[3], "{at:?}");
}

// Scenarios "All filter" and "Deleted filter" (`task-ui`, "Deleted tasks only under the Deleted
// filter"): the Active, Done and All filters leave out deleted tasks; the Deleted filter lists
// only them, with the final status badge and the deletion date.
#[tokio::test]
async fn deleted_tasks_are_listed_only_under_the_deleted_filter() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let live = completed_task(&app, &seed, "live").await;
    let gone = completed_task(&app, &seed, "gone").await;
    delete(&app, &gone.key).await;

    for uri in ["/tasks", "/tasks?status=done", "/tasks?status=all"] {
        let html = text(app.get(uri, &cookie).await).await;
        assert!(html.contains("live"), "{uri}: {html}");
        assert!(!html.contains("gone"), "{uri}: {html}");
        assert!(!row_keys(&html).contains(&gone.key.to_string()), "{uri}");
    }
    let _ = live;

    let html = text(app.get("/tasks?status=deleted", &cookie).await).await;
    assert_eq!(row_keys(&html), [gone.key.to_string()]);
    let row = row(&html, &gone.key.to_string());
    // The final status badge and the deletion date instead of the update time.
    assert!(row.contains("completed"), "{row}");
    assert!(row.contains("datetime="), "{row}");
    assert!(!row.contains("line-through"), "{row}");
    // The Deleted chip is the current one.
    let at = html.find(">Deleted</a>").unwrap();
    let chip = &html[html[..at].rfind("<a ").unwrap()..at];
    assert!(chip.contains("aria-current"), "{chip}");
}

// Scenario "Deleted subtask in the Deleted filter" (`task-ui`): a subtask deleted with its
// parent is listed as its own flat row under Deleted.
#[tokio::test]
async fn the_deleted_filter_lists_a_deleted_subtask_as_its_own_flat_row() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = completed_task(&app, &seed, "p").await;
    let subtask = crate::testkit::new_subtask(&app.pool, &seed, "s", parent.id).await;
    crate::testkit::insert_run(&app.pool, subtask.id, 1, "succeeded").await;
    crate::testkit::set_task_status(&app.pool, subtask.id, df_core::TaskStatus::Completed).await;
    delete(&app, &parent.key).await;

    let html = text(app.get("/tasks?status=deleted", &cookie).await).await;

    let keys = row_keys(&html);
    assert!(keys.contains(&parent.key.to_string()), "{keys:?}");
    assert!(keys.contains(&subtask.key.to_string()), "{keys:?}");
    // Flat rows: no disclosure control opens subtasks under the Deleted filter.
    assert!(!html.contains("aria-label=\"Show subtasks of"), "{html}");
    // The live filters list neither.
    let done = text(app.get("/tasks?status=done", &cookie).await).await;
    assert!(!done.contains(">p<") && !done.contains(">s<"), "{done}");
}

// Scenario "Deleted subtasks in open rows" (`task-ui`): an open row lists only its live
// subtasks.
#[tokio::test]
async fn an_open_row_leaves_out_a_deleted_subtask() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let parent = new_task(&app.pool, &seed, "p").await;
    let deleted = crate::testkit::new_subtask(&app.pool, &seed, "deleted subtask", parent.id).await;
    let live = crate::testkit::new_subtask(&app.pool, &seed, "live subtask", parent.id).await;
    for subtask in [&deleted, &live] {
        crate::testkit::insert_run(&app.pool, subtask.id, 1, "succeeded").await;
        crate::testkit::set_task_status(&app.pool, subtask.id, df_core::TaskStatus::Completed)
            .await;
    }
    crate::testkit::set_task_status(&app.pool, live.id, df_core::TaskStatus::Waiting).await;
    crate::testkit::set_task_status(&app.pool, parent.id, df_core::TaskStatus::Completed).await;
    delete(&app, &deleted.key).await;

    let html = text(
        app.get(&format!("/tasks?open={}", parent.key), &cookie)
            .await,
    )
    .await;

    let keys = row_keys(&html);
    assert!(keys.contains(&live.key.to_string()), "{keys:?}");
    assert!(
        !keys.contains(&deleted.key.to_string()),
        "the open row leaves out the deleted subtask: {keys:?}"
    );
}

// Scenario "Deleted task leaves Done" (`task-ui`, "Task list filters"): the live update removes
// the row of a task that was deleted.
#[tokio::test]
async fn a_deleted_task_leaves_the_done_list_without_a_reload() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = completed_task(&app, &seed, "leaves the list").await;
    let mut sse =
        crate::testkit::SseReader::new(app.get("/tasks/events?status=done", &cookie).await);
    let first = sse.next().await;
    assert!(first.data.contains("leaves the list"), "{}", first.data);

    delete(&app, &task.key).await;

    let frame = sse.next_within(std::time::Duration::from_secs(2)).await;
    assert!(
        !frame.data.contains("id=\"row-DF-1\""),
        "the deleted task left the list: {}",
        frame.data
    );
}

// Scenario "Done counter after a deletion" (`task-ui`): the project menu of the list counts only
// live tasks.
#[tokio::test]
async fn the_project_menu_counts_exclude_deleted_tasks() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let gone = completed_task(&app, &seed, "gone").await;

    // The project menu counts the tasks of the current status group (Done here).
    let before = text(app.get("/tasks?status=done", &cookie).await).await;
    assert!(before.contains("DF · 1"), "{before}");

    delete(&app, &gone.key).await;

    let after = text(app.get("/tasks?status=done", &cookie).await).await;
    assert!(after.contains("DF · 0"), "{after}");
    assert!(!after.contains("DF · 1"), "{after}");
}
