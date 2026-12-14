//! Tests of the assignment prompt, task titles and renaming.

use super::*;
use crate::notify::Notifier;
use std::time::Duration;

#[test]
fn assignment_prompt_hides_only_the_title_instruction() {
    let blocks = format_assignment_prompt(None, "desc");
    assert_eq!(blocks.len(), 2);
    assert!(!blocks[0].hidden);
    assert_eq!(block_text(&blocks[0]), "desc");
    assert!(blocks[1].hidden);
    assert!(block_text(&blocks[1]).contains("set_task_title"));

    let blocks = format_assignment_prompt(Some("T"), "desc");
    assert!(blocks.iter().all(|b| !b.hidden));
    assert_eq!(blocks.len(), 1);

    let blocks = format_assignment_prompt(None, "");
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0].hidden);
}

#[test]
fn content_block_without_hidden_key_reads_as_visible() {
    let block: ContentBlock =
        serde_json::from_value(serde_json::json!({"text": {"text": "x"}})).unwrap();
    assert!(!block.hidden);
    let json = serde_json::to_value(format_assignment_prompt(None, "d")).unwrap();
    assert_eq!(json[1]["hidden"], true);
}

#[tokio::test]
async fn task_without_title_gets_a_placeholder_and_asks_for_a_title() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();

    let (task, msg) = create_task(&pool, new_task(project_id, persona_id, None))
        .await
        .unwrap();

    assert_eq!(task.title, "The nightly backup job sometimes runs twice.");
    assert_eq!(task.title_source, TitleSource::Placeholder);
    let text = prompt_text(&msg);
    assert!(text.contains("The nightly backup job sometimes runs twice. It started"));
    assert!(text.contains("set_task_title"));
}

#[tokio::test]
async fn task_with_title_keeps_it_and_the_old_prompt() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();

    let (task, msg) = create_task(&pool, new_task(project_id, persona_id, Some("Fix backups")))
        .await
        .unwrap();

    assert_eq!(task.title, "Fix backups");
    assert_eq!(task.title_source, TitleSource::User);
    let text = prompt_text(&msg);
    assert!(text.starts_with("# Fix backups\n\n"));
    assert!(!text.contains("set_task_title"));
    assert_eq!(get_task(&pool, task.id).await.unwrap().unwrap(), task);
}

#[tokio::test]
async fn title_precedence_holds_for_every_source_pair() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();

    for current in TitleSource::ALL {
        for new in TitleSource::ALL {
            let (task, _) = create_task(&pool, new_task(project_id, persona_id, None))
                .await
                .unwrap();
            sqlx::query("UPDATE tasks SET title = 'current', title_source = $2 WHERE id = $1")
                .bind(task.id.as_uuid())
                .bind(current.as_str())
                .execute(&pool)
                .await
                .unwrap();

            let changed = set_task_title(&pool, task.id, "new", *new).await.unwrap();

            let stored = get_task(&pool, task.id).await.unwrap().unwrap();
            assert_eq!(changed, new.may_replace(*current), "{new} over {current}");
            if changed {
                assert_eq!((stored.title.as_str(), stored.title_source), ("new", *new));
            } else {
                assert_eq!(
                    (stored.title.as_str(), stored.title_source),
                    ("current", *current)
                );
            }
        }
    }
}

#[tokio::test]
async fn agent_title_is_sanitized_and_empty_is_rejected() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let (task, _) = create_task(&pool, new_task(project_id, persona_id, None))
        .await
        .unwrap();

    assert!(
        set_task_title(&pool, task.id, " \n ", TitleSource::Agent)
            .await
            .is_err()
    );
    set_task_title(
        &pool,
        task.id,
        "Fix login\n\nand logout",
        TitleSource::Agent,
    )
    .await
    .unwrap();

    let stored = get_task(&pool, task.id).await.unwrap().unwrap();
    assert_eq!(stored.title, "Fix login and logout");
}

#[tokio::test]
async fn rename_rejects_a_title_over_the_limit() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let (task, _) = create_task(&pool, new_task(project_id, persona_id, Some("Keep")))
        .await
        .unwrap();

    let long = "x".repeat(TITLE_MAX_CHARS + 1);
    let result = rename_task(
        &pool,
        task.id,
        Principal::human(UserId::new(), "Ada"),
        &long,
    )
    .await;

    assert!(matches!(result, Err(DbError::InvalidData(_))));
    assert_eq!(
        get_task(&pool, task.id).await.unwrap().unwrap().title,
        "Keep"
    );
}

#[tokio::test]
async fn rename_locks_the_title_and_is_audited() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let key: ProjectKey = "DF".parse().unwrap();
    let (project_id, persona_id) = seed_project_and_persona(&pool, &key, "Linus")
        .await
        .unwrap();
    let (task, _) = create_task(&pool, new_task(project_id, persona_id, None))
        .await
        .unwrap();
    let notifier = Notifier::start(&pool).await.unwrap();
    let mut events = notifier.subscribe();

    rename_task(
        &pool,
        task.id,
        Principal::human(UserId::new(), "Ada"),
        "Stop duplicate nightly backups",
    )
    .await
    .unwrap();
    let agent_changed = set_task_title(&pool, task.id, "Agent title", TitleSource::Agent)
        .await
        .unwrap();

    let stored = get_task(&pool, task.id).await.unwrap().unwrap();
    assert_eq!(stored.title, "Stop duplicate nightly backups");
    assert_eq!(stored.title_source, TitleSource::User);
    assert!(!agent_changed);
    let (action, details): (String, serde_json::Value) = sqlx::query_as(
        "SELECT action, details FROM audit_log WHERE resource_id = $1 AND action = 'task.rename'",
    )
    .bind(task.id.to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(action, "task.rename");
    assert_eq!(
        details["old_title"],
        "The nightly backup job sometimes runs twice."
    );
    assert_eq!(details["new_title"], "Stop duplicate nightly backups");
    let changed = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(changed, Notification::TaskChanged { task_id: task.id });
}
