//! Tests of applying parsed webhook events: project match, routing, filters and the merge.

use std::time::Duration;

use df_core::run_transition::RunEnd;
use df_core::seams::ReviewVerdict;
use df_core::testing::{FakeForgeClient, ForgeCall};
use df_core::{IntegrationError, Principal, RunOutcome};
use df_db::TaskRow;
use df_db::tasks::list_undelivered_messages;
use serde_json::Value;

use super::*;
use crate::runs::end_run;
use crate::testing::Env;

const REPO: &str = "https://git.example.org/Peter/dark-factory";

fn applier(env: &Env) -> WebhookApplier {
    WebhookApplier::new(env.ctx.pool.clone(), env.ctx.forge.clone())
}

fn parsed(event: WebhookEvent) -> ParsedEvent {
    ParsedEvent {
        repo_url: REPO.into(),
        event,
    }
}

fn merged(actor: &str) -> ParsedEvent {
    parsed(WebhookEvent::PullRequestClosed {
        number: 12,
        head: "factory/task/DF-1".into(),
        actor: actor.into(),
        merged: true,
    })
}

fn review(actor: &str) -> ParsedEvent {
    parsed(WebhookEvent::ReviewSubmitted {
        number: 12,
        head: "factory/task/DF-1".into(),
        actor: actor.into(),
        verdict: ReviewVerdict::ChangesRequested,
    })
}

async fn set_status(env: &Env, status: &str) {
    sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .bind(status)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
}

async fn set_wake(env: &Env, wake: &str) {
    sqlx::query("UPDATE projects SET webhook_wake = $1")
        .bind(wake)
        .execute(&env.ctx.pool)
        .await
        .unwrap();
}

async fn status(env: &Env, task_id: TaskId) -> String {
    sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(task_id.as_uuid())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap()
}

/// The task's undelivered messages from webhooks.
async fn queued(env: &Env, task_id: TaskId) -> usize {
    list_undelivered_messages(&env.ctx.pool, task_id)
        .await
        .unwrap()
        .iter()
        .filter(|m| m.author == Principal::system(df_core::system_reason::WEBHOOK))
        .count()
}

async fn done_audits(env: &Env) -> Vec<Value> {
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'task.done'")
        .fetch_all(&env.ctx.pool)
        .await
        .unwrap()
}

fn whoami_calls(env: &Env) -> usize {
    env.forge
        .calls()
        .iter()
        .filter(|call| matches!(call, ForgeCall::Whoami { .. }))
        .count()
}

#[tokio::test]
async fn merged_pr_completes_the_task_in_review_without_asking_the_forge() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_status(&env, "in_review").await;

    applier(&env).apply(&[merged("carol")]).await.unwrap();

    assert_eq!(status(&env, env.task.id).await, "completed");
    let audits = done_audits(&env).await;
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0]["old_status"], "in_review");
    assert_eq!(audits[0]["login"], "carol");
    assert!(env.forge.calls().is_empty(), "{:?}", env.forge.calls());
}

#[tokio::test]
async fn merged_pr_stops_the_running_run_and_the_task_stays_completed() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_status(&env, "running").await;
    let run_id = env.insert_run(env.task.id, 1, "running").await;

    applier(&env).apply(&[merged("carol")]).await.unwrap();
    let stopped: bool =
        sqlx::query_scalar("SELECT stop_requested_at IS NOT NULL FROM runs WHERE id = $1")
            .bind(run_id.as_uuid())
            .fetch_one(&env.ctx.pool)
            .await
            .unwrap();
    assert!(stopped);
    let end = RunEnd::failure(run_id, RunOutcome::Cancelled, "stopped");
    end_run(&env.ctx.pool, &end, &env.ctx.config).await.unwrap();

    assert_eq!(status(&env, env.task.id).await, "completed");
}

