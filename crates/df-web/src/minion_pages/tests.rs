//! The 🪄 handlers and the state of the buttons in the rendered forms.

use axum::http::StatusCode;
use df_minion::{CompleteReply, JobKind, ModelCallError};

use super::*;
use crate::testkit::{TestApp, form, new_task, seed, text};

/// Selects the model of the test provider for the minion.
async fn minion_on(app: &TestApp) {
    sqlx::query("UPDATE minion_settings SET provider_id = (SELECT id FROM model_providers LIMIT 1), model_id = 'claude-sonnet-5-5'")
        .execute(&app.pool)
        .await
        .unwrap();
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the scripted answers of the fake are results"
)]
fn answer(text: &str) -> Result<CompleteReply, ModelCallError> {
    Ok(CompleteReply {
        text: text.into(),
        truncated: false,
    })
}

async fn task_with_description(app: &TestApp, description: &str) {
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "t").await;
    sqlx::query("UPDATE tasks SET description = $2 WHERE id = $1")
        .bind(task.id.as_uuid())
        .bind(description)
        .execute(&app.pool)
        .await
        .unwrap();
}

async fn stored_title(app: &TestApp) -> (String, String) {
    sqlx::query_as("SELECT title, title_source FROM tasks")
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_title_suggestion_is_the_sanitized_answer_and_stores_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    task_with_description(&app, "Stop the nightly dupes").await;
    minion_on(&app).await;
    app.minion_call
        .script([answer("\"Stop duplicate backups\"\n")]);
    let before = stored_title(&app).await;

    let response = app
        .post("/minion/tasks/DF-1/title-suggestion", "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(text(response).await, "Stop duplicate backups");
    assert_eq!(stored_title(&app).await, before);
    let calls = app.minion_call.calls();
    assert_eq!(calls[0].caller.job, JobKind::TaskTitle);
    assert!(calls[0].input.contains("Stop the nightly dupes"));
    let (project, task): (Uuid, Uuid) = sqlx::query_as("SELECT project_id, id FROM tasks")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(calls[0].caller.about.project_id, Some(project));
    assert_eq!(calls[0].caller.about.task_id, Some(task));
}

#[tokio::test]
async fn the_title_suggestion_names_the_reasoning_effort_only_when_the_provider_rejected_it() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    task_with_description(&app, "d").await;
    minion_on(&app).await;
    app.minion_call.script([
        Err(ModelCallError::EffortRejected("INVALID_ARGUMENT".into())),
        Err(ModelCallError::Permanent("INVALID_ARGUMENT".into())),
    ]);

    let rejected = app
        .post("/minion/tasks/DF-1/title-suggestion", "", &cookie)
        .await;
    let other = app
        .post("/minion/tasks/DF-1/title-suggestion", "", &cookie)
        .await;

    assert_eq!(rejected.status(), StatusCode::BAD_GATEWAY);
    assert!(rejected.headers().contains_key(CALL_FAILED_HEADER));
    assert!(other.headers().contains_key(CALL_FAILED_HEADER));
    let rejected = text(rejected).await;
    assert!(rejected.contains("reasoning effort"), "{rejected}");
    assert_eq!(text(other).await, "");
}

#[tokio::test]
async fn a_failed_chat_topic_suggestion_leaves_the_error_text_to_the_topic_field() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    crate::testkit::new_chat(&app.pool, &seed, "Plan the Helm chart release").await;
    minion_on(&app).await;
    app.minion_call
        .script([Err(ModelCallError::Retryable("UNAVAILABLE: gone".into()))]);

    let response = app
        .post("/minion/tasks/DF-1-CHAT/title-suggestion", "", &cookie)
        .await;
    let page = text(app.get("/chats/DF-1-CHAT", &cookie).await).await;

    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    let body = text(response).await;
    assert!(!body.contains("title"), "{body}");
    assert!(page.contains(TOPIC_ERROR), "the topic field's own error");
    assert!(
        !page.contains(TITLE_ERROR),
        "no title error on the chat page"
    );
}

#[tokio::test]
async fn the_minion_routes_refuse_a_request_without_a_session_like_every_board_member_route() {
    let app = TestApp::new().await;
    task_with_description(&app, "d").await;
    // What another state-changing board member route answers without a session.
    let board = app.post("/tasks/DF-1/title", "title=x", "").await.status();
    assert_ne!(board, StatusCode::OK);

    for (uri, body) in [
        ("/minion/tasks/DF-1/title-suggestion", ""),
        ("/minion/description-suggestion", "system_prompt=x"),
    ] {
        let response = app.post(uri, body, "").await;

        assert_eq!(response.status(), board, "{uri}");
        assert!(app.minion_call.calls().is_empty(), "{uri}");
    }
}

