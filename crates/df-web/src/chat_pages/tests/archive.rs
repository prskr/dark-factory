//! The archive modal: list, search, a selected chat with its tabs, an opened artifact and
//! Unarchive.

use axum::http::StatusCode;

use super::{agent_says, between, delete, deleted_chat, idle_chat};
use crate::testkit::{TestApp, new_chat, text};

/// Archives the chat and returns it.
async fn archived(app: &TestApp, chat: &df_db::TaskRow) {
    df_db::chats::archive_chat(&app.pool, chat.id, crate::testkit::actor().0)
        .await
        .unwrap();
}

async fn artifact(app: &TestApp, chat: &df_db::TaskRow, name: &str, content: &str) {
    sqlx::query(
        "INSERT INTO task_artifacts (task_id, name, kind, mime_type, size, content, sha256)
         VALUES ($1, $2, 'text', 'text/markdown', $3, convert_to($4, 'UTF8'), $5)",
    )
    .bind(chat.id.as_uuid())
    .bind(name)
    .bind(i64::try_from(content.len()).unwrap())
    .bind(content)
    .bind(format!("{:0>64}", name.len()))
    .execute(&app.pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_modal_lists_the_archived_chats_with_persona_topic_key_message_artifacts_and_date() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (seed, chat) = idle_chat(&app).await;
    agent_says(&app, &chat, "The plan is ready.").await;
    artifact(&app, &chat, "plan.md", "# Plan").await;
    archived(&app, &chat).await;
    new_chat(&app.pool, &seed, "Still open").await;

    let html = text(app.get_htmx("/chats/archive?project=DF", &cookie).await).await;

    assert!(html.contains("<dialog id=\"archive\""), "{html}");
    let list = between(&html, "<ul class=\"min-h-0", "</ul>");
    for needle in [
        "Linus",
        "Plan the Helm chart release",
        "DF-1-CHAT",
        "The plan is ready.",
        "1 artifacts",
        "archived",
    ] {
        assert!(list.contains(needle), "{needle}: {list}");
    }
    assert!(!html.contains("Still open"), "{html}");
    assert!(
        html.contains("name=\"q\"") && html.contains("archiveModal("),
        "{html}"
    );
}

// Scenario "Search".
#[tokio::test]
async fn the_search_lists_the_archived_chats_whose_topic_persona_or_messages_match() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (seed, helm) = idle_chat(&app).await;
    let other = new_chat(&app.pool, &seed, "Triage the backlog").await;
    crate::testkit::set_task_status(&app.pool, other.id, df_core::TaskStatus::Waiting).await;
    archived(&app, &helm).await;
    archived(&app, &other).await;

    let html = text(
        app.get_htmx("/chats/archive?project=DF&part=body&q=HELM", &cookie)
            .await,
    )
    .await;

    assert!(
        html.starts_with("<div id=\"archive-body\""),
        "the body alone: {html}"
    );
    assert!(
        html.contains("DF-1-CHAT") && !html.contains("DF-2-CHAT"),
        "{html}"
    );
    assert!(html.contains("1 of 2 archived"), "{html}");
    let none = text(
        app.get_htmx("/chats/archive?project=DF&part=body&q=zzz", &cookie)
            .await,
    )
    .await;
    assert!(none.contains("No archived chat matches."), "{none}");
}

// Scenario "Chats on phones": the archive fills the screen below its header.
#[tokio::test]
async fn the_archive_body_fills_the_screen_on_a_phone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    idle_chat(&app).await;

    let html = text(
        app.get_htmx("/chats/archive?project=DF&part=body", &cookie)
            .await,
    )
    .await;

    assert!(html.contains("h-[calc(100dvh-4.625rem)]"), "{html}");
}

#[tokio::test]
async fn selecting_a_chat_turns_the_list_into_a_sidebar_beside_a_read_only_transcript() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (_, chat) = idle_chat(&app).await;
    agent_says(&app, &chat, "Everything is decided.").await;
    archived(&app, &chat).await;

    let html = text(
        app.get_htmx(
            "/chats/archive?project=DF&part=body&chat=DF-1-CHAT",
            &cookie,
        )
        .await,
    )
    .await;

    assert!(html.contains("md:w-80"), "the list is a sidebar: {html}");
    let pane = between(
        &html,
        "<section class=\"flex min-h-0 min-w-0 flex-1 flex-col\"",
        "</section>",
    );
    assert!(
        pane.contains("Everything is decided.") && pane.contains("id=\"transcript\""),
        "{pane}"
    );
    for tab in ["Transcript", "Artifacts"] {
        assert!(
            between(pane, "role=\"tablist\"", "</div>").contains(tab),
            "{tab}"
        );
    }
    assert!(pane.contains("Unarchive"), "{pane}");
    assert!(
        !pane.contains("id=\"message-box\"") && !pane.contains("name=\"message\""),
        "read-only: {pane}"
    );
}

