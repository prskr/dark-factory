//! Tests of the pull request sync jobs a task event enqueues.

use std::collections::HashMap;

use super::*;

/// A finished task in `status` whose pull request is open, or merged with `merged`.
pub(super) async fn task_with_pr(
    pool: &PgPool,
    status: TaskStatus,
    pr: Option<i64>,
    merged: bool,
) -> TaskRow {
    let task = task_with_run(pool, status, "succeeded").await;
    sqlx::query(
        "UPDATE tasks SET pr_number = $2, pr_merged_at = CASE WHEN $3 THEN now() END WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .bind(pr)
    .bind(merged)
    .execute(pool)
    .await
    .unwrap();
    task
}

async fn mark_draft_jobs(pool: &PgPool) -> Vec<serde_json::Value> {
    sqlx::query_scalar("SELECT payload FROM outbox WHERE kind = $1 ORDER BY id")
        .bind(MARK_DRAFT_KIND)
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_message_on_a_task_with_an_open_pr_enqueues_mark_draft_once() {
    for status in [TaskStatus::InReview, TaskStatus::Completed] {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let task = task_with_pr(&pool, status, Some(12), false).await;

        queue_message(&pool, task.id, human(), text("rework"))
            .await
            .unwrap();
        queue_message(&pool, task.id, human(), text("and this"))
            .await
            .unwrap();

        assert_eq!(
            mark_draft_jobs(&pool).await,
            [serde_json::json!({ "task_id": task.id })],
            "{status}"
        );
    }
}

#[tokio::test]
async fn a_message_enqueues_no_mark_draft_without_an_open_pr() {
    for (status, pr, merged) in [
        (TaskStatus::InReview, None, false),
        (TaskStatus::Completed, Some(12), true),
        (TaskStatus::Waiting, Some(12), false),
    ] {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let task = task_with_pr(&pool, status, pr, merged).await;

        queue_message(&pool, task.id, human(), text("rework"))
            .await
            .unwrap();

        assert!(mark_draft_jobs(&pool).await.is_empty(), "{status} {pr:?}");
    }
}

#[test]
fn a_pr_sync_job_survives_a_serde_round_trip() {
    let job = PrSyncJob {
        task_id: TaskId::new(),
        run_id: Some(RunId::new()),
        open: true,
        ready: Some(Timestamp::now()),
    };
    let back: PrSyncJob = serde_json::from_value(serde_json::to_value(job).unwrap()).unwrap();
    assert_eq!(back, job);

    let minimal: PrSyncJob = serde_json::from_value(
        serde_json::json!({ "task_id": job.task_id, "run_id": null, "open": false, "ready": null }),
    )
    .unwrap();
    assert_eq!(
        (minimal.run_id, minimal.open, minimal.ready),
        (None, false, None)
    );
}

pub(super) async fn pr_sync_jobs(pool: &PgPool) -> Vec<PrSyncJob> {
    let payloads: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT payload FROM outbox WHERE kind = $1 ORDER BY id")
            .bind(PR_SYNC_KIND)
            .fetch_all(pool)
            .await
            .unwrap();
    payloads
        .into_iter()
        .map(|p| serde_json::from_value(p).unwrap())
        .collect()
}

#[tokio::test]
async fn mark_done_enqueues_a_ready_only_pr_sync_job_when_the_task_has_a_pr() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_pr(&pool, TaskStatus::InReview, Some(12), false).await;

    mark_task_done(&pool, task.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    let jobs = pr_sync_jobs(&pool).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].task_id, task.id);
    assert_eq!((jobs[0].run_id, jobs[0].open), (None, false));
    assert!(jobs[0].ready.is_some());
}

#[tokio::test]
async fn mark_done_enqueues_no_pr_sync_job_without_a_pr() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task_with_pr(&pool, TaskStatus::InReview, None, false).await;

    mark_task_done(&pool, task.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    assert!(pr_sync_jobs(&pool).await.is_empty());
}
