//! The confirmation of "Mark done" when the closing would cancel subtasks or the forge gave no
//! answer about one (`task-ui` "Mark done asks before it cancels subtasks"; design D8).

use axum::http::StatusCode;
use df_core::ProjectId;
use df_core::seams::{PullRequest, PullRequestRef, PullRequestState, RepoRef};

use crate::testkit::{
    Seed, TestApp, header_str, new_subtask, new_task, seed, set_task_status, text,
};

/// A pull request of the seeded project's repository, which the fake forge answers with `state`.
fn pr(number: u64, state: PullRequestState) -> PullRequest {
    PullRequest {
        id: PullRequestRef {
            repo: RepoRef {
                owner: "peter".into(),
                name: "dark-factory".into(),
            },
            number,
        },
        url: format!("https://forge.example.test/pulls/{number}"),
        head: "factory/task/DF-1".into(),
        base: "main".into(),
        title: "T".into(),
        body: String::new(),
        draft: false,
        state,
        head_sha: "0".repeat(40),
    }
}

/// Seeds `pr` in the fake forge of `app`, so `get_pull_request` answers with it.
fn forge_pr(app: &TestApp, seed: &Seed, number: u64, state: PullRequestState) {
    app.forge
        .insert_pull_request(ProjectId::from_uuid(seed.project), pr(number, state));
}

