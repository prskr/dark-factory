//! Tests of the scheduled firing: the task it creates, the overlap rule, catch-up and replicas.

use super::*;

const T0: &str = "2026-11-03T10:00:00Z";
const DUE: &str = "2026-11-04T01:00:00Z";

fn fired(firing: &Firing) -> (Outcome, &TaskKey) {
    match &firing.result {
        FireResult::Fired { outcome, task } => (*outcome, task),
        FireResult::Disabled => panic!("expected a firing"),
    }
}

#[tokio::test]
async fn a_due_routine_creates_a_queued_task_and_moves_its_next_firing() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;

    let firings = fire_due(&env.pool, ts(DUE), 10).await.unwrap();

    assert_eq!(firings.len(), 1);
    let (outcome, key) = fired(&firings[0]);
    assert_eq!(outcome, Outcome::Created);
    let task = env.task(key).await;
    assert_eq!(task.title, "Nightly deps 2026-11-04");
    assert_eq!(task.persona_id, env.persona);
    assert_eq!(task.description, "Check the dependencies.");
    assert_eq!(task.parent_id, None);
    assert_eq!(task.status, TaskStatus::Queued);
    assert_eq!(task.created_by, Principal::routine(id, "Nightly deps"));
    let routine = env.routine_row(id).await;
    assert_eq!(routine.next_fire_at, Some(ts("2026-11-05T01:00:00Z")));
    assert_eq!(routine.last_fired_at, Some(ts(DUE)));
    assert_eq!(routine.last_outcome, Some(Outcome::Created));
    assert_eq!(routine.last_task_id, Some(task.id));
}

#[tokio::test]
async fn a_routine_that_is_not_due_does_not_fire() {
    let env = env().await;
    env.nightly("Nightly deps", ts(T0)).await;

    let firings = fire_due(&env.pool, ts("2026-11-04T00:59:59Z"), 10)
        .await
        .unwrap();

    assert!(firings.is_empty());
    assert_eq!(env.task_count().await, 0);
}

#[tokio::test]
async fn a_firing_while_the_last_task_runs_is_skipped_and_keeps_that_task() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;
    let first = fire_due(&env.pool, ts(DUE), 10).await.unwrap();
    let (_, key) = fired(&first[0]);
    let key = key.clone();
    let task = env.task(&key).await;
    env.set_status(task.id, TaskStatus::Running).await;

    let second = fire_due(&env.pool, ts("2026-11-05T01:00:00Z"), 10)
        .await
        .unwrap();

    let (outcome, open) = fired(&second[0]);
    assert_eq!(outcome, Outcome::Skipped);
    assert_eq!(open, &key);
    assert_eq!(env.task_count().await, 1);
    let routine = env.routine_row(id).await;
    assert_eq!(routine.last_outcome, Some(Outcome::Skipped));
    assert_eq!(routine.last_task_id, Some(task.id));
    assert_eq!(routine.next_fire_at, Some(ts("2026-11-06T01:00:00Z")));
}

#[tokio::test]
async fn an_open_status_other_than_running_also_skips_but_in_review_does_not() {
    for (status, skipped) in [
        (TaskStatus::Waiting, true),
        (TaskStatus::Queued, true),
        (TaskStatus::AwaitingDependencies, true),
        (TaskStatus::InReview, false),
        (TaskStatus::Completed, false),
        (TaskStatus::Failed, false),
        (TaskStatus::Cancelled, false),
    ] {
        let env = env().await;
        env.nightly("Nightly deps", ts(T0)).await;
        let first = fire_due(&env.pool, ts(DUE), 10).await.unwrap();
        let (_, key) = fired(&first[0]);
        let task = env.task(key).await;
        env.set_status(task.id, status).await;

        let second = fire_due(&env.pool, ts("2026-11-05T01:00:00Z"), 10)
            .await
            .unwrap();

        let (outcome, _) = fired(&second[0]);
        let expected = if skipped {
            Outcome::Skipped
        } else {
            Outcome::Created
        };
        assert_eq!(outcome, expected, "{status}");
        assert_eq!(
            env.task_count().await,
            if skipped { 1 } else { 2 },
            "{status}"
        );
    }
}

