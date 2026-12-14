//! Tests of claiming, editing and removing queued messages.

use super::*;
use crate::notify::Notifier;
use std::time::Duration;

#[tokio::test]
async fn claim_marks_held_back_messages_forwarded_once_in_queue_order() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, first) = task_with_queued_message(&pool).await;
    let second = queue_message(&pool, task.id, human(), text("second"))
        .await
        .unwrap();

    let claimed = claim_held_back_messages(&pool, task.id).await.unwrap();
    let ids: Vec<_> = claimed.iter().map(|m| m.id).collect();
    let again = claim_held_back_messages(&pool, task.id).await.unwrap();

    assert_eq!(ids, vec![first.id, second.id]);
    assert!(claimed.iter().all(|m| m.forwarded_at.is_some()));
    assert!(again.is_empty());
    // Forwarded messages stay undelivered until their event is persisted.
    assert_eq!(
        list_undelivered_messages(&pool, task.id)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn claim_skips_delivered_messages() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, msg) = task_with_queued_message(&pool).await;
    mark_prompt_delivered(&pool, task.id, msg.id, insert_run(&pool, task.id).await)
        .await
        .unwrap();

    assert!(
        claim_held_back_messages(&pool, task.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn message_undelivered_before_the_migration_is_not_editable() {
    let pool = df_test_postgres::empty_pool().await;
    // The migration that added `forwarded_at` is the one the messages predate.
    let versions: Vec<_> = crate::MIGRATOR.iter().collect();
    let at = versions
        .iter()
        .position(|m| m.description.contains("forwarded at"))
        .unwrap();
    let before = versions[at - 1].version;
    crate::MIGRATOR.run_to(before, &pool).await.unwrap();
    let (task, msg) = task_with_queued_message_pre_migration(&pool).await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let err = edit_queued_message(&pool, task, msg, "new", human()).await;
    assert!(matches!(err, Err(DbError::Conflict(_))));
}

/// Same as [`task_with_queued_message`] for a schema without `forwarded_at`.
async fn task_with_queued_message_pre_migration(pool: &PgPool) -> (TaskId, PromptId) {
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(pool, &key, "Linus").await.unwrap();
    // Plain SQL: `create_task` and `queue_message` use columns that newer migrations added.
    let task = TaskId::new();
    sqlx::query(
        "INSERT INTO tasks (id, project_id, number, key, title, title_source, persona_id)
         VALUES ($1, $2, 1, 'DF-1', 'T', 'user', $3)",
    )
    .bind(task.as_uuid())
    .bind(project_id.as_uuid())
    .bind(persona_id.as_uuid())
    .execute(pool)
    .await
    .unwrap();
    let msg = PromptId::new();
    sqlx::query("INSERT INTO task_messages (id, task_id, author, content) VALUES ($1, $2, $3, $4)")
        .bind(msg.as_uuid())
        .bind(task.as_uuid())
        .bind(serde_json::to_value(human()).unwrap())
        .bind(serde_json::to_value(text("old")).unwrap())
        .execute(pool)
        .await
        .unwrap();
    (task, msg)
}

#[tokio::test]
async fn edit_replaces_text_keeps_id_and_audits() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, msg) = task_with_queued_message(&pool).await;
    let notifier = Notifier::start(&pool).await.unwrap();
    let mut events = notifier.subscribe();

    edit_queued_message(&pool, task.id, msg.id, "also check logout", human())
        .await
        .unwrap();

    let stored = list_undelivered_messages(&pool, task.id).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, msg.id);
    assert_eq!(stored[0].queued_at, msg.queued_at);
    assert_eq!(prompt_text(&stored[0]), "also check logout");
    assert_eq!(audit_count(&pool, "message.edit").await, 1);
    let details: serde_json::Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'message.edit'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(details["old_text"], "first");
    assert_eq!(details["new_text"], "also check logout");
    let changed = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        changed,
        Notification::TaskMessageChanged { task_id: task.id }
    );
}

#[tokio::test]
async fn edit_and_remove_are_refused_after_forwarding() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, msg) = task_with_queued_message(&pool).await;
    claim_held_back_messages(&pool, task.id).await.unwrap();

    let edit = edit_queued_message(&pool, task.id, msg.id, "late", human()).await;
    let remove = remove_queued_message(&pool, task.id, msg.id, human()).await;

    assert!(matches!(edit, Err(DbError::Conflict(_))));
    assert!(matches!(remove, Err(DbError::Conflict(_))));
    let stored = list_undelivered_messages(&pool, task.id).await.unwrap();
    assert_eq!(prompt_text(&stored[0]), "first");
    assert_eq!(audit_count(&pool, "message.edit").await, 0);
}

