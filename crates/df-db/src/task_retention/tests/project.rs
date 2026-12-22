//! Tests of the project retention settings (change `task-retention`, section 7.4): reading the
//! period facts of a project, setting its own period with the grace of a change, the trees due in
//! the next 7 days and the count of the save confirmation (design D3, D8, D10).

use super::*;

/// `Timestamp::now()` truncated to the microsecond precision the database stores.
fn now() -> Timestamp {
    let now = Timestamp::now();
    Timestamp::from_microsecond(now.as_microsecond()).unwrap()
}

/// The `project.update` audit entries of the project, oldest first: (actor, details).
async fn project_audits(pool: &PgPool) -> Vec<(serde_json::Value, serde_json::Value)> {
    sqlx::query_as(
        "SELECT actor, details FROM audit_log WHERE action = 'project.update' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

// Without any period the project has no effective period: retention never deletes its tasks.
#[tokio::test]
async fn without_a_period_there_is_no_effective_period() {
    let env = env().await;

    let facts = project_retention(&env.pool, "DF").await.unwrap();

    assert_eq!(facts.project_days, None);
    assert_eq!(facts.instance_days, 0);
    assert_eq!(facts.effective, None);
}

// The instance period is the effective period unless the project overrides it (design D3).
#[tokio::test]
async fn the_instance_period_is_the_default() {
    let env = env().await;
    env.set_instance_period(180, None).await;

    let facts = project_retention(&env.pool, "DF").await.unwrap();

    assert_eq!(facts.effective, Some((180, PeriodSource::Instance)));
}

// An own period overrides the instance period; "never" opts out (spec "Retention period").
#[tokio::test]
async fn an_own_period_overrides_and_never_opts_out() {
    let env = env().await;
    env.set_instance_period(180, None).await;
    env.set_project_period(Some(30), None).await;

    let facts = project_retention(&env.pool, "DF").await.unwrap();
    assert_eq!(facts.project_days, Some(30));
    assert_eq!(facts.effective, Some((30, PeriodSource::Project)));

    env.set_project_period(Some(0), None).await;
    let facts = project_retention(&env.pool, "DF").await.unwrap();
    assert_eq!(facts.project_days, Some(0));
    assert_eq!(facts.effective, None);
}

// Setting the own period stores it and audits the change like the project settings audit, with
// before and after (design D10).
#[tokio::test]
async fn setting_the_period_stores_and_audits_it() {
    let env = env().await;
    env.set_instance_period(180, None).await;
    let principal = manual();

    let facts = set_project_period(&env.pool, "DF", Some(30), &principal)
        .await
        .unwrap();

    assert_eq!(facts.project_days, Some(30));
    assert_eq!(facts.effective, Some((30, PeriodSource::Project)));
    let audits = project_audits(&env.pool).await;
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].0, serde_json::to_value(&principal).unwrap());
    assert_eq!(
        audits[0].1,
        serde_json::json!({
            "id": env.project.as_uuid(),
            "before": { "task_retention_days": null },
            "after": { "task_retention_days": 30 }
        })
    );
}

