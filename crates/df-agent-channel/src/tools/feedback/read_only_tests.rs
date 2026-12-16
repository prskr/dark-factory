//! The pull request tools of a read-only subtask act on the pull request of its base task
//! (`factory-tools` "Tools acting beyond the run's task", "Pull request feedback needs an opened
//! pull request" and "Pull request of a read-only subtask").

use df_core::testing::ForgeCall;
use df_core::{Author, AuthorRole, Feedback, PrComment, ReviewComment, ReviewThread};
use df_proto::agent::v1::ToolCallResult;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::tools::execute;
use crate::tools::tests::{call, message, read_only_setup};

/// The pull request of the base task `DF-2`.
const PR: u64 = 12;
const AT: &str = "2026-11-03T08:00:00Z";

/// A read-only subtask `DF-3` whose base task `DF-2` has PR [`PR`]; the subtask has none of its
/// own.
async fn with_base_pr(
    pool: PgPool,
) -> (
    crate::testing::Env,
    df_orchestrator::run_context::RunContext,
) {
    let (env, rc, base) = read_only_setup(pool.clone()).await;
    sqlx::query("UPDATE tasks SET pr_number = $2 WHERE id = $1")
        .bind(base.id.as_uuid())
        .bind(i64::try_from(PR).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    (env, rc)
}

fn structured(result: &ToolCallResult) -> Value {
    serde_json::from_str(&result.structured_content_json).unwrap()
}

fn comment(id: &str, role: AuthorRole) -> PrComment {
    PrComment {
        id: id.into(),
        author: Author {
            login: "someone".into(),
            role,
        },
        body: format!("comment {id}"),
        url: format!("https://forge.example.test/pulls/12#{id}"),
        created_at: AT.into(),
        updated_at: AT.into(),
    }
}

fn thread() -> ReviewThread {
    ReviewThread {
        id: "t1".into(),
        path: "src/lib.rs".into(),
        line: Some(3),
        resolved: false,
        comments: vec![ReviewComment {
            id: "c1".into(),
            author: Author {
                login: "ada".into(),
                role: AuthorRole::Member,
            },
            body: "Why?".into(),
            url: "https://forge.example.test/pulls/12#c1".into(),
            created_at: AT.into(),
            updated_at: AT.into(),
        }],
    }
}

// Scenario "PR of the base task" and "Earlier feedback on a second run".
#[tokio::test]
async fn feedback_is_read_from_the_base_tasks_pull_request_with_the_earlier_own_comment() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc) = with_base_pr(pool).await;
    env.forge.insert_feedback(
        rc.project.id,
        PR,
        Feedback {
            comments: vec![
                comment("own", AuthorRole::Bot),
                comment("reply", AuthorRole::Member),
            ],
            ..Feedback::default()
        },
    );

    let result = execute(
        &env.ctx,
        &rc,
        call("read_pull_request_feedback", json!({"since": AT})),
    )
    .await;

    assert!(!result.is_error, "{}", message(&result));
    let feedback = structured(&result);
    let roles: Vec<_> = feedback["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap(),
                c["author"]["role"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(roles.contains(&("own", "bot")), "{roles:?}");
    assert!(roles.contains(&("reply", "member")), "{roles:?}");
    assert!(feedback["next_since"].is_string());
    assert!(env.forge.calls().iter().any(|c| matches!(
        c,
        ForgeCall::ListPullRequestFeedback { number: PR, since: Some(since), .. } if since == AT
    )));
}

// Scenario "Comment on the base task's PR".
#[tokio::test]
async fn a_comment_lands_on_the_base_tasks_pull_request() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc) = with_base_pr(pool).await;

    let result = execute(
        &env.ctx,
        &rc,
        call("comment_on_pull_request", json!({"body": "Two findings"})),
    )
    .await;

    assert!(!result.is_error, "{}", message(&result));
    assert_eq!(
        env.forge.calls(),
        [ForgeCall::AddIssueComment {
            project_id: rc.project.id,
            number: PR,
            body: "Two findings".into(),
        }]
    );
}

// Scenario "Reply in a review thread".
#[tokio::test]
async fn a_reply_lands_in_the_review_thread_of_the_base_tasks_pull_request() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc) = with_base_pr(pool).await;
    env.forge.insert_feedback(
        rc.project.id,
        PR,
        Feedback {
            threads: vec![thread()],
            ..Feedback::default()
        },
    );

    let result = execute(
        &env.ctx,
        &rc,
        call(
            "comment_on_pull_request",
            json!({"body": "Fixed", "thread": "t1"}),
        ),
    )
    .await;

    assert!(!result.is_error, "{}", message(&result));
    assert_eq!(
        env.forge.calls(),
        [ForgeCall::ReplyToReviewThread {
            project_id: rc.project.id,
            number: PR,
            thread: "t1".into(),
            body: "Fixed".into(),
        }]
    );
}

// Scenario "Base task without a PR".
#[tokio::test]
async fn without_a_pull_request_of_the_base_task_both_tools_name_it_and_post_nothing() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc, _base) = read_only_setup(pool).await;

    for request in [
        call("comment_on_pull_request", json!({"body": "x"})),
        call("read_pull_request_feedback", json!({})),
    ] {
        let result = execute(&env.ctx, &rc, request).await;

        assert!(result.is_error);
        assert_eq!(message(&result), "base task `DF-2` has no pull request yet");
    }
    assert!(env.forge.calls().is_empty());
}

// Scenario "Agent comments itself": the run end adds nothing to the agent's own comment.
#[tokio::test]
async fn the_run_end_posts_no_comment_after_the_agents_own() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc) = with_base_pr(pool.clone()).await;
    let result = execute(
        &env.ctx,
        &rc,
        call("comment_on_pull_request", json!({"body": "Two findings"})),
    )
    .await;
    assert!(!result.is_error, "{}", message(&result));

    let end =
        df_core::run_transition::RunEnd::failure(rc.run.id, df_core::RunOutcome::Completed, "");
    df_orchestrator::runs::finish_run(&env.ctx.orch, &end)
        .await
        .unwrap();

    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind = $1")
        .bind(df_db::tasks::PR_SYNC_KIND)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(jobs, 0);
    assert_eq!(
        env.forge.calls(),
        [ForgeCall::AddIssueComment {
            project_id: rc.project.id,
            number: PR,
            body: "Two findings".into(),
        }]
    );
}

// The subtask's own pull request is never the one: it has none, even when a row says otherwise.
#[tokio::test]
async fn the_pull_request_of_the_subtask_row_is_ignored() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let (env, rc, _base) = read_only_setup(pool.clone()).await;
    sqlx::query("UPDATE tasks SET pr_number = 99 WHERE id = $1")
        .bind(rc.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let result = execute(
        &env.ctx,
        &rc,
        call("comment_on_pull_request", json!({"body": "x"})),
    )
    .await;

    assert!(result.is_error);
    assert!(env.forge.calls().is_empty());
}
