//! The "Memory" section of a run card on the task and chat pages and the stored block's modal
//! (`specs/agent-memory/spec.md`, "Memory on the run view").

use axum::http::StatusCode;
use df_core::memory::{MemoryReason, MemoryText};
use df_core::{PersonaId, Principal, RunId};
use df_db::catalog::Actor;
use df_db::memories::{self, NewMemory};

use crate::testkit::{TestApp, insert_run, new_chat, new_task, seed, text};

/// A page of the app with a project, a persona and a logged-in board member.
struct Env {
    app: TestApp,
    cookie: String,
    seed: crate::testkit::Seed,
}

impl Env {
    async fn new() -> Self {
        let app = TestApp::new().await;
        let seed = seed(&app.pool).await;
        let cookie = app.login().await;
        Self { app, cookie, seed }
    }

    fn project(&self) -> df_core::ProjectId {
        df_core::ProjectId::from_uuid(self.seed.project)
    }

    fn agent(&self, task: df_core::TaskId, run: RunId) -> Principal {
        Principal::agent(
            PersonaId::from_uuid(self.seed.persona),
            "Linus",
            Some(run),
            task,
        )
    }

    async fn peter(&self) -> Principal {
        let user = df_db::users::upsert_user(&self.app.pool, "https://idp.test", "sub-1", "Peter")
            .await
            .unwrap();
        Principal::human(user, "Peter")
    }

    async fn memory(
        &self,
        by: &Principal,
        summary: &str,
        pinned: bool,
    ) -> df_core::memory::MemoryId {
        let text = MemoryText::parse(summary, "Some content").unwrap();
        memories::create(
            &self.app.pool,
            Actor {
                principal: by,
                roles: &[],
            },
            &NewMemory {
                project: self.project(),
                persona: None,
                text: &text,
                pinned,
            },
        )
        .await
        .unwrap()
        .id
    }
}

/// The text of the "Memory" part of the first run card.
fn memory_part(html: &str) -> &str {
    let start = html
        .find("id=\"run-memory-")
        .unwrap_or_else(|| panic!("no memory section: {html}"));
    let rest = &html[start..];
    let end = rest
        .find("Open in Memory tab</a>")
        .map_or(rest.len(), |at| at + "Open in Memory tab</a>".len());
    &rest[..end]
}

#[tokio::test]
async fn a_run_that_got_a_block_and_changed_memories_shows_counts_changes_and_the_links() {
    let env = Env::new().await;
    let task = new_task(&env.app.pool, &env.seed, "t").await;
    let earlier_run = RunId::from_uuid(insert_run(&env.app.pool, task.id, 1, "succeeded").await);
    let peter = env.peter().await;
    env.memory(&peter, "Runner is cold", true).await;
    let agent = env.agent(task.id, earlier_run);
    let doomed = env.memory(&agent, "Old fact", false).await;
    env.memory(&agent, "Another", false).await;
    let run = RunId::from_uuid(insert_run(&env.app.pool, task.id, 2, "running").await);
    memories::ensure_run_memory_context(&env.app.pool, run)
        .await
        .unwrap();
    let agent = env.agent(task.id, run);
    let created = env
        .memory(&agent, "Test foo is flaky under RBE", false)
        .await;
    memories::delete(
        &env.app.pool,
        Actor {
            principal: &agent,
            roles: &[],
        },
        doomed,
        Some(&MemoryReason::parse("fixed").unwrap()),
    )
    .await
    .unwrap();

    let html = text(env.app.get("/tasks/DF-1", &env.cookie).await).await;

    let part = memory_part(&html[html.find(&format!("id=\"run-card-{run}\"")).unwrap()..]);
    assert!(part.contains(">Memory<"), "{part}");
    assert!(part.contains("1 pinned, 2 in index"), "{part}");
    assert!(part.contains(">Show block<"), "{part}");
    assert!(
        part.contains(&format!("hx-get=\"/tasks/DF-1/runs/{run}/memory-block\"")),
        "{part}"
    );
    assert!(part.contains(">Changed<"), "{part}");
    assert!(
        part.contains(&created.to_string())
            && part.contains("Created")
            && part.contains("Test foo is flaky under RBE"),
        "{part}"
    );
    assert!(
        part.contains(&doomed.to_string()) && part.contains("Deleted") && part.contains("Old fact"),
        "a deleted memory shows its last summary: {part}"
    );
    assert!(
        part.contains(&format!("href=\"/projects/DF?tab=memory&amp;run={run}\"")),
        "{part}"
    );
    assert!(part.contains(">Open in Memory tab<"), "{part}");
    assert!(
        part.contains("id=\"run-memory-2\""),
        "the transcript link lands here"
    );
}