#[tokio::test]
async fn merged_pr_of_a_cancelled_task_keeps_it_cancelled() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_status(&env, "cancelled").await;
    // A subtask with a pull request: without the pre-check the forge would be asked about it,
    // although a cancelled task closes nothing (design D4).
    let subtask = subtask_with_pr(&env, 5).await;

    applier(&env).apply(&[merged("carol")]).await.unwrap();

    assert_eq!(status(&env, env.task.id).await, "cancelled");
    assert!(done_audits(&env).await.is_empty());
    assert!(env.forge.calls().is_empty(), "{:?}", env.forge.calls());
    assert_eq!(status(&env, subtask.id).await, "in_review");
}

#[tokio::test]
async fn merged_pr_redelivery_writes_one_audit_entry() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let applier = applier(&env);
    // A subtask with a pull request: the first delivery asks the forge about it; the
    // redelivery (the merge is recorded already) asks no more.
    let _subtask = subtask_with_pr(&env, 5).await;

    applier.apply(&[merged("carol")]).await.unwrap();
    applier.apply(&[merged("carol")]).await.unwrap();

    assert_eq!(done_audits(&env).await.len(), 1);
    let asked = env
        .forge
        .calls()
        .iter()
        .filter(|call| matches!(call, ForgeCall::GetPullRequest { number: 5, .. }))
        .count();
    assert_eq!(asked, 1, "{:?}", env.forge.calls());
}

// The merge webhook retries when a child reopens under the locks of its first attempt (the
// retry loop of the delivery, design D1 "Locks" of `wake-parent-on-stopped-subtask`): the first
// read sees the completed child, a message of the parent's agent reopens it while the attempt
// waits for the parent's row, and the rescan must roll back and retry instead of locking the
// child's run row while task rows are held. Without the retry the delivery would fail with
// `SubtreeChanged`.
#[tokio::test]
async fn a_merge_webhook_retries_when_a_child_reopens_under_its_locks() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_status(&env, "in_review").await;
    let child = env.subtask_of(&env.task).await;
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(child.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();

    // Hold the parent's task row, so the first attempt blocks after its first read.
    let mut hold = env.ctx.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(env.task.id.as_uuid())
        .execute(&mut *hold)
        .await
        .unwrap();
    let applier = applier(&env);
    let delivery = tokio::spawn(async move { applier.apply(&[merged("carol")]).await });
    df_test_postgres::wait_for_lock_wait(&env.ctx.pool).await;

    // The parent's agent reopens the child while the first attempt holds its locks.
    df_db::tasks::queue_message(
        &env.ctx.pool,
        child.id,
        Principal::agent(env.persona_id, "Linus", None, env.task.id),
        vec![df_db::tasks::text_block("continue".to_string(), false)],
    )
    .await
    .unwrap();
    hold.rollback().await.unwrap();
    delivery.await.unwrap().unwrap();

    assert_eq!(status(&env, env.task.id).await, "completed");
    assert_eq!(status(&env, child.id).await, "cancelled");
    assert_eq!(done_audits(&env).await.len(), 1);
}

#[tokio::test]
async fn merged_pr_by_the_bot_completes_the_task_under_wake_policy_none() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_wake(&env, "none").await;

    applier(&env)
        .apply(&[merged(FakeForgeClient::DEFAULT_BOT_LOGIN)])
        .await
        .unwrap();

    assert_eq!(status(&env, env.task.id).await, "completed");
}

#[tokio::test]
async fn webhook_review_from_a_member_queues_a_message_for_the_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge.set_author_role("alice", AuthorRole::Member);

    applier(&env).apply(&[review("alice")]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 1);
    assert!(env.forge.calls().contains(&ForgeCall::AuthorRole {
        project_id: env.project_id,
        login: "alice".into(),
    }));
}

