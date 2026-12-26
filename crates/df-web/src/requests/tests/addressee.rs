//! Who a question is addressed to (`request-inbox` spec: "Pending requests page", "Pending count
//! in the navigation", "Requests on the task timeline").

use std::collections::HashMap;

use axum::http::StatusCode;
use df_core::{Principal, QuestionAnswer, QuestionSpec, RequestId};
use df_db::requests::{Addressee, Decision, DecisionInput, decide, raise_question};
use df_db::{TaskRow, mark_task_done};

use super::{Fixture, fixture};
use crate::testkit::{form, new_subtask};

fn keep_the_old_api() -> QuestionSpec {
    QuestionSpec::parse(
        serde_json::from_value(serde_json::json!({
            "text": "Keep the old API?", "kind": "single_choice",
            "options": [{"id": "yes", "label": "Yes"}, {"id": "no", "label": "No"}],
        }))
        .unwrap(),
    )
    .unwrap()
}

impl Fixture {
    /// A subtask `DF-2` of the fixture's task `DF-1`.
    async fn subtask(&self) -> TaskRow {
        new_subtask(&self.app.pool, &self.seed, "Update docs", self.task).await
    }

    /// The same subtask with a pull request, so it stays open when the parent is marked done
    /// (design D3) and its question is only readdressed, not closed with it.
    async fn subtask_with_pr(&self) -> TaskRow {
        let subtask = self.subtask().await;
        sqlx::query("UPDATE tasks SET pr_number = 5, pr_url = 'https://forge/pr/5' WHERE id = $1")
            .bind(subtask.id.as_uuid())
            .execute(&self.app.pool)
            .await
            .unwrap();
        subtask
    }

    async fn ask_as(&self, subtask: &TaskRow, to: Addressee) -> RequestId {
        let agent = Principal::agent(df_core::PersonaId::new(), "Linus", None, subtask.id);
        let from = df_db::requests::Raise {
            task_id: subtask.id,
            run_id: None,
            actor: &agent,
            blocking: true,
        };
        raise_question(&self.app.pool, from, keep_the_old_api(), to)
            .await
            .unwrap()
            .0
            .id
    }

    /// The parent ends: it is `waiting`, then marked done.
    async fn end_the_parent(&self) {
        sqlx::query("UPDATE tasks SET status = 'waiting' WHERE id = $1")
            .bind(self.task.as_uuid())
            .execute(&self.app.pool)
            .await
            .unwrap();
        mark_task_done(
            &self.app.pool,
            self.task,
            &HashMap::new(),
            true,
            Principal::system("test"),
        )
        .await
        .unwrap();
    }
}

/// The card of `id` on `page`.
fn card(page: &str, id: RequestId) -> &str {
    let from = page
        .find(&format!("id=\"request-{id}\""))
        .unwrap_or_else(|| panic!("card {id} in {page}"));
    let card = &page[from..];
    &card[..card.find("</article>").unwrap()]
}

#[tokio::test]
async fn a_question_to_a_parent_is_neither_listed_in_the_inbox_nor_counted() {
    let f = fixture().await;
    let subtask = f.subtask().await;
    let to_parent = f.ask_as(&subtask, Addressee::Parent).await;
    f.ask("Which logging crate?", &[]).await;
    f.ask("Which test runner?", &[]).await;

    let page = f.page("/requests").await;
    let mut sse = f.events("/requests/events").await;
    let count = sse.next().await;

    assert!(!page.contains(&format!("request-{to_parent}")), "{page}");
    assert!(count.data.contains(">2<span"), "{}", count.data);
}

#[tokio::test]
async fn a_readdressed_question_is_listed_with_the_parent_that_ended() {
    let f = fixture().await;
    let subtask = f.subtask_with_pr().await;
    let id = f.ask_as(&subtask, Addressee::Parent).await;
    let mut sse = f.events("/requests/events?list=1").await;
    let before = sse.next().await;
    assert!(!before.data.contains(&format!("request-{id}")));

    f.end_the_parent().await;

    let page = f.page("/requests").await;
    let card = card(&page, id);
    assert!(card.contains("Asked humans, parent"), "{card}");
    assert!(
        card.contains("href=\"/tasks/DF-1\"") && card.contains("ended"),
        "{card}"
    );
    let update = sse.next_within(super::LIVE).await;
    assert!(
        update.data.contains(&format!("request-{id}")),
        "{}",
        update.data
    );
}

#[tokio::test]
async fn the_task_page_names_the_parent_a_question_is_addressed_to_and_offers_the_answer() {
    let f = fixture().await;
    let subtask = f.subtask().await;
    let id = f.ask_as(&subtask, Addressee::Parent).await;

    let page = f.page("/tasks/DF-2").await;

    let card = card(&page, id);
    assert!(
        card.contains("Asked <a href=\"/tasks/DF-1\"") && card.contains("DF-1</a> (linus)"),
        "{card}"
    );
    assert!(
        card.contains("hx-post=\"/requests/") && card.contains(">Answer<"),
        "{card}"
    );
}

#[tokio::test]
async fn a_question_to_humans_says_asked_humans() {
    let f = fixture().await;
    let id = f.ask("Which?", &[]).await;

    let page = f.page("/tasks/DF-1").await;

    let card = card(&page, id);
    assert!(card.contains("Asked humans · <time"), "{card}");
}

#[tokio::test]
async fn a_readdressed_question_on_the_task_page_names_the_parent_that_ended() {
    let f = fixture().await;
    let subtask = f.subtask_with_pr().await;
    let id = f.ask_as(&subtask, Addressee::Parent).await;
    f.end_the_parent().await;

    let page = f.page("/tasks/DF-2").await;

    let card = card(&page, id);
    assert!(card.contains("Asked humans, parent"), "{card}");
    assert!(card.contains("DF-1</a> ended · <time"), "{card}");
}

#[tokio::test]
async fn a_question_the_parents_agent_answered_names_it_as_the_decider() {
    let f = fixture().await;
    let subtask = f.subtask().await;
    let id = f.ask_as(&subtask, Addressee::Parent).await;
    let parent_agent = Principal::agent(df_core::PersonaId::new(), "Linus", None, f.task);
    decide(DecisionInput {
        pool: &f.app.pool,
        types: &crate::testkit::TestApp::approval_types(),
        request_id: id,
        decider: &parent_agent,
        roles: &[],
        decision: Decision::Answer(QuestionAnswer::Choice {
            selected: vec!["yes".into()],
            other: None,
        }),
        addressee: Some(f.task),
    })
    .await
    .unwrap();

    let page = f.page("/tasks/DF-2").await;

    let card = card(&page, id);
    assert!(
        card.contains("Answered by <a href=\"/tasks/DF-1\"") && card.contains("DF-1</a> (linus)"),
        "{card}"
    );
}

#[tokio::test]
async fn a_board_member_answers_a_question_addressed_to_the_parent() {
    let f = fixture().await;
    let subtask = f.subtask().await;
    let id = f.ask_as(&subtask, Addressee::Parent).await;

    let (status, body) = f
        .post(
            &format!("/requests/{id}/answer"),
            &form(&[("selected", "no")]),
        )
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("Answered by Peter"), "{body}");
}
