//! Tests of Run now.

use super::*;

const T0: &str = "2026-11-03T10:00:00Z";

#[tokio::test]
async fn run_now_on_a_disabled_routine_creates_a_task_and_leaves_it_disabled() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;
    let mut input = env.input("Nightly deps", "0 2 * * *", "Europe/Berlin");
    input.enabled = false;
    update(&env.pool, env.actor(), id, &input, ts(T0))
        .await
        .unwrap();

    let firing = run_now(&env.pool, id, env.actor(), ts("2026-11-03T12:00:00Z"))
        .await
        .unwrap();

    let FireResult::Fired { outcome, task } = firing.result else {
        panic!("expected a firing");
    };
    assert_eq!(outcome, Outcome::Created);
    let created = env.task(&task).await;
    assert_eq!(created.title, "Nightly deps 2026-11-03");
    let routine = env.routine_row(id).await;
    assert!(!routine.input.enabled);
    assert_eq!(routine.next_fire_at, None);
    assert_eq!(routine.last_task_id, Some(created.id));
}

#[tokio::test]
async fn run_now_logs_the_firing_with_routine_project_outcome_and_task() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;
    let (logs, _guard) = df_telemetry::testing::capture("info");

    run_now(&env.pool, id, env.actor(), ts("2026-11-03T12:00:00Z"))
        .await
        .unwrap();

    let captured = logs.text();
    let line = captured
        .lines()
        .find(|line| line.contains("routine fired"))
        .unwrap_or_else(|| panic!("no firing logged: {captured}"));
    for field in [
        "\"outcome\":\"created\"",
        "\"project\":\"DF\"",
        &format!("\"routine_id\":\"{id}\""),
        "\"task\":\"DF-1\"",
    ] {
        assert!(line.contains(field), "{field}: {line}");
    }
}

#[tokio::test]
async fn a_name_of_the_full_length_keeps_the_date_at_the_end_of_the_title() {
    let env = env().await;
    let name = "N".repeat(80);
    let id = env.nightly(&name, ts(T0)).await;

    let firing = run_now(&env.pool, id, env.actor(), ts("2026-11-03T12:00:00Z"))
        .await
        .unwrap();

    let FireResult::Fired { task, .. } = firing.result else {
        panic!("expected a firing");
    };
    let title = env.task(&task).await.title;
    assert!(title.ends_with(" 2026-11-03"), "{title}");
    assert!(title.chars().count() <= 80, "{title}");
}

#[tokio::test]
async fn run_now_on_an_enabled_routine_keeps_its_next_firing() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;

    run_now(&env.pool, id, env.actor(), ts("2026-11-03T12:00:00Z"))
        .await
        .unwrap();

    let routine = env.routine_row(id).await;
    assert_eq!(routine.next_fire_at, Some(ts("2026-11-04T01:00:00Z")));
    assert_eq!(routine.last_outcome, Some(Outcome::Created));
}

#[tokio::test]
async fn run_now_while_the_last_task_is_open_is_skipped_and_audited_with_that_outcome() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;
    let first = run_now(&env.pool, id, env.actor(), ts("2026-11-03T12:00:00Z"))
        .await
        .unwrap();
    let FireResult::Fired { task: open, .. } = first.result else {
        panic!("expected a firing");
    };
    let task = env.task(&open).await;
    env.set_status(task.id, TaskStatus::Running).await;

    let second = run_now(&env.pool, id, env.actor(), ts("2026-11-03T13:00:00Z"))
        .await
        .unwrap();

    assert_eq!(
        second.result,
        FireResult::Fired {
            outcome: Outcome::Skipped,
            task: open.clone()
        }
    );
    assert_eq!(env.task_count().await, 1);
    let audit = env.audit("routine.run_now").await;
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[1]["outcome"], "skipped");
    assert_eq!(audit[1]["task"], open.to_string());
    assert_eq!(audit[0]["outcome"], "created");
}