/// The forge answers `outside` for an author it would not tell the role of (a refused permission
/// lookup in the plugin): under `members` the event is dropped without an error.
#[tokio::test]
async fn webhook_review_from_an_outside_author_is_dropped_under_members_and_accepted_under_anyone()
{
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_wake(&env, "members").await;
    let applier = applier(&env);

    applier.apply(&[review("mallory")]).await.unwrap();
    assert_eq!(queued(&env, env.task.id).await, 0);

    set_wake(&env, "anyone").await;
    applier.apply(&[review("mallory")]).await.unwrap();
    assert_eq!(queued(&env, env.task.id).await, 1);
}

#[tokio::test]
async fn webhook_review_is_dropped_under_wake_policy_none() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge.set_author_role("alice", AuthorRole::Member);
    set_wake(&env, "none").await;

    applier(&env).apply(&[review("alice")]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 0);
}

#[tokio::test]
async fn webhook_review_from_the_bot_is_dropped() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge.set_bot_login("DF-Bot");
    set_wake(&env, "anyone").await;

    applier(&env).apply(&[review("df-bot")]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 0);
    assert_eq!(whoami_calls(&env), 1);
}

// Scenario "Comment by the GitHub App".
#[tokio::test]
async fn webhook_comment_by_the_github_app_is_dropped_as_bot_authored() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge.set_bot_login("dark-factory-acme[bot]");
    set_wake(&env, "anyone").await;
    let comment = parsed(WebhookEvent::CommentCreated {
        number: 42,
        is_pull_request: false,
        actor: "dark-factory-acme[bot]".into(),
        mentions: vec!["dark-factory-acme".into()],
    });

    applier(&env).apply(&[comment]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 0);
}

// Scenario "Mention of a GitHub App".
#[tokio::test]
async fn webhook_mention_of_the_github_app_slug_wakes_the_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge.set_bot_login("dark-factory-acme[bot]");
    env.forge.set_author_role("alice", AuthorRole::Member);
    let mention = parsed(WebhookEvent::CommentCreated {
        number: 42,
        is_pull_request: false,
        actor: "alice".into(),
        mentions: vec!["dark-factory-acme".into()],
    });

    applier(&env).apply(&[mention]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 1);
}

#[tokio::test]
async fn webhook_comment_without_a_mention_of_the_bot_is_dropped() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_wake(&env, "anyone").await;
    sqlx::query("UPDATE tasks SET pr_number = 12 WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    let comment = parsed(WebhookEvent::CommentCreated {
        number: 12,
        is_pull_request: true,
        actor: "alice".into(),
        mentions: vec!["carol".into()],
    });

    applier(&env).apply(&[comment]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 0);
}

#[tokio::test]
async fn webhook_mention_on_a_linked_issue_reaches_every_open_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge.set_author_role("alice", AuthorRole::Member);
    let mention = parsed(WebhookEvent::CommentCreated {
        number: 42,
        is_pull_request: false,
        actor: "alice".into(),
        mentions: vec![FakeForgeClient::DEFAULT_BOT_LOGIN.into()],
    });

    applier(&env).apply(&[mention]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 1);
}

/// A task created by the agent of `env.task` with `issue` linked, as `create_task` does.
async fn agent_created_child(env: &Env, issue: i64) -> TaskId {
    let (task, _) = df_db::create_task(
        &env.ctx.pool,
        df_db::NewTask {
            project_id: env.project_id,
            persona_id: env.persona_id,
            title: Some("Child".into()),
            description: "Do it.".into(),
            issue_number: Some(issue),
            created_by: Principal::agent(env.persona_id, "Linus", None, env.task.id),
            parent_id: Some(env.task.id),
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    task.id
}

fn mention_on_issue(number: u64, actor: &str) -> ParsedEvent {
    parsed(WebhookEvent::CommentCreated {
        number,
        is_pull_request: false,
        actor: actor.into(),
        mentions: vec![FakeForgeClient::DEFAULT_BOT_LOGIN.into()],
    })
}

#[tokio::test]
async fn a_mention_on_the_issue_of_an_agent_created_task_wakes_it_for_a_member() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let child = agent_created_child(&env, 7).await;
    env.forge.set_author_role("alice", AuthorRole::Member);
    set_wake(&env, "members").await;

    applier(&env)
        .apply(&[mention_on_issue(7, "alice")])
        .await
        .unwrap();

    assert_eq!(queued(&env, child).await, 1);
    assert_eq!(queued(&env, env.task.id).await, 0, "issue 42 is not 7");
}

#[tokio::test]
async fn an_outsider_does_not_wake_an_agent_created_task_under_the_members_policy() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let child = agent_created_child(&env, 7).await;
    set_wake(&env, "members").await;

    applier(&env)
        .apply(&[mention_on_issue(7, "mallory")])
        .await
        .unwrap();

    assert_eq!(queued(&env, child).await, 0);
}

