//! The PR job of a read-only subtask does nothing (`pull-request-lifecycle` "No automatic pull
//! request actions for a read-only subtask").

use super::*;
use crate::testing::Env;

/// `DF-2`, a read-only subtask of `DF-1` with a run, and the base task's PR #12.
async fn subtask_of_a_base_task_with_a_pr() -> (Env, TaskRow, RunId) {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    sqlx::query("UPDATE tasks SET pr_number = 12, pr_url = 'https://forge/pulls/12' WHERE id = $1")
        .bind(env.task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let subtask = env.read_only_subtask(&env.task, &env.task).await;
    let run = env.insert_run(subtask.id, 1, "running").await;
    sqlx::query("UPDATE runs SET completion_summary = 'Two findings' WHERE id = $1")
        .bind(run.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    (env, subtask, run)
}

async fn run_job(env: &Env, task: &TaskRow, run: RunId, open: bool, ready: bool) {
    let handler = PrSyncHandler::new(
        env.ctx.pool.clone(),
        Arc::new(env.forge.clone()),
        Duration::from_secs(30),
    );
    let job = PrSyncJob {
        task_id: task.id,
        run_id: Some(run),
        open,
        ready: ready.then(Timestamp::now),
    };
    handler
        .handle(&serde_json::to_value(job).unwrap())
        .await
        .unwrap();
}

// Scenario "Read-only subtask completed".
#[tokio::test]
async fn a_completed_read_only_subtask_makes_no_forge_call_and_posts_no_summary() {
    let (env, subtask, run) = subtask_of_a_base_task_with_a_pr().await;

    run_job(&env, &subtask, run, false, true).await;

    assert!(env.forge.calls().is_empty(), "{:?}", env.forge.calls());
}

// Scenario "Push report".
#[tokio::test]
async fn a_push_report_of_a_read_only_subtask_opens_no_pull_request() {
    let (env, subtask, run) = subtask_of_a_base_task_with_a_pr().await;

    run_job(&env, &subtask, run, true, false).await;
    run_job(&env, &subtask, run, true, true).await;

    assert!(env.forge.calls().is_empty(), "{:?}", env.forge.calls());
    let own_pr: Option<i64> = sqlx::query_scalar("SELECT pr_number FROM tasks WHERE id = $1")
        .bind(subtask.id.as_uuid())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(own_pr, None);
}

// Scenario "Reopened by a message": no job marks the base task's PR as draft.
#[tokio::test]
async fn a_message_to_a_done_read_only_subtask_leaves_the_base_tasks_pull_request_ready() {
    let (env, subtask, run) = subtask_of_a_base_task_with_a_pr().await;
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(run.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(subtask.id.as_uuid())
        .execute(&env.ctx.pool)
        .await
        .unwrap();

    df_db::queue_message(
        &env.ctx.pool,
        subtask.id,
        env.human(),
        vec![df_proto::transcript::v1::ContentBlock::text(
            "please look again",
        )],
    )
    .await
    .unwrap();

    let status: String = sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(subtask.id.as_uuid())
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(status, "queued");
    let drafts: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind = $1")
        .bind(df_db::tasks::MARK_DRAFT_KIND)
        .fetch_one(&env.ctx.pool)
        .await
        .unwrap();
    assert_eq!(drafts, 0);
    assert!(env.forge.calls().is_empty());
}
