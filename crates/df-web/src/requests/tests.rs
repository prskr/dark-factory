use std::time::Duration;

use axum::http::StatusCode;
use df_core::{Principal, QuestionSpec, RequestId, TaskId};
use df_db::requests::{Addressee, Raised, raise_approval, raise_question};
use serde_json::json;

use crate::testkit::{
    SseReader, TestApp, add_event, cursor_of, form, insert_run, new_task, seed, text,
};

mod addressee;
mod create_issue;
mod deny_always;
mod question;

const LIVE: Duration = Duration::from_secs(1);
const _: () = assert!(LIVE.as_millis() * 2 <= super::POLL.as_millis());

struct Fixture {
    app: TestApp,
    cookie: String,
    task: TaskId,
    seed: crate::testkit::Seed,
}

async fn fixture() -> Fixture {
    fixture_with_app(TestApp::new().await).await
}

async fn fixture_with_app(app: TestApp) -> Fixture {
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let task = new_task(&app.pool, &seed, "Fix backups").await.id;
    Fixture {
        app,
        cookie,
        task,
        seed,
    }
}

impl Fixture {
    fn agent(&self) -> Principal {
        Principal::agent(df_core::PersonaId::new(), "Linus", None, self.task)
    }

    fn from<'a>(&self, actor: &'a Principal) -> df_db::requests::Raise<'a> {
        df_db::requests::Raise {
            task_id: self.task,
            run_id: None,
            actor,
            blocking: false,
        }
    }

    /// A text question, or a single choice with the options `o1`, `o2`... when `options` is given.
    async fn ask(&self, question: &str, options: &[&str]) -> RequestId {
        let agent = self.agent();
        let spec = if options.is_empty() {
            QuestionSpec::text_question(question)
        } else {
            QuestionSpec {
                kind: df_core::QuestionKind::SingleChoice,
                allow_other: true,
                options: options
                    .iter()
                    .enumerate()
                    .map(|(i, label)| df_core::QuestionOption {
                        id: format!("o{}", i + 1),
                        label: (*label).to_string(),
                        description: None,
                    })
                    .collect(),
                ..QuestionSpec::text_question(question)
            }
        };
        raise_question(&self.app.pool, self.from(&agent), spec, Addressee::Human)
            .await
            .unwrap()
            .0
            .id
    }

    async fn approval(&self, reason: &str) -> RequestId {
        let agent = self.agent();
        let raised = raise_approval(
            &self.app.pool,
            &TestApp::approval_types(),
            self.from(&agent),
            "fake-approval",
            json!({"what": reason}),
            reason,
        )
        .await
        .unwrap();
        let Raised::Request { request, .. } = raised else {
            panic!("not stored")
        };
        request.id
    }

    async fn page(&self, uri: &str) -> String {
        text(self.app.get(uri, &self.cookie).await).await
    }

    async fn post(&self, uri: &str, body: &str) -> (StatusCode, String) {
        let response = self.app.post(uri, body, &self.cookie).await;
        (response.status(), text(response).await)
    }

    async fn events(&self, uri: &str) -> SseReader {
        SseReader::new(self.app.get(uri, &self.cookie).await)
    }
}

#[tokio::test]
async fn inbox_lists_pending_requests_with_their_task() {
    let f = fixture().await;
    f.ask("Use Postgres 16 or 17?", &["16", "17"]).await;
    let page = f.page("/requests").await;
    assert!(
        page.contains("Use Postgres 16 or 17?")
            && page.contains("DF-1")
            && page.contains("Fix backups"),
        "{page}"
    );
    assert!(page.contains("hx-post=\"/requests/"), "{page}");
}

#[tokio::test]
async fn the_time_closes_the_card_below_the_actions() {
    let f = fixture().await;
    f.ask("Use Postgres 16 or 17?", &["16", "17"]).await;
    let page = f.page("/requests").await;
    let actions = page.find("hx-post=\"/requests/").expect("answer actions");
    let time = page.find("<time").expect("raised time");
    let card_end = page[time..].find("</article>").expect("card end") + time;
    assert!(actions < time, "{page}");
    // The time ends the meta line, which ends the card.
    assert!(
        page[time..card_end]
            .trim_end()
            .trim_end_matches("</p>")
            .ends_with("</time>"),
        "{page}"
    );
}