#[tokio::test]
async fn webhook_event_of_another_repository_is_ignored_and_logged() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let mut event = merged("eve");
    event.repo_url = "https://git.example.org/eve/other".into();
    let (logs, _guard) = df_telemetry::testing::capture("debug");

    applier(&env).apply(&[event]).await.unwrap();

    assert_eq!(status(&env, env.task.id).await, "queued");
    let captured = logs.text();
    assert!(
        captured.contains("webhook repository matches no project"),
        "{captured}"
    );
    assert!(captured.contains("eve/other"), "{captured}");
}

#[tokio::test]
async fn webhook_branch_outside_the_factory_is_ignored() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let event = parsed(WebhookEvent::CiFailed {
        head: "feature/login".into(),
        check: "test".into(),
        url: String::new(),
    });

    applier(&env).apply(&[event]).await.unwrap();

    assert_eq!(queued(&env, env.task.id).await, 0);
}

#[tokio::test]
async fn webhook_failing_bot_lookup_fails_the_delivery() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge
        .push_whoami_result(Err(IntegrationError::Transport("down".into())));

    let result = applier(&env).apply(&[review("alice")]).await;

    assert!(result.is_err(), "{result:?}");
    assert_eq!(queued(&env, env.task.id).await, 0);
}

#[tokio::test]
async fn webhook_review_on_an_attached_pr_routes_to_the_task_holding_its_branch() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    env.forge.set_author_role("alice", AuthorRole::Member);
    let attached = env.task_on_branch("renovate/serde-1.x", None).await;
    let event = parsed(WebhookEvent::ReviewSubmitted {
        number: 40,
        head: "renovate/serde-1.x".into(),
        actor: "alice".into(),
        verdict: ReviewVerdict::ChangesRequested,
    });

    applier(&env).apply(&[event]).await.unwrap();

    assert_eq!(queued(&env, attached.id).await, 1);
    assert_eq!(queued(&env, env.task.id).await, 0);
}

#[tokio::test]
async fn webhook_merge_of_an_attached_pr_completes_its_task() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    let attached = env.task_on_branch("renovate/serde-1.x", None).await;
    sqlx::query("UPDATE tasks SET status = 'in_review' WHERE id = $1")
        .bind(attached.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    let event = parsed(WebhookEvent::PullRequestClosed {
        number: 40,
        head: "renovate/serde-1.x".into(),
        actor: "bob".into(),
        merged: true,
    });

    applier(&env).apply(&[event]).await.unwrap();

    assert_eq!(status(&env, attached.id).await, "completed");
}

