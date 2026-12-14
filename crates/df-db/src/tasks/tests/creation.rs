//! Tests of creating tasks, the check constraints and queueing messages.

use super::*;
use crate::notify::Notifier;
use std::collections::HashSet;
use std::time::Duration;
use uuid::Uuid;

#[tokio::test]
async fn first_task_gets_df_1_and_queues_assignment_prompt() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let project_key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &project_key, "Linus")
        .await
        .unwrap();

    let (task, msg) = create_task(
        &pool,
        NewTask {
            project_id,
            persona_id,
            title: Some("Fix login".into()),
            description: "Ensure OIDC callback validates state.".into(),
            issue_number: Some(42),
            created_by: Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();

    assert_eq!(task.key.to_string(), "DF-1");
    assert_eq!(task.number, 1);
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.title, "Fix login");
    assert_eq!(task.issue_number, Some(42));

    assert_eq!(msg.task_id, task.id);
    assert_eq!(msg.author, Principal::system(system_reason::TASK_ASSIGNED));
    assert!(msg.delivered_at.is_none());
    assert!(msg.delivered_run_id.is_none());

    let undelivered = list_undelivered_messages(&pool, task.id).await.unwrap();
    assert_eq!(undelivered.len(), 1);
    assert_eq!(undelivered[0].id, msg.id);
}

#[tokio::test]
async fn concurrent_task_creation_allocates_consecutive_gap_free_keys() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let project_key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &project_key, "Linus")
        .await
        .unwrap();

    let mut handles = Vec::new();
    for i in 0..8 {
        let pool = pool.clone();
        handles.push(tokio::spawn(async move {
            create_task(
                &pool,
                NewTask {
                    project_id,
                    persona_id,
                    title: Some(format!("Concurrent task {i}")),
                    description: String::new(),
                    issue_number: None,
                    created_by: Principal::system("test"),
                    parent_id: None,
                    depends_on: Vec::new(),
                },
            )
            .await
            .expect("concurrent create_task should succeed")
            .0
        }));
    }

    let mut keys = HashSet::new();
    let mut numbers = Vec::new();
    for h in handles {
        let t = h.await.unwrap();
        keys.insert(t.key.to_string());
        numbers.push(t.number);
    }
    numbers.sort_unstable();
    assert_eq!(numbers, vec![1, 2, 3, 4, 5, 6, 7, 8]);
    for n in 1..=8 {
        assert!(keys.contains(&format!("DF-{n}")));
    }
}

#[tokio::test]
async fn queueing_message_on_waiting_or_failed_or_rate_limited_task() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let notifier = Notifier::start(&pool).await.unwrap();
    let mut rx = notifier.subscribe();

    let project_key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &project_key, "Linus")
        .await
        .unwrap();

    let (task, initial_prompt) = create_task(
        &pool,
        NewTask {
            project_id,
            persona_id,
            title: Some("Initial work".into()),
            description: "Desc".into(),
            issue_number: None,
            created_by: Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();

    // Drain initial creation notifications
    let _ = rx.recv().await.unwrap();
    let _ = rx.recv().await.unwrap();

    // Create a dummy run to mark the initial prompt delivered
    let run_id = RunId::new();
    sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, 1, 'running')")
        .bind(run_id.as_uuid())
        .bind(task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    assert!(
        mark_prompt_delivered(&pool, task.id, initial_prompt.id, run_id)
            .await
            .unwrap()
    );
    assert!(
        list_undelivered_messages(&pool, task.id)
            .await
            .unwrap()
            .is_empty()
    );

    // The run ended (no idle run to pick the message up), the task is `waiting`
    sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
        .bind(run_id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    // Transition task to `waiting`, then queue a follow-up message
    crate::task_events::set_status_for_test(&pool, task.id, TaskStatus::Waiting).await;
    let _ = rx.recv().await.unwrap(); // task_changed from the status change

    let author = Principal::human(UserId::new(), "Peter");
    let content = vec![ContentBlock::text("also add a test for X")];
    let follow_up = queue_message(&pool, task.id, author.clone(), content)
        .await
        .unwrap();
    assert!(follow_up.delivered_at.is_none());

    let reloaded = get_task(&pool, task.id).await.unwrap().unwrap();
    assert_eq!(reloaded.status, TaskStatus::Queued);

    let n1 = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n1, Notification::TaskMessageQueued { task_id: task.id });
    let _ = rx.recv().await.unwrap(); // task_changed from queue_message

    // Transition task to `failed`, then queue another message -> becomes `queued`
    crate::task_events::set_status_for_test(&pool, task.id, TaskStatus::Failed).await;
    queue_message(&pool, task.id, author.clone(), vec![])
        .await
        .unwrap();
    let reloaded_after_failed = get_task(&pool, task.id).await.unwrap().unwrap();
    assert_eq!(reloaded_after_failed.status, TaskStatus::Queued);

    // Per `iter1-run-orchestration` ("no new run starts until a message is queued")
    // and `iter1-demo-e2e` ("the task is `rate_limited`, and a new message starts a run
    // that continues the work"), queueing a new message on a `rate_limited` task moves
    // it to `queued`.
    crate::task_events::set_status_for_test(&pool, task.id, TaskStatus::RateLimited).await;
    queue_message(&pool, task.id, author, vec![]).await.unwrap();
    let reloaded_after_rate_limited = get_task(&pool, task.id).await.unwrap().unwrap();
    assert_eq!(reloaded_after_rate_limited.status, TaskStatus::Queued);

    // If `tasks.number` and `tasks.key` disagree in the row, `get_task` returns an error
    // rather than silently returning inconsistent data.
    sqlx::query("UPDATE tasks SET number = 99 WHERE id = $1")
        .bind(task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let mismatched = get_task(&pool, task.id).await;
    assert!(matches!(mismatched, Err(DbError::InvalidData(_))));
}

#[tokio::test]
async fn database_check_constraints_reject_invalid_project_keys_task_statuses_and_duplicate_active_runs()
 {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    // Invalid project keys `df` and `D` rejected by DB check constraint
    for bad_key in ["df", "D"] {
        let res = sqlx::query(
                "INSERT INTO projects (id, key, name, repo_url, image) VALUES ($1, $2, 'Bad', 'https://example.test/r.git', 'img:latest')",
            )
            .bind(Uuid::now_v7())
            .bind(bad_key)
            .execute(&pool)
            .await;
        assert!(
            res.is_err(),
            "DB should reject invalid project key `{bad_key}`"
        );
    }

    let project_key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &project_key, "Linus")
        .await
        .unwrap();
    let (task, _) = create_task(
        &pool,
        NewTask {
            project_id,
            persona_id,
            title: Some("Check constraints".into()),
            description: String::new(),
            issue_number: None,
            created_by: Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap();

    // Invalid task status rejected by DB check constraint
    let bad_status = sqlx::query("UPDATE tasks SET status = 'bogus_status' WHERE id = $1")
        .bind(task.id.as_uuid())
        .execute(&pool)
        .await;
    assert!(bad_status.is_err(), "DB should reject invalid task status");

    // Partial unique index: at most one active run per task
    sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, 1, 'running')")
        .bind(Uuid::now_v7())
        .bind(task.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let second_active =
        sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, 2, 'pending')")
            .bind(Uuid::now_v7())
            .bind(task.id.as_uuid())
            .execute(&pool)
            .await;
    assert!(
        second_active.is_err(),
        "partial unique index should reject second active run on same task"
    );
}
