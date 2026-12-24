//! The run end of a writable subtask without a pull request (`run-orchestration`, "Subtask
//! without a pull request" and "Recorded pushes decide whether a branch was pushed";
//! `task-delegation`, "Read-only child completes once"), container-backed. The rule itself is
//! tested in `df-core`; these tests cover what `df-db` loads for it: the parent of the task, its
//! branch and the recorded pushes of its runs.

use df_core::{DependencyKind, ExistingBranch, TaskStatus};

use super::*;
use crate::chats::NewChat;
use crate::tasks::tests::child_ended_messages;
use crate::{TaskPlacement, create_task_on};

/// A writable subtask of `parent` on its own `factory/task/<KEY>` branch, with no pull request;
/// its assignment prompt is delivered and its status `running`.
async fn subtask_of(env: &Env, parent: TaskId) -> TaskRow {
    let mut input = new_task_input(env.project_id, env.persona_id, "Look at it");
    input.parent_id = Some(parent);
    let (task, _) = create_task(&env.pool, input).await.unwrap();
    deliver_all(&env.pool, task.id).await;
    set_status(&env.pool, task.id, "running").await;
    task
}

async fn set_status(pool: &PgPool, task: TaskId, status: &str) {
    sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
        .bind(task.as_uuid())
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
}

/// Records a push of `run` as the gateway's `RecordPush` stores it: the verdict of the push and
/// the per-ref verdicts `refs` (ref name, verdict).
async fn record_push(pool: &PgPool, run: RunId, verdict: &str, refs: &[(&str, &str)]) {
    let refs = refs
        .iter()
        .map(|(name, ref_verdict)| {
            serde_json::json!({
                "name": name,
                "old_sha": "0".repeat(40),
                "new_sha": "a".repeat(40),
                "verdict": ref_verdict,
                "reason": "",
            })
        })
        .collect::<Vec<_>>();
    sqlx::query(
        "INSERT INTO git_pushes (push_id, run_id, gateway_pod, refs, verdict)
         VALUES ($1, $2, 'gateway-0', $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(run.as_uuid())
    .bind(serde_json::Value::Array(refs))
    .bind(verdict)
    .execute(pool)
    .await
    .unwrap();
}

/// The `refs/heads/…` name of the branch of `task`.
fn task_ref(task: &TaskRow) -> String {
    format!("refs/heads/{}", task.branch)
}

async fn complete(env: &Env, run: RunId) {
    end_run(&env.pool, &end_with(run, RunOutcome::Completed), &config())
        .await
        .unwrap();
}

// Scenario "Reviewer subtask completes without a push".
#[tokio::test]
async fn a_writable_subtask_without_a_push_is_done_when_its_run_completes() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask_of(&env, env.task.id).await;
    let run = env.insert_run(task.id, 1, "running").await;

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "completed");
    let firsts: (bool, bool) = sqlx::query_as(
        "SELECT first_completed_at IS NOT NULL, first_done_at IS NOT NULL FROM tasks WHERE id = $1",
    )
    .bind(task.id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(firsts, (true, true));
    assert_eq!(pr_sync_jobs(&pool).await, []);
}

// Scenario "Unchanged branch reported as pushed" of "Recorded pushes decide whether a branch was
// pushed": the runtime's report is no evidence of a push, only the recorded pushes count.
#[tokio::test]
async fn a_subtask_whose_unchanged_branch_is_reported_as_pushed_is_still_done() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask_of(&env, env.task.id).await;
    let run = env.insert_run(task.id, 1, "running").await;
    let end = RunEnd {
        task_branch_pushed: true,
        ..end_with(run, RunOutcome::Completed)
    };

    end_run(&env.pool, &end, &config()).await.unwrap();

    assert_eq!(status_of(&pool, task.id).await, "completed");
    assert_eq!(pr_sync_jobs(&pool).await, []);
}