#[tokio::test]
async fn the_stored_block_opens_in_a_modal_with_its_counts_and_the_text_as_stored() {
    let env = Env::new().await;
    let task = new_task(&env.app.pool, &env.seed, "t").await;
    let peter = env.peter().await;
    env.memory(&peter, "Runner is <cold>", true).await;
    let run = RunId::from_uuid(insert_run(&env.app.pool, task.id, 1, "running").await);
    let stored = memories::ensure_run_memory_context(&env.app.pool, run)
        .await
        .unwrap();
    env.memory(&peter, "Added after the run started", false)
        .await;

    let response = env
        .app
        .get_htmx(&format!("/tasks/DF-1/runs/{run}/memory-block"), &env.cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("Memory block of DF-1 run 1"), "{html}");
    assert!(
        html.contains(
            "Stored when the run started: 1 pinned, 0 in index. Later changes are not in it."
        ),
        "{html}"
    );
    let escaped = stored.block.replace('<', "&lt;").replace('>', "&gt;");
    assert!(
        html.contains(&escaped),
        "the block verbatim as plain text: {html}"
    );
    assert!(!html.contains("Added after the run started"), "{html}");
    assert!(!html.contains("<cold>"), "the text is escaped: {html}");
}

#[tokio::test]
async fn a_run_without_a_record_and_without_changes_has_no_memory_section() {
    let env = Env::new().await;
    let task = new_task(&env.app.pool, &env.seed, "t").await;
    insert_run(&env.app.pool, task.id, 1, "succeeded").await;

    let html = text(env.app.get("/tasks/DF-1", &env.cookie).await).await;

    assert!(html.contains("id=\"run-card-"), "the run card is there");
    assert!(!html.contains("id=\"run-memory-"), "{html}");
}

#[tokio::test]
async fn a_run_with_an_empty_block_has_no_show_block_link() {
    let env = Env::new().await;
    let task = new_task(&env.app.pool, &env.seed, "t").await;
    let run = RunId::from_uuid(insert_run(&env.app.pool, task.id, 1, "running").await);
    memories::ensure_run_memory_context(&env.app.pool, run)
        .await
        .unwrap();

    let html = text(env.app.get("/tasks/DF-1", &env.cookie).await).await;

    let part = memory_part(&html);
    assert!(part.contains("No memories loaded"), "{part}");
    assert!(!part.contains("Show block"), "{part}");
}

#[tokio::test]
async fn the_chat_page_has_the_same_section_and_serves_the_block_under_its_own_path() {
    let env = Env::new().await;
    let chat = new_chat(&env.app.pool, &env.seed, "Plan the release").await;
    let peter = env.peter().await;
    env.memory(&peter, "A fact", false).await;
    let run = RunId::from_uuid(insert_run(&env.app.pool, chat.id, 1, "running").await);
    memories::ensure_run_memory_context(&env.app.pool, run)
        .await
        .unwrap();
    let key = chat.key.to_string();

    let page = text(env.app.get(&format!("/chats/{key}"), &env.cookie).await).await;
    let modal = env
        .app
        .get_htmx(
            &format!("/chats/{key}/runs/{run}/memory-block"),
            &env.cookie,
        )
        .await;

    let part = memory_part(&page);
    assert!(part.contains("0 pinned, 1 in index"), "{part}");
    assert!(
        part.contains(&format!("hx-get=\"/chats/{key}/runs/{run}/memory-block\"")),
        "{part}"
    );
    assert_eq!(modal.status(), StatusCode::OK);
    assert!(
        text(modal)
            .await
            .contains(&format!("Memory block of {key} run 1"))
    );
}

#[tokio::test]
async fn a_block_is_not_served_under_the_wrong_section_task_or_for_an_unknown_run() {
    let env = Env::new().await;
    let task = new_task(&env.app.pool, &env.seed, "t").await;
    let other = new_task(&env.app.pool, &env.seed, "other").await;
    let run = RunId::from_uuid(insert_run(&env.app.pool, task.id, 1, "running").await);
    memories::ensure_run_memory_context(&env.app.pool, run)
        .await
        .unwrap();

    let other_task = env
        .app
        .get_htmx(
            &format!("/tasks/{}/runs/{run}/memory-block", other.key),
            &env.cookie,
        )
        .await;
    let as_chat = env
        .app
        .get_htmx(&format!("/chats/DF-1/runs/{run}/memory-block"), &env.cookie)
        .await;
    let unknown = env
        .app
        .get_htmx(
            "/tasks/DF-1/runs/0197a8c0-0000-7000-8000-000000000001/memory-block",
            &env.cookie,
        )
        .await;
    let plain_browser = env
        .app
        .get(&format!("/tasks/DF-1/runs/{run}/memory-block"), &env.cookie)
        .await;

    assert_eq!(other_task.status(), StatusCode::NOT_FOUND);
    assert_eq!(as_chat.status(), StatusCode::NOT_FOUND);
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    assert_eq!(plain_browser.status(), StatusCode::SEE_OTHER);
}