// Scenario "Open an archived artifact".
#[tokio::test]
async fn the_artifacts_tab_shows_cards_and_an_opened_artifact_replaces_them_with_a_way_back() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (_, chat) = idle_chat(&app).await;
    artifact(&app, &chat, "triage-summary.md", "# Triage\n\nAll sorted.").await;
    artifact(&app, &chat, "second.md", "# Second").await;
    archived(&app, &chat).await;

    let cards = text(
        app.get_htmx(
            "/chats/archive?project=DF&part=body&chat=DF-1-CHAT&tab=artifacts",
            &cookie,
        )
        .await,
    )
    .await;
    let grid = between(&cards, "<ul class=\"grid", "</ul>");
    assert!(
        grid.contains("sm:grid-cols-2") && grid.contains("xl:grid-cols-3"),
        "several per row: {grid}"
    );
    assert_eq!(grid.matches("<li>").count(), 2, "{grid}");
    assert!(grid.contains("artifact=triage-summary.md"), "{grid}");

    let opened = text(
        app.get_htmx(
            "/chats/archive?project=DF&part=body&chat=DF-1-CHAT&tab=artifacts&artifact=triage-summary.md",
            &cookie,
        )
        .await,
    )
    .await;
    assert!(
        opened.contains("<h1>Triage</h1>") || opened.contains("Triage"),
        "{opened}"
    );
    assert!(opened.contains("All sorted."), "{opened}");
    assert!(
        !opened.contains("<ul class=\"grid"),
        "the cards are replaced: {opened}"
    );
    let back = between(
        &opened,
        "class=\"flex min-h-11 items-center gap-1 border-b",
        "</a>",
    );
    assert!(back.contains("Artifacts"), "{back}");
    assert!(
        opened.contains("tab=artifacts"),
        "the way back leads to the cards: {opened}"
    );
}

#[tokio::test]
async fn the_modal_refuses_a_chat_that_is_not_archived_or_a_project_that_does_not_exist() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    idle_chat(&app).await;

    let open = app
        .get_htmx(
            "/chats/archive?project=DF&part=body&chat=DF-1-CHAT",
            &cookie,
        )
        .await;
    assert_eq!(open.status(), StatusCode::NOT_FOUND);
    let unknown = app.get_htmx("/chats/archive?project=NOPE", &cookie).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

// Scenario "Unarchive from the modal".
#[tokio::test]
async fn unarchiving_from_the_modal_opens_the_chat_in_the_chat_view() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (_, chat) = idle_chat(&app).await;
    archived(&app, &chat).await;

    let modal = text(
        app.get_htmx(
            "/chats/archive?project=DF&part=body&chat=DF-1-CHAT",
            &cookie,
        )
        .await,
    )
    .await;
    assert!(
        modal.contains("hx-post=\"/chats/DF-1-CHAT/unarchive\""),
        "{modal}"
    );
    let response = app.post("/chats/DF-1-CHAT/unarchive", "", &cookie).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        crate::testkit::header_str(&response, "hx-redirect"),
        "/chats/DF-1-CHAT"
    );
    let page = text(app.get("/chats/DF-1-CHAT", &cookie).await).await;
    assert!(page.contains("id=\"message-box\""), "{page}");
}

// Scenario "Deleted chats" (spec `chat-ui`, "Deleted chats in the archive modal"): the toggle
// switches the modal to the deleted chats, titled "Deleted chats", each with persona, key and
// deletion date; a row opens the deleted chat page.
#[tokio::test]
async fn the_deleted_toggle_lists_the_deleted_chats() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (seed, archived_chat) = idle_chat(&app).await;
    archived(&app, &archived_chat).await;
    let deleted = deleted_chat(&app, &seed).await;

    let modal = text(app.get_htmx("/chats/archive?project=DF", &cookie).await).await;
    assert!(modal.contains(">Archived chats<"), "{modal}");
    assert!(
        modal.contains(">Archived</a>") && modal.contains(">Deleted</a>"),
        "the toggle: {modal}"
    );
    // The toggle sits next to the count (design boards), below the search field.
    let count_at = modal.find("of 1 archived").unwrap();
    let toggle_at = modal.find(">Archived</a>").unwrap();
    assert!(
        count_at < toggle_at,
        "the toggle follows the count: {modal}"
    );
    let list = between(&modal, "<ul class=\"min-h-0", "</ul>");
    assert!(list.contains(&archived_chat.key.to_string()), "{list}");
    assert!(
        !list.contains(&deleted.key.to_string()),
        "a deleted chat is not archived: {list}"
    );

    let deleted_view = text(
        app.get_htmx("/chats/archive?project=DF&view=deleted", &cookie)
            .await,
    )
    .await;
    assert!(deleted_view.contains(">Deleted chats<"), "{deleted_view}");
    assert!(deleted_view.contains("1 deleted"), "{deleted_view}");
    assert!(
        deleted_view.contains("placeholder=\"Search topic and persona\""),
        "a deleted chat's messages are no longer searched: {deleted_view}"
    );
    let list = between(&deleted_view, "<ul class=\"min-h-0", "</ul>");
    assert!(list.contains(&deleted.key.to_string()), "{list}");
    assert!(list.contains("Linus"), "{list}");
    assert!(list.contains("deleted"), "the deletion date: {list}");
    assert!(
        list.contains(&format!("href=\"/chats/{}\"", deleted.key)),
        "the row opens the deleted chat page: {list}"
    );
    assert!(
        !list.contains(&archived_chat.key.to_string()),
        "an archived chat is not deleted: {list}"
    );
}

