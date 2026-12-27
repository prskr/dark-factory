//! Tests of the task queries, one file per topic, and the fixtures they share (also used by the
//! webhook tests).

use df_core::UserId;
use df_core::task_transition::TaskEvent;
use jiff::SignedDuration;

use super::*;

mod branch;
mod cancel_tree;
mod close_tree;
mod closed_at;
mod creation;
mod delivery;
mod dependency;
mod interrupt;
mod message_edits;
mod pr_sync;
mod read_only;
mod read_only_migrations;
mod retention_migration;
mod stall;
mod status_changes;
mod stop;
mod stop_ordering;
mod title;
mod title_job;
mod transactions;
mod tree;

fn prompt_text(msg: &TaskMessageRow) -> String {
    msg.content
        .iter()
        .map(block_text)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn block_text(block: &ContentBlock) -> &str {
    match &block.kind {
        Some(content_block::Kind::Text(t)) => &t.text,
        _ => "",
    }
}

/// A `RunEnded` event that reports `run_id` as completed.
pub(crate) fn completed_run_ended(run_id: RunId) -> TaskEvent {
    TaskEvent::RunEnded(df_core::task_transition::RunEnded {
        run_id,
        outcome: df_core::RunOutcome::Completed,
        detail: String::new(),
        retry_after: None,
        task_branch_pushed: false,
        stop_requested_at: None,
        max_auto_resumes: 3,
        resume_backoff: SignedDuration::from_mins(2),
        now: Timestamp::now(),
    })
}

/// A `RunEnded` event that reports `run_id` as failed.
pub(crate) fn failed_run_ended(run_id: RunId) -> TaskEvent {
    TaskEvent::RunEnded(df_core::task_transition::RunEnded {
        run_id,
        outcome: df_core::RunOutcome::Failed,
        detail: "boom".to_string(),
        retry_after: None,
        task_branch_pushed: false,
        stop_requested_at: None,
        max_auto_resumes: 3,
        resume_backoff: SignedDuration::from_mins(2),
        now: Timestamp::now(),
    })
}

/// The `task.child_ended` messages queued on `task`, as plain text.
pub(crate) async fn child_ended_messages(pool: &PgPool, task: TaskId) -> Vec<String> {
    system_messages(pool, task, "task.child_ended").await
}

/// The undelivered messages of the system principal `reason` queued on `task`, as plain text.
pub(crate) async fn system_messages(pool: &PgPool, task: TaskId, reason: &str) -> Vec<String> {
    list_undelivered_messages(pool, task)
        .await
        .unwrap()
        .into_iter()
        .filter(|m| m.author == Principal::system(reason))
        .map(|m| plain_text(serde_json::to_value(&m.content).unwrap()).unwrap())
        .collect()
}

pub(crate) async fn seed_project_and_persona(
    pool: &PgPool,
    project_key: &ProjectKey,
    persona_name: &str,
) -> Result<(ProjectId, PersonaId), DbError> {
    let project_id = ProjectId::new();
    let persona_id = PersonaId::new();

    sqlx::query(
        r"
            INSERT INTO projects (id, key, name, repo_url, image, base_branch)
            VALUES ($1, $2, $3, $4, $5, 'main')
            ",
    )
    .bind(project_id.as_uuid())
    .bind(project_key.as_str())
    .bind(format!("Project {project_key}"))
    .bind("https://forge.example.test/prskr/dark-factory.git")
    .bind("harbor.example.test/df/project:latest")
    .execute(pool)
    .await?;

    // Tests against an older schema (`message_undelivered_before_the_migration_is_not_editable`)
    // have no model providers yet; their personas need a harness credential to be migrated.
    let has_providers: bool =
        sqlx::query_scalar("SELECT to_regclass('model_providers') IS NOT NULL")
            .fetch_one(pool)
            .await?;
    if has_providers {
        crate::model_providers::tests::seed_provider(pool).await;
    }
    let (provider_column, provider_value) = if has_providers {
        (
            ", model, model_provider_id",
            ", 'test-model', (SELECT id FROM model_providers LIMIT 1)",
        )
    } else {
        sqlx::query(
            "INSERT INTO credential_refs (id, name, secret_name, secret_key) \
             VALUES ($1, 'old', 'claude', 'token') ON CONFLICT (name) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .execute(pool)
        .await?;
        (
            ", model, harness_credential_id",
            ", 'test-model', (SELECT id FROM credential_refs WHERE name = 'old')",
        )
    };
    // The migration tests seed a schema from before the persona identity.
    let has_identity: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.columns
                        WHERE table_name = 'personas' AND column_name = 'handle')",
    )
    .fetch_one(pool)
    .await?;
    let (name_columns, name_values) = if has_identity {
        (
            "display_name, handle, commit_email",
            "$2, replace(lower($2), ' ', '-'), replace(lower($2), ' ', '-') || '@example.org'",
        )
    } else {
        ("name", "$2")
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO personas (id, {name_columns}, system_prompt, harness{provider_column}) \
         VALUES ($1, {name_values}, $3, 'claude-code'{provider_value})"
    )))
    .bind(persona_id.as_uuid())
    .bind(persona_name)
    .bind("You are Linus, a careful software engineer.")
    .execute(pool)
    .await?;

    Ok((project_id, persona_id))
}