#[tokio::test]
async fn a_disabled_routine_is_not_fired() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;
    let mut input = env.input("Nightly deps", "0 2 * * *", "Europe/Berlin");
    input.enabled = false;
    update(&env.pool, env.actor(), id, &input, ts(T0))
        .await
        .unwrap();

    let firings = fire_due(&env.pool, ts("2026-11-10T00:00:00Z"), 10)
        .await
        .unwrap();

    assert!(firings.is_empty());
    assert_eq!(env.task_count().await, 0);
}

#[tokio::test]
async fn downtime_over_three_hourly_times_creates_one_task_and_the_next_firing_is_the_next_hour() {
    let env = env().await;
    let id = env
        .routine("Hourly", "0 * * * *", "UTC", ts("2026-11-04T01:30:00Z"))
        .await;
    // Due at 02:00, 03:00 and 04:00 while the control plane was down; it starts at 04:30.
    let firings = fire_due(&env.pool, ts("2026-11-04T04:30:00Z"), 10)
        .await
        .unwrap();

    assert_eq!(firings.len(), 1);
    assert_eq!(env.task_count().await, 1);
    assert_eq!(
        env.routine_row(id).await.next_fire_at,
        Some(ts("2026-11-04T05:00:00Z"))
    );
}

#[tokio::test]
async fn two_concurrent_firing_passes_create_exactly_one_task() {
    let env = env().await;
    env.nightly("Nightly deps", ts(T0)).await;

    let (a, b) = tokio::join!(
        fire_due(&env.pool, ts(DUE), 10),
        fire_due(&env.pool, ts(DUE), 10)
    );

    assert_eq!(a.unwrap().len() + b.unwrap().len(), 1);
    assert_eq!(env.task_count().await, 1);
}

#[tokio::test]
async fn a_stored_schedule_that_no_longer_parses_disables_the_routine() {
    let env = env().await;
    let id = env.nightly("Nightly deps", ts(T0)).await;
    sqlx::query("UPDATE routines SET schedule = 'every night' WHERE id = $1")
        .bind(id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();

    let firings = fire_due(&env.pool, ts(DUE), 10).await.unwrap();

    assert_eq!(firings[0].result, FireResult::Disabled);
    let routine = env.routine_row(id).await;
    assert!(!routine.input.enabled);
    assert_eq!(routine.next_fire_at, None);
    assert_eq!(env.task_count().await, 0);
    assert!(fire_due(&env.pool, ts(DUE), 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_firing_committed_before_a_later_one_fails_is_still_logged() {
    let env = env().await;
    env.nightly("Nightly deps", ts(T0)).await;
    env.routine("Broken", "0 3 * * *", "Europe/Berlin", ts(T0))
        .await;
    sqlx::raw_sql(
        "CREATE FUNCTION reject_broken() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN IF NEW.title LIKE 'Broken%' THEN RAISE EXCEPTION 'rejected'; END IF; RETURN NEW; END $$;
         CREATE TRIGGER reject_broken BEFORE INSERT ON tasks
         FOR EACH ROW EXECUTE FUNCTION reject_broken();",
    )
    .execute(&env.pool)
    .await
    .unwrap();
    let (logs, _guard) = df_telemetry::testing::capture("info");

    let result = fire_due(&env.pool, ts("2026-11-04T02:30:00Z"), 10).await;

    assert!(result.is_err());
    let captured = logs.text();
    let line = captured
        .lines()
        .find(|line| line.contains("routine fired"))
        .unwrap_or_else(|| panic!("no firing logged: {captured}"));
    assert!(line.contains("\"task\":\"DF-1\""), "{line}");
}