// The pane of a selected archived chat has the three-dot menu with Unarchive, Export and Delete,
// the export warning and the delete confirmation with "Export first" (spec `chat-ui`, "Archive
// modal", "Delete an archived chat", "Export a chat").
#[tokio::test]
async fn the_pane_menu_offers_unarchive_export_and_delete_with_their_dialogs() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (_, chat) = idle_chat(&app).await;
    archived(&app, &chat).await;

    let modal = text(
        app.get_htmx(
            "/chats/archive?project=DF&part=body&chat=DF-1-CHAT",
            &cookie,
        )
        .await,
    )
    .await;

    let pane = between(
        &modal,
        "<section class=\"flex min-h-0 min-w-0 flex-1 flex-col\"",
        "</section>",
    );
    assert!(pane.contains("aria-label=\"Chat menu\""), "{pane}");
    for item in ["Unarchive", "Export", "Delete"] {
        assert!(pane.contains(item), "{item}: {pane}");
    }
    assert!(
        pane.contains("hx-post=\"/chats/DF-1-CHAT/unarchive\""),
        "{pane}"
    );
    // Scenario "Export from the archive modal": the warning, and Download hrefs the archive.
    assert!(pane.contains("Export DF-1-CHAT?"), "{pane}");
    assert!(pane.contains("href=\"/chats/DF-1-CHAT/export\""), "{pane}");
    // Scenario "Delete without retention": no retention period is set, Delete is offered with
    // "Export first".
    assert!(pane.contains("Delete DF-1-CHAT?"), "{pane}");
    assert!(
        pane.contains("Deletes DF-1-CHAT. This cannot be undone."),
        "{pane}"
    );
    assert!(
        pane.contains(
            "Transcript, messages, artifacts, workspace, and each run's detail text and summary."
        ),
        "{pane}"
    );
    assert!(
        pane.contains("Topic, persona, key, run numbers, outcomes and times, and usage."),
        "{pane}"
    );
    assert!(
        pane.contains("“Export first” downloads DF-1-CHAT.zip before you delete."),
        "{pane}"
    );
    assert!(
        pane.contains("hx-post=\"/chats/DF-1-CHAT/delete\""),
        "{pane}"
    );
    assert!(
        !pane.contains("Deleted with it"),
        "a chat without subtasks has no subtree to list: {pane}"
    );
}

// The delete confirmation of a chat lists its subtree like the task dialog does: the delete
// removes the chat's subtasks at every depth (`task-retention` D7, spec `chat-ui`, "Delete an
// archived chat").
#[tokio::test]
async fn the_chat_delete_confirmation_lists_its_subtree() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (seed, chat) = idle_chat(&app).await;
    let subtask =
        crate::testkit::new_subtask(&app.pool, &seed, "Draft the announcement", chat.id).await;
    crate::testkit::insert_run(&app.pool, subtask.id, 1, "succeeded").await;
    crate::testkit::set_task_status(&app.pool, subtask.id, df_core::TaskStatus::Completed).await;
    archived(&app, &chat).await;

    let modal = text(
        app.get_htmx(
            &format!("/chats/archive?project=DF&part=body&chat={}", chat.key),
            &cookie,
        )
        .await,
    )
    .await;

    let pane = between(
        &modal,
        "<section class=\"flex min-h-0 min-w-0 flex-1 flex-col\"",
        "</section>",
    );
    assert!(
        pane.contains(&format!(
            "Deletes {} and its subtasks. This cannot be undone.",
            chat.key
        )),
        "{pane}"
    );
    let deleted_with = between(pane, "Deleted with it", "</ul>");
    assert!(
        deleted_with.contains(&subtask.key.to_string()),
        "{deleted_with}"
    );
    assert!(
        deleted_with.contains("Draft the announcement"),
        "{deleted_with}"
    );
    assert!(
        deleted_with.contains(&format!("href=\"/tasks/{}\"", subtask.key)),
        "the row links to the subtask page: {deleted_with}"
    );
}