#[tokio::test]
async fn empty_edit_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, msg) = task_with_queued_message(&pool).await;

    let err = edit_queued_message(&pool, task.id, msg.id, "  \n ", human()).await;

    assert!(matches!(err, Err(DbError::InvalidData(_))));
    let stored = list_undelivered_messages(&pool, task.id).await.unwrap();
    assert_eq!(prompt_text(&stored[0]), "first");
}

#[tokio::test]
async fn assignment_prompt_cannot_be_removed() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let (task, assignment) = create_task(&pool, new_task(project_id, persona_id, Some("T")))
        .await
        .unwrap();

    let err = remove_queued_message(&pool, task.id, assignment.id, human()).await;

    assert!(matches!(err, Err(DbError::Conflict(_))));
    assert_eq!(
        list_undelivered_messages(&pool, task.id)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn remove_deletes_the_message_and_audits() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, msg) = task_with_queued_message(&pool).await;
    queue_message(&pool, task.id, human(), text("second"))
        .await
        .unwrap();

    remove_queued_message(&pool, task.id, msg.id, human())
        .await
        .unwrap();

    let left = list_undelivered_messages(&pool, task.id).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(prompt_text(&left[0]), "second");
    assert_eq!(audit_count(&pool, "message.remove").await, 1);
    // Other messages still queued.
    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Queued);
}

#[tokio::test]
async fn removing_the_last_message_returns_the_task_to_waiting() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, msg) = task_with_queued_message(&pool).await;
    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Queued);

    remove_queued_message(&pool, task.id, msg.id, human())
        .await
        .unwrap();

    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Waiting);
}

#[tokio::test]
async fn removing_a_message_while_another_is_queued_keeps_the_task_queued() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let (task, msg) = task_with_queued_message(&pool).await;
    // A concurrent `queue_message`: it holds the task row lock, its message not committed yet.
    let mut queueing = pool.begin().await.unwrap();
    sqlx::query("UPDATE tasks SET updated_at = now() WHERE id = $1")
        .bind(task.id.as_uuid())
        .execute(&mut *queueing)
        .await
        .unwrap();
    sqlx::query("INSERT INTO task_messages (id, task_id, author, content) VALUES ($1, $2, $3, $4)")
        .bind(PromptId::new().as_uuid())
        .bind(task.id.as_uuid())
        .bind(serde_json::to_value(human()).unwrap())
        .bind(serde_json::to_value(text("second")).unwrap())
        .execute(&mut *queueing)
        .await
        .unwrap();

    let remove = tokio::spawn({
        let pool = pool.clone();
        async move { remove_queued_message(&pool, task.id, msg.id, human()).await }
    });
    // Wait until the removal waits for the row lock, then let the queueing commit.
    df_test_postgres::wait_for_lock_wait(&pool).await;
    queueing.commit().await.unwrap();
    remove.await.unwrap().unwrap();

    assert_eq!(status_of(&pool, task.id).await, TaskStatus::Queued);
}

#[tokio::test]
async fn sql_and_rust_agree_on_which_messages_are_editable() {
    // Edit and remove each get fresh rows, so they cannot interfere.
    for remove in [false, true] {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let (task, held) = task_with_queued_message(&pool).await;
        let forwarded = queue_message(&pool, task.id, human(), text("forwarded"))
            .await
            .unwrap();
        sqlx::query("UPDATE task_messages SET forwarded_at = now() WHERE id = $1")
            .bind(forwarded.id.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        let delivered = queue_message(&pool, task.id, human(), text("delivered"))
            .await
            .unwrap();
        let run = insert_run(&pool, task.id).await;
        mark_prompt_delivered(&pool, task.id, delivered.id, run)
            .await
            .unwrap();
        let system = queue_message(&pool, task.id, Principal::system("x"), text("system"))
            .await
            .unwrap();

        for (message, editable) in [
            (held, true),
            (forwarded, false),
            (delivered, false),
            (system, false),
        ] {
            let row: TaskMessageRow = sqlx::query_as!(
                MessageRecord,
                r#"SELECT id, task_id, author, content, queued_at, delivered_run_id,
                              delivered_at, forwarded_at, forge_event
                       FROM task_messages WHERE id = $1"#,
                message.id.as_uuid()
            )
            .fetch_one(&pool)
            .await
            .unwrap()
            .try_into()
            .unwrap();
            assert_eq!(row.is_editable(), editable, "rust: {row:?}");
            let result = if remove {
                remove_queued_message(&pool, task.id, message.id, human()).await
            } else {
                edit_queued_message(&pool, task.id, message.id, "x", human()).await
            };
            assert_eq!(
                result.is_ok(),
                editable,
                "sql (remove: {remove}): {message:?}"
            );
        }
    }
}