// Scenario "Project period shortened" (spec "Grace after a period change"): shortening the
// effective period starts the grace, so a task closed 60 days ago is due 7 days after the change,
// not at once.
#[tokio::test]
async fn shortening_the_period_starts_the_grace() {
    let env = env().await;
    env.set_instance_period(180, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let closed_at = now() - jiff::SignedDuration::from_hours(24 * 60);
    env.set_closed_at(&task, closed_at).await;
    let before = now();

    set_project_period(&env.pool, "DF", Some(30), &manual())
        .await
        .unwrap();

    let status = retention_status(&env.pool, task.id).await.unwrap();
    let due = status.due_at.unwrap();
    assert!(
        due >= before + df_core::task_retention::GRACE
            && due <= now() + df_core::task_retention::GRACE,
        "due at the grace end, not at once: {due}"
    );
}

// Scenario "Period made longer": lengthening the period starts no grace; a task closed 100 days
// ago stays due at once under the new period of 90 days.
#[tokio::test]
async fn lengthening_the_period_starts_no_grace() {
    let env = env().await;
    env.set_project_period(Some(30), None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let closed_at = now() - jiff::SignedDuration::from_hours(24 * 100);
    env.set_closed_at(&task, closed_at).await;

    set_project_period(&env.pool, "DF", Some(90), &manual())
        .await
        .unwrap();

    let status = retention_status(&env.pool, task.id).await.unwrap();
    assert_eq!(
        status.due_at,
        Some(closed_at + jiff::SignedDuration::from_hours(24 * 90))
    );
}

// Scenario "Project switches to the instance default": moving from "never" to the instance
// default (30 days) starts the grace when the inherited period is shorter.
#[tokio::test]
async fn switching_to_the_instance_default_starts_the_grace_when_shorter() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    env.set_project_period(Some(0), None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, now() - jiff::SignedDuration::from_hours(24 * 60))
        .await;
    let before = now();

    set_project_period(&env.pool, "DF", None, &manual())
        .await
        .unwrap();

    let status = retention_status(&env.pool, task.id).await.unwrap();
    let due = status.due_at.unwrap();
    assert!(
        due >= before + df_core::task_retention::GRACE
            && due <= now() + df_core::task_retention::GRACE,
        "due at the grace end: {due}"
    );
}

// A change that stores the same value writes nothing: no audit entry, no new grace.
#[tokio::test]
async fn an_unchanged_period_writes_nothing() {
    let env = env().await;
    env.set_project_period(Some(30), None).await;

    set_project_period(&env.pool, "DF", Some(30), &manual())
        .await
        .unwrap();

    assert!(project_audits(&env.pool).await.is_empty());
}

// Scenario "Due in five days" (spec "Deletion preview"): the settings list the trees due in the
// next 7 days by their parentless task, with the title and the due date.
#[tokio::test]
async fn the_due_list_shows_the_trees_due_within_seven_days() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    let closed_at = now() - jiff::SignedDuration::from_hours(24 * 25);
    env.set_closed_at(&task, closed_at).await;

    let due = due_soon_trees(&env.pool, "DF", now()).await.unwrap();

    assert_eq!(due.len(), 1);
    assert_eq!(due[0].key, task.key);
    assert_eq!(due[0].title, task.title);
    assert!(!due[0].is_chat);
    assert_eq!(
        due[0].due_at,
        closed_at + jiff::SignedDuration::from_hours(24 * 30)
    );
}

// A tree due in more than 7 days is not listed yet.
#[tokio::test]
async fn a_tree_due_later_than_seven_days_is_not_listed() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, now() - jiff::SignedDuration::from_hours(24 * 10))
        .await;

    assert!(
        due_soon_trees(&env.pool, "DF", now())
            .await
            .unwrap()
            .is_empty()
    );
}

// A kept tree leaves the list (spec "Keep a task": "DF-1 leaves the project's retention list").
#[tokio::test]
async fn a_kept_tree_leaves_the_due_list() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, now() - jiff::SignedDuration::from_hours(24 * 25))
        .await;
    set_retention_hold(&env.pool, task.id, true, &manual())
        .await
        .unwrap();

    assert!(
        due_soon_trees(&env.pool, "DF", now())
            .await
            .unwrap()
            .is_empty()
    );
}

// A tree that is not deletable (an open subtask) is not listed (spec "Automatic deletion": a
// tree is due only when every task in it is closed); once the subtask is closed, it is listed.
#[tokio::test]
async fn a_tree_with_an_open_subtask_leaves_the_due_list() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let parentless = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(
        &parentless,
        now() - jiff::SignedDuration::from_hours(24 * 25),
    )
    .await;
    let subtask = env.task_in(Some(parentless.id), TaskStatus::Waiting).await;

    assert!(
        due_soon_trees(&env.pool, "DF", now())
            .await
            .unwrap()
            .is_empty(),
        "an open subtask keeps the tree out of the due list"
    );

    env.set_status(&subtask, TaskStatus::Completed).await;
    let due = due_soon_trees(&env.pool, "DF", now()).await.unwrap();
    assert_eq!(due.len(), 1, "once the tree is closed, it is listed");
    assert_eq!(due[0].key, parentless.key);
}

