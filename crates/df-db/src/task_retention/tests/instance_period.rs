use df_core::system_reason;

use super::*;

// --- Section 3.5: the instance period at leader start (design D3, D10) ---

// Scenario "Retention turned on": the leader stores the period, sets the changed time (the
// grace starts) and audits before and after.
#[tokio::test]
async fn turning_retention_on_stores_the_period_and_starts_the_grace() {
    let env = env().await;
    let principal = Principal::system(system_reason::RETENTION);

    let changed = sync_instance_period(&env.pool, 180, &principal)
        .await
        .unwrap();

    assert!(changed);
    let (days, changed_at) = instance_period(&env.pool).await;
    assert_eq!(days, 180);
    assert!(changed_at.is_some(), "the grace starts at the change");
    let audits = instance_audits(&env.pool).await;
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].0, serde_json::to_value(&principal).unwrap());
    assert_eq!(
        audits[0].1,
        serde_json::json!({ "before": 0, "after": 180 })
    );
}

// Scenario "Project period shortened" at the instance: a shorter period starts the grace again.
#[tokio::test]
async fn shortening_the_instance_period_starts_the_grace_again() {
    let env = env().await;
    env.set_instance_period(180, Some(days_ago(30))).await;
    let principal = Principal::system(system_reason::RETENTION);

    sync_instance_period(&env.pool, 30, &principal)
        .await
        .unwrap();

    let (days, changed_at) = instance_period(&env.pool).await;
    assert_eq!(days, 30);
    let changed_at = changed_at.unwrap();
    assert!(
        changed_at > days_ago(1),
        "the changed time moves to the change: {changed_at}"
    );
    let audits = instance_audits(&env.pool).await;
    assert_eq!(
        audits[0].1,
        serde_json::json!({ "before": 180, "after": 30 })
    );
}

// Scenario "Period made longer": a lengthening change stores the value without touching the
// changed time, so no grace is added.
#[tokio::test]
async fn lengthening_the_instance_period_keeps_the_changed_time() {
    let env = env().await;
    env.set_instance_period(30, Some(days_ago(30))).await;
    let before = instance_period(&env.pool).await;
    let principal = Principal::system(system_reason::RETENTION);

    sync_instance_period(&env.pool, 90, &principal)
        .await
        .unwrap();

    let (days, changed_at) = instance_period(&env.pool).await;
    assert_eq!(days, 90);
    assert_eq!(changed_at, before.1, "the changed time is untouched");
}

// Turning retention off stores the value without touching the changed time.
#[tokio::test]
async fn turning_retention_off_keeps_the_changed_time() {
    let env = env().await;
    env.set_instance_period(180, Some(days_ago(30))).await;
    let before = instance_period(&env.pool).await;
    let principal = Principal::system(system_reason::RETENTION);

    sync_instance_period(&env.pool, 0, &principal)
        .await
        .unwrap();

    let (days, changed_at) = instance_period(&env.pool).await;
    assert_eq!(days, 0);
    assert_eq!(changed_at, before.1, "the changed time is untouched");
}

// An unchanged period changes nothing and audits nothing.
#[tokio::test]
async fn an_unchanged_instance_period_changes_nothing() {
    let env = env().await;
    env.set_instance_period(90, Some(days_ago(30))).await;
    let principal = Principal::system(system_reason::RETENTION);

    let changed = sync_instance_period(&env.pool, 90, &principal)
        .await
        .unwrap();

    assert!(!changed);
    assert!(instance_audits(&env.pool).await.is_empty());
}