#[tokio::test]
async fn the_title_suggestion_refuses_an_empty_description_and_an_unknown_task_and_a_minion_that_is_off()
 {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    task_with_description(&app, "  ").await;

    minion_on(&app).await;
    let empty = app
        .post("/minion/tasks/DF-1/title-suggestion", "", &cookie)
        .await;
    let unknown = app
        .post("/minion/tasks/DF-99/title-suggestion", "", &cookie)
        .await;

    assert_eq!(empty.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(text(empty).await, NO_DESCRIPTION_TOOLTIP);
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    sqlx::query("UPDATE tasks SET description = 'd'")
        .execute(&app.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE minion_settings SET provider_id = NULL, model_id = NULL")
        .execute(&app.pool)
        .await
        .unwrap();
    let off_now = app
        .post("/minion/tasks/DF-1/title-suggestion", "", &cookie)
        .await;
    assert_eq!(off_now.status(), StatusCode::CONFLICT);
    assert_eq!(text(off_now).await, OFF_TOOLTIP);
}

#[tokio::test]
async fn the_description_suggestion_takes_the_prompt_of_the_form_and_stores_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;
    minion_on(&app).await;
    app.minion_call.script([answer("Reviews kernel patches.")]);
    let persona: Uuid = sqlx::query_scalar("SELECT id FROM personas")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let body = form(&[
        ("system_prompt", "Review kernel patches (unsaved)."),
        ("persona_id", &persona.to_string()),
    ]);

    let response = app
        .post("/minion/description-suggestion", &body, &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(text(response).await, "Reviews kernel patches.");
    let calls = app.minion_call.calls();
    assert_eq!(calls[0].caller.job, JobKind::PersonaDescription);
    assert_eq!(calls[0].caller.about.persona_id, Some(persona));
    assert!(calls[0].input.contains("(unsaved)"));
    let stored: String = sqlx::query_scalar("SELECT description FROM personas")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(stored, "");
}

#[tokio::test]
async fn the_description_suggestion_refuses_an_empty_prompt_and_answers_the_error_text_on_failure()
{
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;
    minion_on(&app).await;

    let empty = app
        .post(
            "/minion/description-suggestion",
            &form(&[("system_prompt", "  ")]),
            &cookie,
        )
        .await;
    app.minion_call
        .script([Err(ModelCallError::Retryable("UNAVAILABLE: gone".into()))]);
    let failed = app
        .post(
            "/minion/description-suggestion",
            &form(&[("system_prompt", "x")]),
            &cookie,
        )
        .await;

    assert_eq!(empty.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(text(empty).await, NO_PROMPT_TOOLTIP);
    assert_eq!(failed.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(text(failed).await, "");
}

/// The opening tag of the first element with `attribute="value"` in `html`, up to the button.
fn button_of<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html
        .find(&format!(r#"aria-label="{label}""#))
        .unwrap_or_else(|| panic!("no button {label}: {html}"));
    let start = html[..at].rfind("<span").unwrap();
    &html[start..at + html[at..].find("</button>").unwrap()]
}

#[tokio::test]
async fn the_title_button_is_disabled_with_its_reason_while_the_minion_is_off_or_the_description_is_empty()
 {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    task_with_description(&app, "A description").await;
    let label = "Generate title from the description";

    let off = text(app.get("/tasks/DF-1", &cookie).await).await;
    minion_on(&app).await;
    let on = text(app.get("/tasks/DF-1", &cookie).await).await;
    sqlx::query("UPDATE tasks SET description = ''")
        .execute(&app.pool)
        .await
        .unwrap();
    let empty = text(app.get("/tasks/DF-1", &cookie).await).await;

    let off = button_of(&off, label);
    assert!(
        off.contains(" disabled ") && off.contains(OFF_TOOLTIP),
        "{off}"
    );
    let on = button_of(&on, label);
    assert!(
        !on.contains(" disabled ") && !on.contains(r#" title=""#),
        "{on}"
    );
    let empty = button_of(&empty, label);
    assert!(
        empty.contains(" disabled ") && empty.contains(NO_DESCRIPTION_TOOLTIP),
        "{empty}"
    );
}

#[tokio::test]
async fn the_description_button_is_on_the_persona_page_and_not_in_the_new_persona_modal() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;
    let persona: Uuid = sqlx::query_scalar("SELECT id FROM personas")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let label = "Generate description from the system prompt";

    let off = text(app.get(&format!("/personas/{persona}"), &cookie).await).await;
    minion_on(&app).await;
    let on = text(app.get(&format!("/personas/{persona}"), &cookie).await).await;
    let modal = text(app.get_htmx("/personas/new", &cookie).await).await;

    let off_button = button_of(&off, label);
    assert!(
        off_button.contains(" disabled ") && off_button.contains(OFF_TOOLTIP),
        "{off_button}"
    );
    let on_button = button_of(&on, label);
    assert!(!on_button.contains(" disabled "), "{on_button}");
    // The component posts the prompt of the form and the persona; an empty prompt disables it.
    let config = on.replace("&quot;", "\"");
    assert!(
        config.contains(r#""emptyField":"system_prompt""#),
        "{config}"
    );
    assert!(config.contains(NO_PROMPT_TOOLTIP), "{config}");
    assert!(on.contains(&persona.to_string()));
    assert!(!modal.contains(label), "{modal}");
}

#[tokio::test]
async fn the_title_button_sits_inside_the_input_at_its_right_end_and_the_title_truncates_before_it()
{
    let app = TestApp::new().await;
    let cookie = app.login().await;
    task_with_description(&app, "A description").await;
    minion_on(&app).await;

    let page = text(app.get("/tasks/DF-1", &cookie).await).await;

    let at = page.find(r#"id="title""#).unwrap();
    let wrapper = &page[page[..at].rfind(r#"<div class="relative""#).unwrap()..];
    let wrapper = &wrapper[..wrapper.find("</button>").unwrap()];
    assert!(
        wrapper.contains("pr-12 md:pr-9"),
        "room for the button: {wrapper}"
    );
    assert!(
        wrapper.contains("read-only:border-strong read-only:bg-sunk"),
        "{wrapper}"
    );
    assert!(wrapper.contains("absolute right-0.5 top-1/2"), "{wrapper}");
    assert!(
        wrapper.contains("size-10") && wrapper.contains("md:size-7.5"),
        "{wrapper}"
    );
    assert!(wrapper.contains("disabled:opacity-50\""), "{wrapper}");
}

#[tokio::test]
async fn the_description_button_sits_in_the_box_4_px_from_its_edges_with_the_error_left_of_the_counter()
 {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    seed(&app.pool).await;
    minion_on(&app).await;
    let persona: Uuid = sqlx::query_scalar("SELECT id FROM personas")
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let page = text(app.get(&format!("/personas/{persona}"), &cookie).await).await;

    let at = page.find(r#"id="description""#).unwrap();
    let from_box = &page[page[..at].rfind(r#"<div class="relative""#).unwrap()..];
    let textarea = &from_box[..from_box.find("</textarea>").unwrap()];
    assert!(
        textarea.contains("pr-12 md:pr-10"),
        "the text wraps before the button"
    );
    let button = from_box.find("absolute bottom-1 right-1").unwrap();
    let line = from_box.find(r#"<div class="mt-1 flex"#).unwrap();
    assert!(button < line, "the button is in the box, above the line");
    let line = &from_box[line..];
    assert!(
        line.find(r#"role="alert""#).unwrap() < line.find("ml-auto").unwrap(),
        "the error is left of the counter: {line}"
    );
}

#[tokio::test]
async fn the_chat_topic_rename_has_the_button_with_the_states_of_the_title_button() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    crate::testkit::new_chat(&app.pool, &seed, "Plan the Helm chart release").await;
    let label = "Generate topic from the first message";

    let off = text(app.get("/chats/DF-1-CHAT", &cookie).await).await;
    minion_on(&app).await;
    let on = text(app.get("/chats/DF-1-CHAT", &cookie).await).await;

    let off = button_of(&off, label);
    assert!(
        off.contains(" disabled ") && off.contains(OFF_TOOLTIP),
        "{off}"
    );
    let on = button_of(&on, label);
    assert!(
        !on.contains(" disabled ") && !on.contains(r#" title=""#),
        "{on}"
    );
}

#[tokio::test]
async fn a_chat_topic_suggestion_is_made_from_the_first_message_and_stores_nothing() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let chat = crate::testkit::new_chat(&app.pool, &seed, "Plan the Helm chart release").await;
    minion_on(&app).await;
    app.minion_call.script([answer("Helm chart release plan")]);
    let before = stored_title(&app).await;

    let response = app
        .post("/minion/tasks/DF-1-CHAT/title-suggestion", "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(text(response).await, "Helm chart release plan");
    assert_eq!(stored_title(&app).await, before);
    let calls = app.minion_call.calls();
    assert!(calls[0].input.contains("Plan the Helm chart release"));
    assert_eq!(calls[0].caller.about.task_id, Some(chat.id.as_uuid()));
}

#[test]
#[expect(
    deprecated,
    reason = "legacy: compares script text, to be replaced by a browser test"
)]
fn the_component_makes_the_field_read_only_while_the_call_runs_and_shows_the_error() {
    let script = crate::assets::script_source("minionSuggest.ts");

    assert!(script.contains("Alpine.data('minionSuggest'"));
    assert!(script.contains("target.readOnly = true"));
    assert!(script.contains("target.readOnly = false"));
    assert!(script.contains("this.error = "));
    // A failed call shows the error of the field plus the hint of the answer, never its own text.
    assert!(script.contains("config.error + "));
    // The text of a 502 that is not the handler's (a proxy) is not appended.
    assert!(script.contains(&format!("response.headers.has('{CALL_FAILED_HEADER}')")));
    assert!(script.contains("(marked && plain ? text : '')"));
    assert!(script.contains("this.running = true"));
}