// An open tree and a tree without a period are not listed.
#[tokio::test]
async fn an_open_tree_or_a_tree_without_a_period_is_not_listed() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    // A running task has no closed time (the trigger clears it when a task leaves the closed
    // states), so it is no candidate.
    let _open = env.task_in(None, TaskStatus::Running).await;
    let other = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&other, now() - jiff::SignedDuration::from_hours(24 * 25))
        .await;
    // The closed task counts, the open one does not; without a period neither does.
    let due = due_soon_trees(&env.pool, "DF", now()).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].key, other.key);

    env.set_instance_period(0, None).await;
    assert!(
        due_soon_trees(&env.pool, "DF", now())
            .await
            .unwrap()
            .is_empty()
    );
}

// An archived chat due soon is listed like a task (the hint names archived chats); its row links
// to the chat page.
#[tokio::test]
async fn an_archived_chat_due_soon_is_listed_as_a_chat() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let chat = env.archived_chat().await;
    env.set_closed_at(&chat, now() - jiff::SignedDuration::from_hours(24 * 25))
        .await;

    let due = due_soon_trees(&env.pool, "DF", now()).await.unwrap();

    assert_eq!(due.len(), 1);
    assert_eq!(due[0].key, chat.key);
    assert!(due[0].is_chat);
}

// The list holds only the trees of this project.
#[tokio::test]
async fn the_due_list_is_limited_to_the_project() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, now() - jiff::SignedDuration::from_hours(24 * 25))
        .await;
    let (other_project, other_persona) =
        seed_project_and_persona(&env.pool, &"WEB".parse().unwrap(), "Ada")
            .await
            .unwrap();
    let mut input = new_task(other_project, other_persona, Some("T"));
    input.parent_id = None;
    let other = create_task(&env.pool, input).await.unwrap().0;
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(other.id.as_uuid())
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET closed_at = $2 WHERE id = $1")
        .bind(other.id.as_uuid())
        .bind((now() - jiff::SignedDuration::from_hours(24 * 25)).to_sqlx())
        .execute(&env.pool)
        .await
        .unwrap();

    let due = due_soon_trees(&env.pool, "DF", now()).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].key, task.key);
    let due = due_soon_trees(&env.pool, "WEB", now()).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].key, other.key);
}

// The save confirmation counts the trees that become due through a shortening: due at the grace
// end under the new period, not already due within the next 7 days under the old one (design D8).
#[tokio::test]
async fn the_confirmation_counts_the_newly_due_trees() {
    let env = env().await;
    env.set_instance_period(180, None).await;
    // Closed 60 days ago: due in 120 days under 180, due at the grace end under 30.
    let becomes_due = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(
        &becomes_due,
        now() - jiff::SignedDuration::from_hours(24 * 60),
    )
    .await;
    // Closed 10 days ago: due in 20 days under 30, after the grace end.
    let later = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&later, now() - jiff::SignedDuration::from_hours(24 * 10))
        .await;
    // Closed 200 days ago: already due under 180.
    let already_due = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(
        &already_due,
        now() - jiff::SignedDuration::from_hours(24 * 200),
    )
    .await;
    // Closed 60 days ago but kept: never becomes due.
    let kept = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&kept, now() - jiff::SignedDuration::from_hours(24 * 60))
        .await;
    set_retention_hold(&env.pool, kept.id, true, &manual())
        .await
        .unwrap();

    let count = count_newly_due(&env.pool, "DF", Some(30), now())
        .await
        .unwrap();

    assert_eq!(count, 1);
}

// A change that starts no grace (a lengthening) makes nothing newly due: no confirmation.
#[tokio::test]
async fn a_lengthening_makes_nothing_newly_due() {
    let env = env().await;
    env.set_project_period(Some(30), None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, now() - jiff::SignedDuration::from_hours(24 * 25))
        .await;

    let count = count_newly_due(&env.pool, "DF", Some(90), now())
        .await
        .unwrap();

    assert_eq!(count, 0);
}

// Turning retention off makes nothing due.
#[tokio::test]
async fn turning_retention_off_makes_nothing_newly_due() {
    let env = env().await;
    env.set_instance_period(30, None).await;
    let task = env.task_in(None, TaskStatus::Completed).await;
    env.set_closed_at(&task, now() - jiff::SignedDuration::from_hours(24 * 25))
        .await;

    let count = count_newly_due(&env.pool, "DF", Some(0), now())
        .await
        .unwrap();

    assert_eq!(count, 0);
}
