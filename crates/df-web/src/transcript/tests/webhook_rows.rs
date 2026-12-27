//! Review and other webhook rows.

use super::*;

fn webhook(id: i64, body: Value) -> StoredEvent {
    forge(id, json!({"webhookReceived": body}))
}

fn webhook_html(body: Value) -> String {
    forge_row(&webhook(1, body))
}

#[test]
fn a_review_webhook_row_names_the_actor_the_verdict_and_links_the_pull_request() {
    let html = webhook_html(json!({"reviewSubmitted": {"number": 41, "actor": "alice",
        "verdict": "WEBHOOK_REVIEW_VERDICT_CHANGES_REQUESTED", "url": "https://forge.example/pr/41"}}));

    assert!(
        html.contains(&c_icon(Icon::Webhook)) && html.contains("data-system"),
        "{html}"
    );
    assert!(html.contains("alice requested changes on PR <a "), "{html}");
    let link = tag_around(&html, "href=\"https://forge.example/pr/41\"");
    assert!(
        link.contains("underline") && link.contains("text-accent-strong"),
        "{link}"
    );
    assert!(html.contains(">#41</a>"), "{html}");
    // The wake-up text is not shown as a message.
    assert!(!html.contains("Forge event on your task"), "{html}");
}

#[test]
fn webhook_rows_read_like_the_board_for_every_kind() {
    let comment = webhook_html(
        json!({"commentCreated": {"number": 41, "isPullRequest": true,
        "actor": "bob", "url": "https://forge.example/pr/41"}}),
    );
    assert!(comment.contains("bob commented on PR <a "), "{comment}");

    let ci = webhook_html(
        json!({"ciFailed": {"head": "refs/heads/factory/DF-12", "check": "test",
        "url": "https://ci.example/run/7"}}),
    );
    assert!(ci.contains("CI check <a "), "{ci}");
    assert!(ci.contains(">test</a> failed on factory/DF-12"), "{ci}");

    let closed = webhook_html(json!({"pullRequestClosed": {"number": 41, "actor": "alice",
        "url": "https://forge.example/pr/41"}}));
    assert!(
        closed.contains("alice closed PR <a ") && closed.contains("</a> without merging"),
        "{closed}"
    );

    let approved = webhook_html(json!({"reviewSubmitted": {"number": 41, "actor": "alice",
        "verdict": "WEBHOOK_REVIEW_VERDICT_APPROVED"}}));
    assert!(approved.contains("alice approved PR #41"), "{approved}");
}

#[test]
fn a_webhook_row_with_an_unsafe_url_shows_the_text_without_a_link() {
    let html = webhook_html(
        json!({"ciFailed": {"head": "factory/DF-12", "check": "test",
        "url": "javascript:alert(1)"}}),
    );

    assert!(
        !html.contains("<a ") && !html.contains("javascript"),
        "{html}"
    );
    assert!(
        html.contains("CI check test failed on factory/DF-12"),
        "{html}"
    );
}

#[test]
fn a_webhook_event_without_a_kind_adds_no_row() {
    let folder = fold(&[webhook(1, json!({}))]);

    assert!(folder.items().is_empty(), "{:?}", folder.items());
}

#[test]
fn the_webhook_summary_is_one_sentence_for_the_queued_stack() {
    let summary = |body: Value| {
        let event: WebhookReceived = serde_json::from_value(body).unwrap();
        webhook::summary(&event).unwrap().text()
    };

    assert_eq!(
        summary(json!({"reviewSubmitted": {"number": 12, "actor": "alice",
            "verdict": "WEBHOOK_REVIEW_VERDICT_CHANGES_REQUESTED"}})),
        "alice requested changes on PR #12"
    );
    assert_eq!(
        summary(json!({"commentCreated": {"number": 7, "actor": "bob"}})),
        "bob commented on issue #7"
    );
}

#[test]
fn the_transcript_is_a_polite_log_live_region() {
    let html = render_transcript(&[], &[], TASK_PAGE).into_string();

    let tag = &html[..html.find('>').unwrap()];
    assert!(
        tag.contains("id=\"transcript\"")
            && tag.contains("role=\"log\"")
            && tag.contains("aria-live=\"polite\"")
            && !tag.contains("aria-atomic"),
        "{tag}"
    );
}
