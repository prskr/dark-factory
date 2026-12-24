use jiff::SignedDuration;

use super::*;

#[tokio::test]
async fn the_status_is_one_row_that_is_connected_only_while_reports_arrive() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    assert_eq!(status(&pool).await.unwrap(), None);
    let report = StatusReport {
        spool_events: 3,
        spool_bytes: 18_432,
        oldest_event: Some("2026-12-01T10:00:00Z".parse().unwrap()),
        dropped_total: 1,
        rejected_total: 2,
        retention_max_age: SignedDuration::from_hours(168),
        retention_max_bytes: 1 << 30,
    };

    store_status(&pool, &StatusReport::default()).await.unwrap();
    store_status(&pool, &report).await.unwrap();

    let stored = status(&pool).await.unwrap().unwrap();
    assert!(stored.connected);
    assert_eq!(stored.report, report);

    set_disconnected(&pool).await.unwrap();
    let stored = status(&pool).await.unwrap().unwrap();
    assert!(!stored.connected);
    assert_eq!(stored.report, report, "the last values stay");

    // A leader that died never reports the end of its stream.
    store_status(&pool, &report).await.unwrap();
    sqlx::query("UPDATE webhook_receiver_status SET last_seen = now() - interval '1 minute'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!status(&pool).await.unwrap().unwrap().connected);
}
