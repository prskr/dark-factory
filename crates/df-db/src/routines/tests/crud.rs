//! Tests of creating, editing, listing and deleting routines and of their audit entries.

use super::*;

#[tokio::test]
async fn a_new_routine_is_enabled_and_its_next_firing_is_the_first_schedule_time() {
    let env = env().await;
    let id = env
        .nightly("Nightly deps", ts("2026-11-03T10:00:00Z"))
        .await;

    let routine = env.routine_row(id).await;

    assert!(routine.input.enabled);
    assert_eq!(routine.next_fire_at, Some(ts("2026-11-04T01:00:00Z")));
    assert_eq!(routine.persona_name, "CEO");
    assert_eq!(routine.last_outcome, None);
}

#[tokio::test]
async fn a_duplicate_name_in_a_project_is_a_conflict() {
    let env = env().await;
    let now = ts("2026-11-03T10:00:00Z");
    env.nightly("Nightly deps", now).await;

    let again = create(
        &env.pool,
        env.actor(),
        env.project,
        &env.input("Nightly deps", "0 2 * * *", "UTC"),
        now,
    )
    .await;

    assert!(matches!(again, Err(DbError::Conflict(_))), "{again:?}");
    assert_eq!(list(&env.pool, None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_same_name_may_exist_in_another_project() {
    let env = env().await;
    let now = ts("2026-11-03T10:00:00Z");
    env.nightly("Nightly deps", now).await;
    let other: ProjectKey = "OPS".parse().unwrap();
    let (ops, persona) = seed_project_and_persona(&env.pool, &other, "Grace")
        .await
        .unwrap();
    let mut input = env.input("Nightly deps", "0 2 * * *", "UTC");
    input.persona_id = persona;

    create(&env.pool, env.actor(), ops, &input, now)
        .await
        .unwrap();

    assert_eq!(list(&env.pool, None).await.unwrap().len(), 2);
}

#[tokio::test]
async fn the_database_rejects_an_empty_prompt_and_a_duplicate_name() {
    let env = env().await;
    let insert = |id: Uuid, prompt: &'static str| {
        let pool = env.pool.clone();
        let (project, persona) = (env.project.as_uuid(), env.persona.as_uuid());
        async move {
            sqlx::query(
                "INSERT INTO routines (id, project_id, name, persona_id, prompt, schedule)
                 VALUES ($1, $2, 'Same', $3, $4, '0 2 * * *')",
            )
            .bind(id)
            .bind(project)
            .bind(persona)
            .bind(prompt)
            .execute(&pool)
            .await
        }
    };

    assert!(insert(Uuid::now_v7(), "").await.is_err(), "empty prompt");
    insert(Uuid::now_v7(), "x").await.unwrap();
    assert!(insert(Uuid::now_v7(), "x").await.is_err(), "duplicate name");
}

#[tokio::test]
async fn a_schedule_edit_recomputes_the_next_firing_from_now() {
    let env = env().await;
    let created = ts("2026-11-03T12:00:00Z");
    let id = env
        .routine("Nightly deps", "0 2 * * *", "UTC", created)
        .await;
    assert_eq!(
        env.routine_row(id).await.next_fire_at,
        Some(ts("2026-11-04T02:00:00Z"))
    );

    let edited = env.input("Nightly deps", "0 3 * * *", "UTC");
    update(
        &env.pool,
        env.actor(),
        id,
        &edited,
        ts("2026-11-04T01:00:00Z"),
    )
    .await
    .unwrap();

    assert_eq!(
        env.routine_row(id).await.next_fire_at,
        Some(ts("2026-11-04T03:00:00Z"))
    );
}

#[tokio::test]
async fn an_edit_without_schedule_change_keeps_the_next_firing() {
    let env = env().await;
    let id = env
        .nightly("Nightly deps", ts("2026-11-03T10:00:00Z"))
        .await;
    let mut edited = env.input("Nightly deps", "0 2 * * *", "Europe/Berlin");
    edited.prompt = "New prompt".into();

    update(
        &env.pool,
        env.actor(),
        id,
        &edited,
        ts("2026-11-04T00:30:00Z"),
    )
    .await
    .unwrap();

    let routine = env.routine_row(id).await;
    assert_eq!(routine.next_fire_at, Some(ts("2026-11-04T01:00:00Z")));
    assert_eq!(routine.input.prompt, "New prompt");
}

#[tokio::test]
async fn disabling_clears_the_next_firing_and_enabling_computes_it_again() {
    let env = env().await;
    let id = env
        .nightly("Nightly deps", ts("2026-11-03T10:00:00Z"))
        .await;
    let mut input = env.input("Nightly deps", "0 2 * * *", "Europe/Berlin");

    input.enabled = false;
    update(
        &env.pool,
        env.actor(),
        id,
        &input,
        ts("2026-11-03T11:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(env.routine_row(id).await.next_fire_at, None);

    input.enabled = true;
    update(
        &env.pool,
        env.actor(),
        id,
        &input,
        ts("2026-11-03T12:00:00Z"),
    )
    .await
    .unwrap();
    assert_eq!(
        env.routine_row(id).await.next_fire_at,
        Some(ts("2026-11-04T01:00:00Z"))
    );
}

#[tokio::test]
async fn switching_a_routine_off_keeps_an_edit_saved_after_the_page_was_loaded() {
    let env = env().await;
    let id = env
        .nightly("Nightly deps", ts("2026-11-03T10:00:00Z"))
        .await;
    let mut edited = env.input("Nightly deps", "0 2 * * *", "Europe/Berlin");
    edited.prompt = "Check the lockfile.".into();
    update(
        &env.pool,
        env.actor(),
        id,
        &edited,
        ts("2026-11-03T11:00:00Z"),
    )
    .await
    .unwrap();

    set_enabled(
        &env.pool,
        env.actor(),
        id,
        false,
        ts("2026-11-03T12:00:00Z"),
    )
    .await
    .unwrap();

    let routine = env.routine_row(id).await;
    assert!(!routine.input.enabled);
    assert_eq!(routine.next_fire_at, None);
    assert_eq!(routine.input.prompt, "Check the lockfile.");
    let audit = env.audit("routine.update").await;
    assert_eq!(audit[1]["before"]["enabled"], true);
    assert_eq!(audit[1]["after"]["enabled"], false);
    assert_eq!(audit[1]["after"]["prompt"], "Check the lockfile.");
}

#[tokio::test]
async fn create_update_and_delete_are_audited_with_before_and_after_values() {
    let env = env().await;
    let id = env
        .nightly("Nightly deps", ts("2026-11-03T10:00:00Z"))
        .await;
    let mut edited = env.input("Nightly deps", "0 2 * * *", "Europe/Berlin");
    edited.prompt = "Check the lockfile.".into();
    update(
        &env.pool,
        env.actor(),
        id,
        &edited,
        ts("2026-11-03T11:00:00Z"),
    )
    .await
    .unwrap();
    delete(&env.pool, env.actor(), id).await.unwrap();

    let created = env.audit("routine.create").await;
    let updated = env.audit("routine.update").await;
    let deleted = env.audit("routine.delete").await;

    assert_eq!(created[0]["before"], Value::Null);
    assert_eq!(created[0]["after"]["prompt"], "Check the dependencies.");
    assert_eq!(created[0]["project"], "DF");
    assert_eq!(updated[0]["before"]["prompt"], "Check the dependencies.");
    assert_eq!(updated[0]["after"]["prompt"], "Check the lockfile.");
    assert_eq!(deleted[0]["before"]["name"], "Nightly deps");
    assert_eq!(deleted[0]["after"], Value::Null);
    assert!(updated[0]["after"].get("next_fire_at").is_none());
}

#[tokio::test]
async fn deleting_a_routine_leaves_the_tasks_it_created_unchanged() {
    let env = env().await;
    let now = ts("2026-11-04T01:00:00Z");
    let id = env
        .nightly("Nightly deps", ts("2026-11-03T10:00:00Z"))
        .await;
    let firing = run_now(&env.pool, id, env.actor(), now).await.unwrap();
    let FireResult::Fired { task, .. } = firing.result else {
        panic!("expected a firing");
    };

    delete(&env.pool, env.actor(), id).await.unwrap();

    assert!(get(&env.pool, id).await.unwrap().is_none());
    let (title, created_by): (String, Value) =
        sqlx::query_as("SELECT title, created_by FROM tasks WHERE key = $1")
            .bind(task.to_string())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(title, "Nightly deps 2026-11-04");
    assert_eq!(created_by["kind"], "routine");
}

#[tokio::test]
async fn the_list_can_be_filtered_by_project() {
    let env = env().await;
    let now = ts("2026-11-03T10:00:00Z");
    env.nightly("Nightly deps", now).await;
    let other: ProjectKey = "OPS".parse().unwrap();
    let (ops, persona) = seed_project_and_persona(&env.pool, &other, "Grace")
        .await
        .unwrap();
    let mut input = env.input("Weekly report", "0 8 * * 1", "UTC");
    input.persona_id = persona;
    create(&env.pool, env.actor(), ops, &input, now)
        .await
        .unwrap();

    let all = list(&env.pool, None).await.unwrap();
    let only_ops = list(&env.pool, Some(ops)).await.unwrap();

    assert_eq!(all.len(), 2);
    assert_eq!(only_ops.len(), 1);
    assert_eq!(only_ops[0].input.name, "Weekly report");
    assert_eq!(only_ops[0].project_key.as_str(), "OPS");
}