pub(crate) fn new_task(
    project_id: ProjectId,
    persona_id: PersonaId,
    title: Option<&str>,
) -> NewTask {
    NewTask {
        project_id,
        persona_id,
        title: title.map(str::to_string),
        description: "The nightly backup job sometimes runs twice. It started last week.".into(),
        issue_number: None,
        created_by: Principal::system("test"),
        parent_id: None,
        depends_on: Vec::new(),
    }
}

pub(crate) async fn insert_run(pool: &PgPool, task: TaskId) -> RunId {
    let run_id = RunId::new();
    sqlx::query(
        "INSERT INTO runs (id, task_id, number, state)
             SELECT $1, $2, COALESCE(max(number), 0) + 1, 'succeeded' FROM runs WHERE task_id = $2",
    )
    .bind(run_id.as_uuid())
    .bind(task.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    run_id
}

pub(crate) fn text(t: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::text(t)]
}

pub(crate) fn human() -> Principal {
    Principal::human(UserId::new(), "Ada")
}

/// A `waiting` task with one human message queued (status `queued`).
async fn task_with_queued_message(pool: &PgPool) -> (TaskRow, TaskMessageRow) {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Linus").await.unwrap();
    let (task, assignment) = create_task(pool, new_task(project_id, persona_id, Some("T")))
        .await
        .unwrap();
    mark_prompt_delivered(
        pool,
        task.id,
        assignment.id,
        insert_run(pool, task.id).await,
    )
    .await
    .unwrap();
    crate::task_events::set_status_for_test(pool, task.id, TaskStatus::Waiting).await;
    let msg = queue_message(pool, task.id, human(), text("first"))
        .await
        .unwrap();
    (task, msg)
}

pub(crate) async fn status_of(pool: &PgPool, task: TaskId) -> TaskStatus {
    get_task(pool, task).await.unwrap().unwrap().status
}

pub(crate) async fn audit_count(pool: &PgPool, action: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = $1")
        .bind(action)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A task in `status` with a run in `run_state`; its assignment message is delivered.
pub(crate) async fn task_with_run(pool: &PgPool, status: TaskStatus, run_state: &str) -> TaskRow {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Linus").await.unwrap();
    let (task, assignment) = create_task(pool, new_task(project_id, persona_id, Some("T")))
        .await
        .unwrap();
    let run = insert_run(pool, task.id).await;
    mark_prompt_delivered(pool, task.id, assignment.id, run)
        .await
        .unwrap();
    sqlx::query("UPDATE runs SET state = $2 WHERE id = $1")
        .bind(run.as_uuid())
        .bind(run_state)
        .execute(pool)
        .await
        .unwrap();
    crate::task_events::set_status_for_test(pool, task.id, status).await;
    task
}