// The recorded pushes decide whether the branch was pushed (`run-orchestration`, "Recorded pushes
// decide whether a branch was pushed", scenarios "Rejected push only", "Subtask pushed in an
// earlier run", "Push without a known result" and "Forge answer lost"): any recorded push of the
// task branch keeps the subtask in review, whatever the verdict of the ref or of the push — a
// refused push can have reached the forge and can leave a pending exception request that a Done
// must not close.
#[tokio::test]
async fn any_recorded_task_branch_push_keeps_the_subtask_in_review() {
    for (case, push_verdict, ref_verdict, other_ref, earlier_run, expected) in [
        (
            "rejected push",
            "rejected",
            "rejected",
            None,
            false,
            "in_review",
        ),
        (
            "forge refused the task branch",
            "upstream-failed",
            "upstream-failed",
            None,
            false,
            "in_review",
        ),
        (
            "forge answer lost",
            "upstream-failed",
            "upstream-failed",
            None,
            false,
            "in_review",
        ),
        (
            "accepted push of an earlier run",
            "accepted",
            "accepted",
            None,
            true,
            "in_review",
        ),
        (
            "forwarding push",
            "forwarding",
            "forwarding",
            None,
            false,
            "in_review",
        ),
        (
            "push marked unknown (the ref stays forwarding)",
            "unknown",
            "forwarding",
            None,
            false,
            "in_review",
        ),
        (
            "task branch accepted, another ref of the push refused",
            "upstream-failed",
            "accepted",
            Some("rejected"),
            false,
            "in_review",
        ),
    ] {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = Env::new(pool.clone()).await;
        let task = subtask_of(&env, env.task.id).await;
        let (push_run, run) = if earlier_run {
            let push_run = env.insert_run(task.id, 1, "succeeded").await;
            (push_run, env.insert_run(task.id, 2, "running").await)
        } else {
            let run = env.insert_run(task.id, 1, "running").await;
            (run, run)
        };
        let task_ref = task_ref(&task);
        let mut refs = vec![(task_ref.as_str(), ref_verdict)];
        if let Some(verdict) = other_ref {
            refs.push(("refs/heads/another", verdict));
        }
        record_push(&env.pool, push_run, push_verdict, &refs).await;

        complete(&env, run).await;

        assert_eq!(status_of(&pool, task.id).await, expected, "{case}");
    }
}

// A refused push can leave a pending `push-check-exception` request behind: the recorded push
// keeps the subtask in review, so the run end closes no request and the request stays pending.
#[tokio::test]
async fn a_rejected_push_keeps_the_subtask_in_review_and_its_exception_request_open() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask_of(&env, env.task.id).await;
    let run = env.insert_run(task.id, 1, "running").await;
    let task_ref = task_ref(&task);
    record_push(&env.pool, run, "rejected", &[(&task_ref, "rejected")]).await;
    sqlx::query(
        "INSERT INTO agent_requests (id, task_id, kind, approval_type, payload, fingerprint)
         VALUES ($1, $2, 'approval', 'push-check-exception', '{}', 'f')",
    )
    .bind(Uuid::now_v7())
    .bind(task.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "in_review");
    let (state, close_reason): (String, Option<String>) =
        sqlx::query_as("SELECT state, close_reason FROM agent_requests WHERE task_id = $1")
            .bind(task.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((state.as_str(), close_reason), ("pending", None));
}

// Scenario "Subtask pushes in the ending run": in review, and a `pr.sync` job that opens its
// pull request is enqueued.
#[tokio::test]
async fn an_accepted_push_of_the_ending_run_keeps_the_subtask_in_review_and_syncs_its_pr() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask_of(&env, env.task.id).await;
    let run = env.insert_run(task.id, 1, "running").await;
    let task_ref = task_ref(&task);
    record_push(&env.pool, run, "accepted", &[(&task_ref, "accepted")]).await;
    let end = RunEnd {
        task_branch_pushed: true,
        ..end_with(run, RunOutcome::Completed)
    };

    end_run(&env.pool, &end, &config()).await.unwrap();

    assert_eq!(status_of(&pool, task.id).await, "in_review");
    assert_eq!(pr_sync_jobs(&pool).await, [(true, true, true)]);
}

// Scenario "Writable subtask of a chat": a chat as parent makes the task top-level.
#[tokio::test]
async fn a_writable_subtask_of_a_chat_goes_to_review() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let (chat, _) = crate::chats::create_chat(
        &env.pool,
        NewChat {
            project_id: env.project_id,
            persona_id: env.persona_id,
            author: Principal::system("test"),
            text: "Plan it".into(),
        },
    )
    .await
    .unwrap();
    let task = subtask_of(&env, chat.id).await;
    let run = env.insert_run(task.id, 1, "running").await;

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "in_review");
}