/// Gives `task` a pull request number whose merge is not recorded.
async fn with_pr(app: &TestApp, task: &df_db::TaskRow, number: i64) {
    sqlx::query(
        "UPDATE tasks SET pr_number = $2, pr_url = 'https://forge/pulls/' || $2 WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .bind(number)
    .execute(&app.pool)
    .await
    .unwrap();
}

async fn status_of(app: &TestApp, task: &df_db::TaskRow) -> String {
    sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(task.id.as_uuid())
        .fetch_one(&app.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn mark_done_lists_the_subtasks_it_would_cancel() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let root = new_task(&app.pool, &seed, "t").await;
    let unfinished = new_subtask(&app.pool, &seed, "t", root.id).await;
    let closed = new_subtask(&app.pool, &seed, "t", root.id).await;
    set_task_status(&app.pool, root.id, df_core::TaskStatus::Waiting).await;
    set_task_status(&app.pool, unfinished.id, df_core::TaskStatus::Running).await;
    set_task_status(&app.pool, closed.id, df_core::TaskStatus::InReview).await;
    with_pr(&app, &closed, 5).await;
    forge_pr(&app, &seed, 5, PullRequestState::Closed);

    let response = app
        .post(&format!("/tasks/{}/done", root.key), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(header_str(&response, "hx-reswap"), "none");
    let body = text(response).await;
    // The dialog goes into its own container, and the request's target stays untouched.
    assert!(
        body.starts_with("<hx-partial hx-target=\"#task-done-dialog\" hx-swap=\"innerHTML\">"),
        "{body}"
    );
    assert!(!body.contains("id=\"task-details\""), "{body}");
    assert!(body.contains(&format!("Mark {} done?", root.key)), "{body}");
    assert!(
        body.contains(&format!(
            "Cancels {} (unfinished) and {} (its pull request was closed without a merge). Runs stop and queued messages are discarded.",
            unfinished.key, closed.key
        )),
        "{body}"
    );
    assert!(body.contains(">Keep task<"), "{body}");
    assert!(body.contains(">Mark done<"), "{body}");
    assert!(
        body.contains(&format!("hx-post=\"/tasks/{}/done\"", root.key)),
        "{body}"
    );

    // Nothing changed.
    assert_eq!(status_of(&app, &root).await, "waiting");
    assert_eq!(status_of(&app, &unfinished).await, "running");
    assert_eq!(status_of(&app, &closed).await, "in_review");
}

/// The 409 answer swaps the dialog *inside* its container (design D8): the container keeps its
/// id and its Alpine scope after every confirmation answer, so a second "Mark done" finds its
/// target again. An outer swap would replace the container with the bare dialog markup, which
/// carries neither the id nor the scope.
#[tokio::test]
async fn mark_done_confirmation_keeps_its_container() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let root = new_task(&app.pool, &seed, "t").await;
    let unfinished = new_subtask(&app.pool, &seed, "t", root.id).await;
    set_task_status(&app.pool, root.id, df_core::TaskStatus::Waiting).await;
    set_task_status(&app.pool, unfinished.id, df_core::TaskStatus::Running).await;

    // The page renders the container with its id and its Alpine scope.
    let page = text(app.get(&format!("/tasks/{}", root.key), &cookie).await).await;
    assert!(page.contains("id=\"task-done-dialog\""), "{page}");
    assert!(page.contains("x-data=\"{}\""), "{page}");

    let response = app
        .post(&format!("/tasks/{}/done", root.key), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = text(response).await;
    // An inner swap keeps the container itself; an outer swap would replace it with the
    // dialog, which has no id and no scope of its own.
    assert!(
        body.starts_with("<hx-partial hx-target=\"#task-done-dialog\" hx-swap=\"innerHTML\">"),
        "{body}"
    );
    assert!(body.contains("<dialog"), "{body}");
}

#[tokio::test]
async fn mark_done_with_an_unanswered_pull_request_lists_only_the_unknown() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let root = new_task(&app.pool, &seed, "t").await;
    let review = new_subtask(&app.pool, &seed, "t", root.id).await;
    set_task_status(&app.pool, root.id, df_core::TaskStatus::Waiting).await;
    set_task_status(&app.pool, review.id, df_core::TaskStatus::InReview).await;
    with_pr(&app, &review, 5).await;
    // The forge does not know the pull request: an error is no answer.

    let response = app
        .post(&format!("/tasks/{}/done", root.key), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = text(response).await;
    assert!(
        body.contains(&format!(
            "{} stays open, the forge did not answer. Try again later, or mark it done by hand.",
            review.key
        )),
        "{body}"
    );
    assert!(!body.contains("Cancels"), "{body}");
    assert_eq!(status_of(&app, &root).await, "waiting");
    assert_eq!(status_of(&app, &review).await, "in_review");
}

// Scenario "Unknown state" (`task-ui`, "Mark done asks before it cancels subtasks"): several
// subtasks whose pull requests the forge does not answer are named in the plural.
#[tokio::test]
async fn mark_done_lists_several_unanswered_pull_requests_in_the_plural() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let root = new_task(&app.pool, &seed, "t").await;
    let first = new_subtask(&app.pool, &seed, "t", root.id).await;
    let second = new_subtask(&app.pool, &seed, "t", root.id).await;
    set_task_status(&app.pool, root.id, df_core::TaskStatus::Waiting).await;
    set_task_status(&app.pool, first.id, df_core::TaskStatus::InReview).await;
    set_task_status(&app.pool, second.id, df_core::TaskStatus::InReview).await;
    with_pr(&app, &first, 5).await;
    with_pr(&app, &second, 6).await;
    // The forge does not know the pull requests: an error is no answer.

    let response = app
        .post(&format!("/tasks/{}/done", root.key), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = text(response).await;
    assert!(
        body.contains(&format!(
            "{} and {} stay open, the forge did not answer. Try again later, or mark them done by hand.",
            first.key, second.key
        )),
        "{body}"
    );
    assert!(!body.contains("Cancels"), "{body}");
}

#[tokio::test]
async fn mark_done_without_anything_to_cancel_marks_done_without_a_dialog() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let root = new_task(&app.pool, &seed, "t").await;
    let review = new_subtask(&app.pool, &seed, "t", root.id).await;
    let merged = new_subtask(&app.pool, &seed, "t", root.id).await;
    set_task_status(&app.pool, root.id, df_core::TaskStatus::Waiting).await;
    set_task_status(&app.pool, review.id, df_core::TaskStatus::InReview).await;
    set_task_status(&app.pool, merged.id, df_core::TaskStatus::InReview).await;
    with_pr(&app, &merged, 5).await;
    forge_pr(&app, &seed, 5, PullRequestState::Merged);

    let response = app
        .post(&format!("/tasks/{}/done", root.key), "", &cookie)
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = text(response).await;
    assert!(body.contains("id=\"task-details\""), "{body}");
    assert!(!body.contains("task-done-dialog"), "{body}");
    assert_eq!(status_of(&app, &root).await, "completed");
    assert_eq!(status_of(&app, &review).await, "completed");
    assert_eq!(status_of(&app, &merged).await, "completed");
}

// Scenario "Task started meanwhile": a `running` or `queued` task is refused with 409, no dialog
// and no request to the forge; the pane shows the task as it is.
#[tokio::test]
async fn mark_done_is_refused_for_a_task_that_started_meanwhile_without_asking_the_forge() {
    for (status, shown) in [
        (df_core::TaskStatus::Running, "running"),
        (df_core::TaskStatus::Queued, "queued"),
    ] {
        let app = TestApp::new().await;
        let cookie = app.login().await;
        let seed = seed(&app.pool).await;
        let root = new_task(&app.pool, &seed, "t").await;
        let waiting = new_subtask(&app.pool, &seed, "t", root.id).await;
        set_task_status(&app.pool, root.id, status).await;
        set_task_status(&app.pool, waiting.id, df_core::TaskStatus::Waiting).await;
        with_pr(&app, &waiting, 5).await;
        forge_pr(&app, &seed, 5, PullRequestState::Open);

        let response = app
            .post(&format!("/tasks/{}/done", root.key), "", &cookie)
            .await;

        assert_eq!(response.status(), StatusCode::CONFLICT, "{status}");
        let body = text(response).await;
        // The pane catches up and shows the task as it is; no dialog, no forge call.
        assert!(body.contains("id=\"task-details\""), "{status}: {body}");
        assert!(body.contains(shown), "{status}: {body}");
        assert!(!body.contains("task-done-dialog"), "{status}: {body}");
        assert!(app.forge.calls().is_empty(), "{:?}", app.forge.calls());
        assert_eq!(status_of(&app, &root).await, shown);
    }
}

#[tokio::test]
async fn a_subtask_that_changed_while_the_dialog_is_open_is_closed_by_its_current_state() {
    let app = TestApp::new().await;
    let cookie = app.login().await;
    let seed = seed(&app.pool).await;
    let root = new_task(&app.pool, &seed, "t").await;
    let unfinished = new_subtask(&app.pool, &seed, "t", root.id).await;
    let reviewed = new_subtask(&app.pool, &seed, "t", root.id).await;
    set_task_status(&app.pool, root.id, df_core::TaskStatus::Waiting).await;
    set_task_status(&app.pool, unfinished.id, df_core::TaskStatus::Running).await;
    set_task_status(&app.pool, reviewed.id, df_core::TaskStatus::InReview).await;
    with_pr(&app, &reviewed, 5).await;
    forge_pr(&app, &seed, 5, PullRequestState::Open);

    // The first press: only the unfinished subtask is listed; the open pull request stays open
    // silently.
    let response = app
        .post(&format!("/tasks/{}/done", root.key), "", &cookie)
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = text(response).await;
    assert!(
        body.contains(&format!("Cancels {} (unfinished).", unfinished.key)),
        "{body}"
    );
    assert!(!body.contains(&reviewed.key.to_string()), "{body}");

    // Meanwhile the subtask finished its review and its pull request was closed without a merge.
    set_task_status(&app.pool, unfinished.id, df_core::TaskStatus::InReview).await;
    forge_pr(&app, &seed, 5, PullRequestState::Closed);

    // Accepting the dialog closes by the current state, without another question.
    let response = app
        .post(
            &format!("/tasks/{}/done", root.key),
            "confirmed=true",
            &cookie,
        )
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = text(response).await;
    assert!(body.contains("id=\"task-details\""), "{body}");
    assert!(!body.contains("task-done-dialog"), "{body}");
    assert_eq!(status_of(&app, &root).await, "completed");
    assert_eq!(status_of(&app, &unfinished).await, "completed");
    assert_eq!(status_of(&app, &reviewed).await, "cancelled");
}