#[tokio::test]
async fn empty_inbox_says_nothing_waits() {
    let f = fixture().await;
    assert!(f.page("/requests").await.contains("Nothing waits for you"));
}

#[tokio::test]
async fn agent_text_is_shown_as_text() {
    let f = fixture().await;
    f.approval("<script>alert(1)</script>").await;
    f.ask("<img src=x onerror=alert(1)>", &[]).await;
    let page = f.page("/requests").await;
    assert!(
        !page.contains("<script>alert") && !page.contains("<img src=x"),
        "{page}"
    );
    assert!(
        page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{page}"
    );
}

#[tokio::test]
async fn a_new_request_appears_in_the_open_inbox_without_reload() {
    let f = fixture().await;
    let mut sse = f.events("/requests/events?list=1").await;
    let first = sse.next().await;
    assert!(
        first.data.contains("Nothing waits for you"),
        "{}",
        first.data
    );
    f.ask("Should I also update the docs?", &[]).await;
    let update = sse.next_within(LIVE).await;
    assert!(
        update.data.contains("Should I also update the docs?"),
        "{}",
        update.data
    );
}

#[tokio::test]
async fn the_navigation_count_follows_the_decisions() {
    let f = fixture().await;
    let first = f.ask("one?", &[]).await;
    f.ask("two?", &[]).await;
    f.ask("three?", &[]).await;
    let mut sse = f.events("/requests/events").await;
    let initial = sse.next().await;
    assert!(initial.data.contains(">3<span"), "{}", initial.data);
    assert!(
        initial.data.contains("request-count-rail") && initial.data.contains("request-count-bar")
    );
    let (status, _) = f
        .post(
            &format!("/requests/{first}/answer"),
            &form(&[("text", "yes")]),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let update = sse.next_within(LIVE).await;
    assert!(update.data.contains(">2<span"), "{}", update.data);
}

#[tokio::test]
async fn a_radio_and_answer_answer_a_single_choice_without_another_step() {
    let f = fixture().await;
    let id = f.ask("Postgres?", &["16", "17"]).await;
    let page = f.page("/requests").await;
    // No one-tap button: a radio is picked and "Answer" sends it.
    assert!(!page.contains("hx-vals"), "{page}");
    let (status, card) = f
        .post(
            &format!("/requests/{id}/answer"),
            &form(&[("selected", "o2")]),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(card.contains("Answered by Peter"), "{card}");
    assert!(
        !card.contains("<form") && !card.contains(">Answer<"),
        "no actions after the decision: {card}"
    );
}

#[tokio::test]
async fn request_card_inline_code_uses_panel_background() {
    let f = fixture().await;
    f.ask("Use `cargo`?", &[]).await;
    f.approval("runs `cargo`").await;
    let page = f.page("/requests").await;
    assert_eq!(page.matches("md-body md-request").count(), 2, "{page}");
}

#[tokio::test]
async fn card_inputs_use_the_shared_input_class() {
    let f = fixture().await;
    f.ask("Postgres?", &["16", "17"]).await;
    f.approval("needs it").await;
    let page = f.page("/requests").await;
    for name in ["name=\"other\"", "name=\"comment\""] {
        let tag = crate::testkit::tag_around(&page, name);
        assert!(tag.contains(crate::components::forms::INPUT_CLASS), "{tag}");
    }
}

#[tokio::test]
async fn questions_and_approvals_share_the_neutral_frame_in_every_state() {
    let f = fixture().await;
    let question = f.ask("Use Postgres 16 or 17?", &["16", "17"]).await;
    let approval = f.approval("Allow the backup connection").await;
    let denial = f.approval("Allow the restore connection").await;
    let pending = f.page("/tasks/DF-1").await;
    assert!(pending.contains("value=\"o2\""), "{pending}");
    assert!(
        pending.contains("value=\"task\" checked") && pending.contains("value=\"project\""),
        "{pending}"
    );

    let (status, answered) = f
        .post(
            &format!("/requests/{question}/answer"),
            &form(&[("selected", "o2")]),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(answered.contains("Answered by Peter"), "{answered}");
    assert!(answered.contains("bg-status-completed-bg"), "{answered}");

    let (status, approved) = f
        .post(
            &format!("/requests/{approval}/approve"),
            &form(&[("scope", "task")]),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        approved.contains("Approved by Peter for scope task"),
        "{approved}"
    );
    assert!(approved.contains("bg-status-completed-bg"), "{approved}");

    let (status, denied) = f
        .post(
            &format!("/requests/{denial}/deny"),
            &form(&[("comment", "Not required")]),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(denied.contains("Denied by Peter: Not required"), "{denied}");
    assert!(denied.contains("bg-status-failed-bg"), "{denied}");

    for card in [&answered, &approved, &denied] {
        assert!(
            !card.contains("<form") && !card.contains("<button") && !card.contains("<input"),
            "{card}"
        );
    }
    for (id, state, card) in [
        (question, "pending", &pending),
        (approval, "pending", &pending),
        (question, "answered", &answered),
        (approval, "approved", &approved),
        (denial, "denied", &denied),
    ] {
        let tag = crate::testkit::tag_around(card, &format!("id=\"request-{id}\""));
        assert!(tag.contains(&format!("data-state=\"{state}\"")), "{tag}");
        assert!(
            tag.contains(
                "class=\"min-w-0 space-y-3 rounded-xl border border-border-strong bg-sunk p-4\""
            ),
            "{state}: {tag}"
        );
    }
}

#[tokio::test]
async fn approving_offers_the_scopes_narrowest_first_and_rejects_others() {
    let f = fixture().await;
    let id = f.approval("needs it").await;
    let page = f.page("/requests").await;
    let task = page
        .find("value=\"task\" checked")
        .expect("narrowest preselected");
    assert!(task < page.find("value=\"project\"").unwrap(), "{page}");
    assert!(!page.contains("value=\"instance\""));

    let (status, card) = f
        .post(
            &format!("/requests/{id}/approve"),
            &form(&[("scope", "instance")]),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        card.contains("does not offer scope") && card.contains("Approve"),
        "{card}"
    );

    let (status, card) = f
        .post(
            &format!("/requests/{id}/approve"),
            &form(&[("scope", "project")]),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        card.contains("Approved by Peter for scope project"),
        "{card}"
    );

    let (status, card) = f.post(&format!("/requests/{id}/deny"), &form(&[])).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(card.contains("already decided"), "{card}");
}

#[tokio::test]
async fn denying_keeps_the_comment() {
    let f = fixture().await;
    let id = f.approval("needs it").await;
    let (status, card) = f
        .post(
            &format!("/requests/{id}/deny"),
            &form(&[("comment", "not now")]),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(card.contains("Denied by Peter: not now"), "{card}");
}

/// htmx 4 does not inherit `hx-target`/`hx-swap` from the form, so each button names its own.
#[tokio::test]
async fn each_approval_button_replaces_its_card() {
    let f = fixture().await;
    let id = f.approval("needs it").await;
    let page = f.page("/requests").await;
    for action in ["approve", "deny"] {
        assert!(
            page.contains(&format!(
                "hx-post=\"/requests/{id}/{action}\" hx-target=\"#request-{id}\" hx-swap=\"outerHTML\""
            )),
            "{action}: {page}"
        );
    }
}

#[tokio::test]
async fn unknown_request_is_not_found() {
    let f = fixture().await;
    let (status, _) = f
        .post(
            &format!("/requests/{}/answer", RequestId::new()),
            &form(&[("answer", "x")]),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn answered_question_hides_its_decision_message_unless_hidden_blocks_are_shown() {
    for show_hidden in [false, true] {
        let app = if show_hidden {
            TestApp::with_hidden_blocks().await
        } else {
            TestApp::new().await
        };
        let f = fixture_with_app(app).await;
        let run = insert_run(&f.app.pool, f.task, 1, "running").await;
        let id = f.ask("Postgres?", &["16"]).await;
        let (status, _) = f
            .post(
                &format!("/requests/{id}/answer"),
                &form(&[("selected", "o1")]),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let messages = df_db::tasks::list_undelivered_messages(&f.app.pool, f.task)
            .await
            .unwrap();
        let message = messages
            .iter()
            .find(|message| message.author == Principal::system("request.decided"))
            .expect("decision queued for the agent");
        let event = add_event(
            &f.app.pool,
            f.task,
            run,
            1,
            "t1",
            json!({"userMessage": {
                "promptId": message.id.to_string(),
                "author": {"system": {"reason": "request.decided"}},
                "content": message.content,
            }}),
        )
        .await;
        sqlx::query(
            "UPDATE task_messages SET forwarded_at = now(), delivered_at = now(), delivered_run_id = $2 WHERE id = $1",
        )
        .bind(message.id.as_uuid())
        .bind(run)
        .execute(&f.app.pool)
        .await
        .unwrap();
        let page = f.page("/tasks/DF-1").await;
        assert_eq!(
            page.matches(&format!("id=\"request-{id}\"")).count(),
            1,
            "{page}"
        );
        assert!(
            page.contains("Postgres?") && page.contains("Answered by Peter"),
            "{page}"
        );
        assert_eq!(page.contains(&format!("id=\"item-{event}\"")), show_hidden);
        assert_eq!(page.contains("Instruction for the agent"), show_hidden);
        assert_eq!(page.contains("Request decision"), show_hidden);
        assert_eq!(
            page.matches("was answered by Peter. Structured answer:")
                .count(),
            usize::from(show_hidden),
            "{page}"
        );
        assert!(!page.contains("request.decided"), "{page}");
    }
}

#[tokio::test]
async fn a_new_card_is_appended_after_the_events_streamed_before_it() {
    let f = fixture().await;
    let run = insert_run(&f.app.pool, f.task, 1, "running").await;
    let page = f.page("/tasks/DF-1").await;
    let mut sse = f.events(&task_stream_url(&page)).await;
    let _regions = sse.next().await;
    let event = add_event(
        &f.app.pool,
        f.task,
        run,
        1,
        "t1",
        json!({"userMessage": {"promptId": "p", "content": [{"text": {"text": "go"}}]}}),
    )
    .await;
    let item = sse.next_within(LIVE).await;
    assert!(
        item.data.contains(&format!("item-{event}")),
        "{}",
        item.data
    );
    let id = f.ask("Postgres?", &["16"]).await;
    let mut card = sse.next_within(LIVE).await;
    while !card.data.contains(&format!("request-{id}")) {
        card = sse.next_within(LIVE).await;
    }
    // An upsert with no anchor: the card goes to the end of the transcript.
    let template = card
        .data
        .find("<template data-request-card")
        .expect("upsert template");
    let markup = card
        .data
        .find(&format!("id=\"request-{id}\""))
        .expect("card markup");
    assert!(template < markup, "{}", card.data);
    assert!(
        card.data.contains("data-into=\"#transcript\"") && !card.data.contains("data-before"),
        "{}",
        card.data
    );
    assert!(!card.data.contains("hx-swap=\"delete\""), "{}", card.data);
    f.post(
        &format!("/requests/{id}/answer"),
        &form(&[("selected", "o1")]),
    )
    .await;
    let mut changed = sse.next_within(LIVE).await;
    while !changed.data.contains("Answered by") {
        changed = sse.next_within(LIVE).await;
    }
    // Sent once, a card changes in place: it does not jump to the end.
    // (an upsert: the card with its id is replaced where it is, and no anchor is given).
    assert!(
        changed.data.contains("<template data-request-card")
            && changed.data.contains(&format!("id=\"request-{id}\""))
            && !changed.data.contains("data-before"),
        "{}",
        changed.data
    );
    assert!(
        !changed.data.contains("hx-swap=\"delete\""),
        "{}",
        changed.data
    );
}

/// A transcript longer than one batch with a question raised between two events. Returns the
/// question, the first event after it and the last event.
async fn long_transcript_with_a_card(f: &Fixture) -> (RequestId, i64, i64) {
    let run = insert_run(&f.app.pool, f.task, 1, "running").await;
    let card_seq = crate::sse::BATCH + 10;
    let (mut id, mut first_after_card, mut last) = (None, 0, 0);
    for seq in 1..=crate::sse::BATCH + 20 {
        if seq == card_seq {
            id = Some(f.ask("Early question?", &[]).await);
        }
        last = add_event(
            &f.app.pool,
            f.task,
            run,
            seq,
            "t1",
            json!({"userMessage": {"promptId": format!("p{seq}"), "content": [{"text": {"text": "go"}}]}}),
        )
        .await;
        if seq == card_seq {
            first_after_card = last;
        }
    }
    (id.unwrap(), first_after_card, last)
}

/// Reads frames until the card arrives and asserts it goes before `next_event`.
async fn assert_card_placed_before(sse: &mut SseReader, id: RequestId, next_event: i64) {
    let mut frame = sse.next().await;
    while !frame.data.contains(&format!("request-{id}")) {
        frame = sse.next().await;
    }
    assert!(
        frame
            .data
            .contains(&format!("data-before=\"item-{next_event}\"")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_card_is_placed_by_time_in_a_transcript_longer_than_one_batch() {
    let f = fixture().await;
    let (id, first_after_card, last) = long_transcript_with_a_card(&f).await;
    let cursor = cursor_of(&f.app.pool, last).await;
    let mut sse = f
        .events(&format!("/tasks/DF-1/events?after={cursor}"))
        .await;
    assert_card_placed_before(&mut sse, id, first_after_card).await;
}

#[tokio::test]
async fn a_first_connect_places_a_card_in_a_transcript_longer_than_one_batch() {
    let f = fixture().await;
    let (id, first_after_card, _) = long_transcript_with_a_card(&f).await;
    let mut sse = f.events("/tasks/DF-1/events?after=r0").await;
    assert_card_placed_before(&mut sse, id, first_after_card).await;
}

#[tokio::test]
async fn a_card_is_placed_by_time_among_the_items_when_the_stream_starts() {
    let f = fixture().await;
    let run = insert_run(&f.app.pool, f.task, 1, "running").await;
    let say = |seq: i64| {
        add_event(
            &f.app.pool,
            f.task,
            run,
            seq,
            "t1",
            json!({"userMessage": {"promptId": format!("p{seq}"), "content": [{"text": {"text": "go"}}]}}),
        )
    };
    let before = say(1).await;
    let id = f.ask("Postgres?", &[]).await;
    let after = say(2).await;
    // A connection that resumes after both events (a reconnect, or a page rendered right after
    // the raise) puts the card back between them.
    let cursor = cursor_of(&f.app.pool, after).await;
    let mut sse = f
        .events(&format!("/tasks/DF-1/events?after={cursor}"))
        .await;
    let mut frame = sse.next().await;
    while !frame.data.contains(&format!("request-{id}")) {
        frame = sse.next().await;
    }
    assert!(
        frame
            .data
            .contains(&format!("data-before=\"item-{after}\"")),
        "{}",
        frame.data
    );
    assert!(
        !frame.data.contains(&format!("item-{before}")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_card_raised_inside_a_tool_call_streak_is_placed_after_its_group() {
    let f = fixture().await;
    let run = insert_run(&f.app.pool, f.task, 1, "running").await;
    let call = |seq: i64| {
        add_event(
            &f.app.pool,
            f.task,
            run,
            seq,
            "t1",
            json!({"toolCall": {"toolCallId": format!("c{seq}"), "title": "Run"}}),
        )
    };
    call(1).await;
    let id = f.ask("Postgres?", &[]).await;
    call(2).await;
    let after = add_event(
        &f.app.pool,
        f.task,
        run,
        3,
        "t1",
        json!({"userMessage": {"promptId": "p3", "content": [{"text": {"text": "go"}}]}}),
    )
    .await;

    let cursor = cursor_of(&f.app.pool, after).await;
    let mut sse = f
        .events(&format!("/tasks/DF-1/events?after={cursor}"))
        .await;
    let mut frame = sse.next().await;
    while !frame.data.contains(&format!("request-{id}")) {
        frame = sse.next().await;
    }

    // Not before the second call, which is a member of the group above: before the message.
    assert!(
        frame
            .data
            .contains(&format!("data-before=\"item-{after}\"")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_reconnect_shows_a_card_raised_and_decided_meanwhile_exactly_once() {
    let f = fixture().await;
    let page = f.page("/tasks/DF-1").await;
    let url = task_stream_url(&page);
    let mut sse = f.events(&url).await;
    let _regions = sse.next().await;
    let id = f.ask("Postgres?", &["16"]).await;
    let first = sse.next_within(LIVE).await;
    assert!(first.data.contains("data-question="), "{}", first.data);
    drop(sse);
    f.post(
        &format!("/requests/{id}/answer"),
        &form(&[("selected", "o1")]),
    )
    .await;
    let mut sse = f.events(&url).await;
    let frame = sse.next().await;
    assert_eq!(
        frame.data.matches(&format!("id=\"request-{id}\"")).count(),
        1,
        "{}",
        frame.data
    );
    assert!(frame.data.contains("Answered by"), "{}", frame.data);
    assert!(!frame.data.contains("data-question="), "{}", frame.data);
    // An upsert, not delete plus insert: a draft in the card's form survives the reconnect.
    assert!(
        frame.data.contains("<template data-request-card")
            && !frame.data.contains("hx-swap=\"delete\""),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn a_card_decided_after_the_page_was_rendered_is_sent_when_the_stream_starts() {
    let f = fixture().await;
    let id = f.ask("Postgres?", &["16"]).await;
    // The page shows the pending card.
    let page = f.page("/tasks/DF-1").await;
    let url = task_stream_url(&page);
    assert!(page.contains("data-question="));
    f.post(
        &format!("/requests/{id}/answer"),
        &form(&[("selected", "o1")]),
    )
    .await;
    let mut sse = f.events(&url).await;
    let frame = sse.next().await;
    assert!(
        frame.data.contains(&format!("request-{id}")) && frame.data.contains("Answered by"),
        "{}",
        frame.data
    );
    assert!(!frame.data.contains("data-question="), "{}", frame.data);
}

#[tokio::test]
async fn a_card_raised_after_the_page_was_rendered_appears_when_the_stream_starts() {
    let f = fixture().await;
    let page = f.page("/tasks/DF-1").await;
    let url = task_stream_url(&page);
    let id = f.ask("Raised in between?", &[]).await;
    let mut sse = f.events(&url).await;
    let frame = sse.next().await;
    assert!(
        frame.data.contains("hx-swap=\"beforeend\"")
            && frame.data.contains(&format!("request-{id}")),
        "{}",
        frame.data
    );
}

#[tokio::test]
async fn images_in_agent_text_are_not_rendered() {
    let f = fixture().await;
    f.ask(
        "See ![x](https://evil.test/p.png) and [a link](https://evil.test/)",
        &[],
    )
    .await;
    let page = f.page("/requests").await;
    assert!(!page.contains("<img"), "{page}");
    assert!(
        page.contains("rel=\"noopener noreferrer nofollow\""),
        "{page}"
    );
}

#[test]
fn cards_merge_into_the_transcript_by_time() {
    let at = |m: u32| -> jiff::Timestamp { format!("2026-01-01T10:{m:02}:00Z").parse().unwrap() };
    let item = |id: &str, m| crate::transcript::Item::test_agent(id, at(m));
    let items = [item("a", 0), item("b", 10)];
    let cards = [
        (at(5), maud::html! { div id="card" {} }),
        (at(30), maud::html! { div id="late" {} }),
    ];
    let html = crate::transcript::render_transcript(&items, &cards, "/tasks/DF-1").into_string();
    let pos = |id: &str| html.find(&format!("id=\"{id}\"")).unwrap();
    assert!(
        pos("a") < pos("card") && pos("card") < pos("b") && pos("b") < pos("late"),
        "{html}"
    );
}

/// The task stream URL of a rendered task page.
fn task_stream_url(page: &str) -> String {
    page.split("hx-sse:connect=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .find(|url| url.contains("/events?after="))
        .expect("task stream url")
        .replace("&amp;", "&")
}

/// A pending `push-check-exception` request of DF-17 with the findings of the design board.
fn push_check_card(findings: serde_json::Value) -> super::CardData {
    use df_db::requests::{RequestKind, RequestRow, RequestState};
    let row = RequestRow {
        id: RequestId::new(),
        task_id: TaskId::new(),
        run_id: None,
        kind: RequestKind::Approval,
        approval_type: Some(df_db::push_checks::PUSH_CHECK_EXCEPTION.into()),
        payload: json!({ "findings": findings }),
        reason: "Approving lets exactly these findings pass for this task.".into(),
        blocking: false,
        state: RequestState::Pending,
        decision: None,
        decided_by: None,
        decided_at: None,
        close_reason: None,
        created_at: jiff::Timestamp::now(),
        held_until: None,
        addressee_task_id: None,
        readdressed_at: None,
        addressee: None,
        decider_task: None,
    };
    super::CardData::new(
        &df_db::requests::ApprovalTypes::builtin(),
        row,
        df_db::requests::TaskRef {
            key: "DF-17".into(),
            title: "Add a CI workflow for the release build".into(),
        },
    )
}

#[test]
fn a_push_check_exception_card_lists_one_row_per_check_result_and_approves_for_the_task() {
    let card = super::request_card(
        &push_check_card(json!([
            {"check": "protected-path", "path": ".forgejo/workflows/ci.yml",
             "fingerprint": "path:.forgejo/workflows/ci.yml"},
            {"check": "secret-scan", "path": "config/dev.env", "line": 3,
             "rule": "aws-access-key", "preview": "AKIA********",
             "fingerprint": "secret:aws-access-key:ab12:3"},
        ])),
        None,
    )
    .into_string();

    assert!(card.contains(">Push needs approval: 2 findings<"), "{card}");
    assert!(
        card.contains("Approving lets exactly these findings pass for this task."),
        "{card}"
    );
    let rows: Vec<&str> = card.split("<li").skip(1).collect();
    let [path, secret] = rows[..] else {
        panic!("not two rows: {card}");
    };
    assert!(
        path.contains(">Protected path<") && path.contains(">.forgejo/workflows/ci.yml<"),
        "{path}"
    );
    for text in [
        ">Secret scan<",
        ">config/dev.env:3<",
        ">aws-access-key<",
        ">AKIA********<",
    ] {
        assert!(secret.contains(text), "{text}: {secret}");
    }
    let comment = card.find("Comment (optional)").unwrap();
    assert!(card.find("AKIA********").unwrap() < comment, "{card}");
    assert!(!card.contains("type=\"radio\""), "{card}");
    assert!(
        crate::testkit::tag_around(&card, "name=\"scope\"").contains("type=\"hidden\""),
        "{card}"
    );
    assert!(card.contains(">Approve for this task<"), "{card}");
}

#[test]
fn findings_on_a_card_are_shown_as_text() {
    let card = super::request_card(
        &push_check_card(json!([
            {"check": "protected-path", "path": "<script>alert(1)</script>",
             "fingerprint": "path:x"},
        ])),
        None,
    )
    .into_string();

    assert!(!card.contains("<script>alert"), "{card}");
    assert!(
        card.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{card}"
    );
}

#[test]
fn markdown_in_a_card_sits_in_md_body_so_diagrams_and_code_get_their_styles() {
    let mut card = push_check_card(json!([]));
    card.row.reason = "```mermaid\nflowchart LR; A-->B\n```".into();
    let html = super::request_card(&card, None).into_string();
    let body = &html[html.find("md-body").expect("md-body")..];
    assert!(body.contains(r#"x-data="mermaidDiagram""#), "{html}");
}

fn card_ids(updates: &[maud::Markup]) -> Vec<String> {
    updates
        .iter()
        .filter_map(|u| u.0.split(r#"<article id=""#).nth(1)?.split('"').next())
        .map(str::to_owned)
        .collect()
}

#[test]
fn new_cards_are_sent_last_first_so_each_anchor_is_on_the_page() {
    let [a, b, c] = [(); 3].map(|()| push_check_card(json!([])));
    let mut sent = std::collections::BTreeMap::new();
    super::list_updates(&mut sent, std::slice::from_ref(&c), true);

    let updates = super::list_updates(&mut sent, &[a.clone(), b.clone(), c], false);

    let ids = card_ids(&updates);
    assert_eq!(
        ids,
        [super::card_id(b.row.id), super::card_id(a.row.id)],
        "{updates:?}"
    );
}

#[test]
fn the_last_card_leaving_sends_a_delete_so_a_card_decided_on_the_page_keeps_its_answer() {
    let card = push_check_card(json!([]));
    let mut sent = std::collections::BTreeMap::new();
    super::list_updates(&mut sent, std::slice::from_ref(&card), true);

    let updates = super::list_updates(&mut sent, &[], false);

    let html = updates.iter().map(|u| u.0.as_str()).collect::<String>();
    let delete = format!(r#"data-request-delete="{}""#, super::card_id(card.row.id));
    assert!(html.contains(&delete), "{html}");
    assert!(
        !html.contains("outerMorph"),
        "the list is not replaced: {html}"
    );
    assert!(
        html.contains(r##"hx-target="#request-list" hx-swap="beforeend""##)
            && html.contains("data-empty-state"),
        "the empty state goes beside the kept card: {html}"
    );
    assert!(sent.is_empty());
    assert!(super::list_updates(&mut sent, &[], false).is_empty());
}

#[test]
fn the_first_send_names_the_pending_cards_so_stale_ones_leave() {
    let card = push_check_card(json!([]));
    let mut sent = std::collections::BTreeMap::new();

    let updates = super::list_updates(&mut sent, std::slice::from_ref(&card), true);
    let again = super::list_updates(&mut sent, std::slice::from_ref(&card), false);

    let keep = format!(r#"data-request-keep="{}""#, super::card_id(card.row.id));
    assert!(updates[0].0.contains(&keep), "{updates:?}");
    assert!(again.is_empty(), "{again:?}");
}

/// A pending `network-access` request of DF-7 held until `held_until`.
fn network_card(held_until: Option<jiff::Timestamp>) -> super::CardData {
    let mut card = push_check_card(json!([]));
    card.row.approval_type = Some(df_db::network_access::NETWORK_ACCESS.into());
    card.row.payload = json!({ "host": "pypi.org", "port": 443 });
    card.row.reason = "Blocked 3 times in this run. Raised by the egress gateway.".into();
    card.row.held_until = held_until;
    card
}

fn in_seconds(seconds: i64) -> jiff::Timestamp {
    jiff::Timestamp::now() + jiff::SignedDuration::from_secs(seconds)
}

#[test]
fn a_held_network_access_card_shows_the_waiting_hint_between_reason_and_form() {
    let until = in_seconds(47);
    let html = super::request_card(&network_card(Some(until)), None).into_string();

    assert!(html.contains("The agent is waiting"), "{html}");
    let tag = crate::testkit::tag_around(&html, "heldCountdown(");
    assert!(
        tag.contains(&until.to_string()),
        "the deadline goes into the component: {tag}"
    );
    assert!(html.contains("tabular-nums"), "{html}");
    assert!(html.contains("x-text="), "{html}");
    let (reason, hint, form) = (
        html.find("Blocked 3 times").unwrap(),
        html.find("The agent is waiting").unwrap(),
        html.find("Comment (optional)").unwrap(),
    );
    assert!(reason < hint && hint < form, "{html}");
}

#[test]
fn a_pending_approval_form_names_its_request_so_live_updates_keep_its_draft() {
    let card = network_card(Some(in_seconds(47)));
    let html = super::request_card(&card, None).into_string();
    let tag = crate::testkit::tag_around(&html, "data-approval=");
    assert!(tag.starts_with("<form"), "{tag}");
    assert!(
        tag.contains(&format!("data-approval=\"{}\"", card.row.id)),
        "{tag}"
    );
}

#[test]
fn the_waiting_hint_is_only_for_pending_network_access_cards_with_a_future_deadline() {
    let hint = |card: &super::CardData| {
        super::request_card(card, None)
            .into_string()
            .contains("The agent is waiting")
    };
    assert!(!hint(&network_card(None)), "no deadline");
    assert!(
        !hint(&network_card(Some(in_seconds(-1)))),
        "deadline passed"
    );

    let mut other_type = network_card(Some(in_seconds(47)));
    other_type.row.approval_type = Some(df_db::push_checks::PUSH_CHECK_EXCEPTION.into());
    assert!(!hint(&other_type), "another approval type");

    let mut decided = network_card(Some(in_seconds(47)));
    decided.row.state = df_db::requests::RequestState::Denied;
    assert!(!hint(&decided), "decided");
}

#[test]
fn a_new_deadline_sends_the_card_again_and_an_unchanged_one_sends_nothing() {
    let first = network_card(Some(in_seconds(47)));
    let mut sent = std::collections::BTreeMap::new();
    super::list_updates(&mut sent, std::slice::from_ref(&first), true);
    assert!(super::list_updates(&mut sent, std::slice::from_ref(&first), false).is_empty());

    let mut retried = first.clone();
    let until = in_seconds(125);
    retried.row.held_until = Some(until);
    let updates = super::list_updates(&mut sent, std::slice::from_ref(&retried), false);

    let html = updates.iter().map(|u| u.0.as_str()).collect::<String>();
    assert!(html.contains(&until.to_string()), "{html}");
}

#[test]
#[expect(
    deprecated,
    reason = "legacy: compares script text, to be replaced by a browser test"
)]
fn the_countdown_component_counts_down_to_the_deadline_and_hides_the_hint() {
    let js = crate::assets::script_source("heldCountdown.ts");
    assert!(js.contains("Alpine.data('heldCountdown'"), "{js}");
    assert!(js.contains("setInterval"), "ticks");
    assert!(js.contains("clearInterval"), "stops");
    assert!(js.contains("padStart(2, '0')"), "m:ss");
    assert!(
        js.contains("meta[name=\"server-time\"]"),
        "counts on the server clock, not the browser's"
    );
    assert!(crate::layout::COMPONENT_SCRIPTS.contains(&"heldCountdown.js"));
}