// Scenario "Delegated task": a parent in another project makes the task top-level.
#[tokio::test]
async fn a_task_whose_parent_is_in_another_project_goes_to_review() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let (other_project, other_persona) =
        seed_project_and_persona(&env.pool, &"OPS".parse().unwrap(), "Reviewer")
            .await
            .unwrap();
    let parent = new_task(&env.pool, other_project, other_persona, "Implement").await;
    let task = subtask_of(&env, parent.id).await;
    let run = env.insert_run(task.id, 1, "running").await;

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "in_review");
}

// Scenario "Top-level task without a push": no parent at all also makes the task top-level.
#[tokio::test]
async fn a_task_without_a_parent_goes_to_review() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = new_task(&env.pool, env.project_id, env.persona_id, "Fix login").await;
    deliver_all(&env.pool, task.id).await;
    set_status(&env.pool, task.id, "running").await;
    let run = env.insert_run(task.id, 1, "running").await;

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "in_review");
}

// Scenario "Subtask on an existing branch": the branch can hold commits of others that no pull
// request shows, so the task stays in review; its recorded push counts as pushed as well.
#[tokio::test]
async fn a_subtask_on_an_existing_branch_goes_to_review() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let mut input = new_task_input(env.project_id, env.persona_id, "Look at it");
    input.parent_id = Some(env.task.id);
    let (task, _) = create_task_on(
        &env.pool,
        input,
        TaskPlacement {
            branch: Some(ExistingBranch::parse("fix/login", "main").unwrap()),
            ..TaskPlacement::default()
        },
    )
    .await
    .unwrap();
    deliver_all(&env.pool, task.id).await;
    set_status(&env.pool, task.id, "running").await;
    let run = env.insert_run(task.id, 1, "running").await;
    record_push(
        &env.pool,
        run,
        "rejected",
        &[("refs/heads/fix/login", "rejected")],
    )
    .await;

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "in_review");
}

// Scenario "Base task of another task": the control plane creates the base task's branch through
// the forge and child pull requests are merged into it there, so no push of its runs records it.
// The merged work still needs a pull request, so the task stays in review and a `pr.sync` job is
// enqueued.
#[tokio::test]
async fn a_subtask_that_is_the_base_task_of_another_task_goes_to_review_and_syncs_its_pr() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask_of(&env, env.task.id).await;
    let mut input = new_task_input(env.project_id, env.persona_id, "Iterate on it");
    input.parent_id = Some(task.id);
    let (_child, _) = create_task_on(
        &env.pool,
        input,
        TaskPlacement {
            base_task: Some(task.key.clone()),
            ..TaskPlacement::default()
        },
    )
    .await
    .unwrap();
    let run = env.insert_run(task.id, 1, "running").await;

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "in_review");
    assert_eq!(pr_sync_jobs(&pool).await, [(false, true, true)]);
}

// Scenario "Writable subtask without a push unblocks a done dependency".
#[tokio::test]
async fn a_done_dependency_of_a_subtask_without_a_push_is_released() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask_of(&env, env.task.id).await;
    let mut input = new_task_input(env.project_id, env.persona_id, "Dependent");
    input.depends_on = vec![df_db::NewDependency {
        key: task.key.clone(),
        kind: DependencyKind::Done,
    }];
    let (dependent, _) = create_task(&env.pool, input).await.unwrap();
    assert_eq!(dependent.status, TaskStatus::AwaitingDependencies);
    let run = env.insert_run(task.id, 1, "running").await;

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "completed");
    assert_eq!(status_of(&pool, dependent.id).await, "queued");
}

// Scenario "Writable child without a push done": the subtask becomes Done in the same transition,
// and the parent receives exactly one `task.child_ended` message for it.
#[tokio::test]
async fn the_parent_of_a_writable_subtask_without_a_push_gets_one_message_with_the_summary() {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let env = Env::new(pool.clone()).await;
    let task = subtask_of(&env, env.task.id).await;
    let run = env.insert_run(task.id, 1, "running").await;
    set_completion_summary(&pool, run, "Looks good")
        .await
        .unwrap();

    complete(&env, run).await;

    assert_eq!(status_of(&pool, task.id).await, "completed");
    let messages = child_ended_messages(&pool, env.task.id).await;
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("completed"), "{messages:?}");
    assert!(messages[0].contains("Looks good"), "{messages:?}");
    assert!(!messages[0].contains("PR: "), "{messages:?}");
}