// Scenario "Delete from the archive modal": the deleted chat leaves the archived list and is
// listed under "Deleted".
#[tokio::test]
async fn deleting_from_the_modal_moves_the_chat_to_the_deleted_list() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (_, chat) = idle_chat(&app).await;
    archived(&app, &chat).await;

    let response = app.post("/chats/DF-1-CHAT/delete", "", &cookie).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        crate::testkit::header_str(&response, "hx-redirect"),
        "/chats/DF-1-CHAT"
    );

    let archived_list = text(app.get_htmx("/chats/archive?project=DF", &cookie).await).await;
    let list = between(&archived_list, "<ul class=\"min-h-0", "</ul>");
    assert!(!list.contains("DF-1-CHAT"), "no longer archived: {list}");
    let deleted_view = text(
        app.get_htmx("/chats/archive?project=DF&view=deleted", &cookie)
            .await,
    )
    .await;
    assert!(deleted_view.contains("DF-1-CHAT"), "{deleted_view}");
}

// A deleted chat selected in the archive modal serves none of its content: the modal answers
// 410 Gone on the transcript tab, the artifacts tab and an opened artifact, like every other
// content route (`task-retention` D9, spec "Manual delete").
#[tokio::test]
async fn a_deleted_chat_selected_in_the_modal_answers_gone() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (_, chat) = idle_chat(&app).await;
    agent_says(&app, &chat, "Everything is decided.").await;
    artifact(&app, &chat, "triage.md", "# Triage").await;
    archived(&app, &chat).await;
    delete(&app, &chat.key).await;

    for uri in [
        format!("/chats/archive?project=DF&part=body&chat={}", chat.key),
        format!(
            "/chats/archive?project=DF&part=body&chat={}&tab=artifacts",
            chat.key
        ),
        format!(
            "/chats/archive?project=DF&part=body&chat={}&tab=artifacts&artifact=triage.md",
            chat.key
        ),
    ] {
        let response = app.get_htmx(&uri, &cookie).await;
        assert_eq!(response.status(), StatusCode::GONE, "{uri}");
    }
    // The content is still stored; the modal refuses to serve it, not because it is gone.
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM transcript_items WHERE task_id = $1")
        .bind(chat.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(items > 0, "the purge has not run");
    let artifacts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM task_artifacts WHERE task_id = $1")
            .bind(chat.id.as_uuid())
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(artifacts, 1, "the purge has not run");
}

// Delete in the archive menu is disabled with the reason when the chat is not deletable (spec
// `chat-ui`, "Delete an archived chat": Delete is enabled when the chat is deletable), like the
// task menu; the disabled button names the reason through aria-describedby.
#[tokio::test]
async fn delete_in_the_archive_menu_is_disabled_with_the_reason_while_a_subtask_runs() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let (seed, chat) = idle_chat(&app).await;
    archived(&app, &chat).await;
    let subtask = crate::testkit::new_subtask(&app.pool, &seed, "s", chat.id).await;
    crate::testkit::insert_run(&app.pool, subtask.id, 1, "running").await;
    crate::testkit::set_task_status(&app.pool, subtask.id, df_core::TaskStatus::Running).await;

    let modal = text(
        app.get_htmx(
            &format!("/chats/archive?project=DF&part=body&chat={}", chat.key),
            &cookie,
        )
        .await,
    )
    .await;
    let pane = between(
        &modal,
        "<section class=\"flex min-h-0 min-w-0 flex-1 flex-col\"",
        "</section>",
    );

    let delete_at = pane.find(">Delete<").unwrap();
    let button = &pane[pane[..delete_at].rfind("<button").unwrap()..];
    let button = &button[..button.find('>').unwrap()];
    assert!(button.contains("disabled"), "{button}");
    assert!(
        button.contains("aria-describedby=\"chat-delete-reason\""),
        "{button}"
    );
    assert!(pane.contains("id=\"chat-delete-reason\""), "{pane}");
    assert!(
        pane.contains(&format!("{} is still running", subtask.key)),
        "the tooltip names the blocking subtask: {pane}"
    );
    assert!(
        !pane.contains("$refs.archiveDeleteDialog.showModal()"),
        "no dialog opens from the disabled item: {pane}"
    );
}