/// A second project on the same repository as the seeded one, with a task on the branch
/// `factory/task/DF-1` in review and a subtask of it in review with pull request `pr`.
async fn second_project_task(env: &Env, pr: i64) -> (TaskId, TaskId) {
    let ops = df_core::ProjectId::new();
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, base_branch)
         VALUES ($1, 'OPS', 'OPS', (SELECT repo_url FROM projects WHERE key = 'DF'), 'img', 'main')",
    )
    .bind(ops.as_uuid())
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    let (task, _) = df_db::create_task(
        &env.ctx.pool,
        df_db::NewTask {
            project_id: ops,
            persona_id: env.persona_id,
            title: Some("OPS task".into()),
            description: String::new(),
            issue_number: None,
            created_by: Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tasks SET branch = 'factory/task/DF-1', status = 'in_review', pr_number = 12, pr_url = 'u' WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    let (subtask, _) = df_db::create_task(
        &env.ctx.pool,
        df_db::NewTask {
            project_id: ops,
            persona_id: env.persona_id,
            title: Some("OPS subtask".into()),
            description: String::new(),
            issue_number: None,
            created_by: Principal::system("test"),
            parent_id: Some(task.id),
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tasks SET status = 'in_review', pr_number = $2, pr_url = 'u' WHERE id = $1",
    )
    .bind(subtask.id.as_uuid())
    .bind(pr)
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    (task.id, subtask.id)
}

/// A subtask of the seeded task in review with pull request `pr`.
async fn subtask_with_pr(env: &Env, pr: i64) -> TaskRow {
    let subtask = env.subtask_of(&env.task).await;
    sqlx::query(
        "UPDATE tasks SET status = 'in_review', pr_number = $2, pr_url = 'u' WHERE id = $1",
    )
    .bind(subtask.id.as_uuid())
    .bind(pr)
    .execute(&env.ctx.pool)
    .await
    .unwrap();
    subtask
}

// Scenario "Forge gives no answer" (`task-tree` "Reading pull request states"): the merge
// webhook completes the task, but a subtask whose pull request the forge does not answer stays
// open. The forge call takes the delivery's deadline in real time (a paused clock cannot be
// combined with the container-backed pool: every acquire arms a timeout timer that
// auto-advances under a paused clock), so the test uses a short wait.
#[tokio::test]
async fn a_merge_webhook_completes_the_task_but_a_subtask_with_an_unanswered_pull_request_stays_open()
 {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_status(&env, "in_review").await;
    let subtask = subtask_with_pr(&env, 5).await;
    env.forge.hang_get_pull_request(5);

    applier(&env)
        .with_forge_wait(Duration::from_millis(200))
        .apply(&[merged("carol")])
        .await
        .unwrap();

    assert_eq!(status(&env, env.task.id).await, "completed");
    assert_eq!(status(&env, subtask.id).await, "in_review");
    assert!(env.forge.calls().contains(&ForgeCall::GetPullRequest {
        project_id: env.project_id,
        number: 5,
    }));
}

// Scenario "Two closings in one webhook delivery" (`task-tree` "Reading pull request states"):
// one merge delivery completes the tasks of two projects on the same repository; the forge does
// not answer about their subtasks' pull requests, and the whole delivery waits at most the
// deadline taken at the start of `apply` (a short wait in the test).
#[tokio::test]
async fn one_delivery_completes_two_projects_whose_subtask_pull_requests_go_unanswered() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool).await;
    set_status(&env, "in_review").await;
    let subtask = subtask_with_pr(&env, 5).await;
    let (ops_task, ops_subtask) = second_project_task(&env, 6).await;
    env.forge.hang_get_pull_request(5);
    env.forge.hang_get_pull_request(6);
    let wait = Duration::from_secs(1);

    let start = tokio::time::Instant::now();
    applier(&env)
        .with_forge_wait(wait)
        .apply(&[merged("carol")])
        .await
        .unwrap();

    assert_eq!(status(&env, env.task.id).await, "completed");
    assert_eq!(status(&env, subtask.id).await, "in_review");
    assert_eq!(status(&env, ops_task).await, "completed");
    assert_eq!(status(&env, ops_subtask).await, "in_review");
    // One shared budget for the delivery: the first closing waits for the deadline, the second
    // gets no answer at once. Two separate budgets would take at least twice the wait, because
    // `apply` handles the projects one after the other.
    let elapsed = start.elapsed();
    assert!(
        (wait..2 * wait).contains(&elapsed),
        "{elapsed:?} with a wait of {wait:?}"
    );
}
