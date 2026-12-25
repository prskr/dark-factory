use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;

use super::*;

async fn pool() -> PgPool {
    df_test_postgres::migrated_pool(&crate::MIGRATOR).await
}

async fn rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM webhook_deliveries")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_recorded_delivery_keeps_its_first_outcome() {
    let pool = pool().await;
    assert_eq!(recorded(&pool, "df", "01A").await.unwrap(), None);

    assert!(
        record(&pool, "df", "01A", DeliveryOutcome::Applied)
            .await
            .unwrap()
    );
    assert!(
        !record(&pool, "df", "01A", DeliveryOutcome::Rejected)
            .await
            .unwrap()
    );

    assert_eq!(
        recorded(&pool, "df", "01A").await.unwrap(),
        Some(DeliveryOutcome::Applied)
    );
    assert_eq!(recorded(&pool, "other", "01A").await.unwrap(), None);
}

#[tokio::test]
async fn a_row_of_a_transaction_that_did_not_commit_does_not_exist() {
    let pool = pool().await;
    let mut tx = pool.begin().await.unwrap();
    record(&mut *tx, "df", "01A", DeliveryOutcome::Applied)
        .await
        .unwrap();

    drop(tx);

    assert_eq!(rows(&pool).await, 0);
}

#[tokio::test]
async fn the_second_of_two_concurrent_transactions_finds_the_row() {
    let pool = pool().await;
    let mut first = pool.begin().await.unwrap();
    assert!(
        record(&mut *first, "df", "01A", DeliveryOutcome::Applied)
            .await
            .unwrap()
    );
    let second = tokio::spawn({
        let pool = pool.clone();
        async move { record(&pool, "df", "01A", DeliveryOutcome::Applied).await }
    });
    df_test_postgres::wait_for_lock_wait(&pool).await;

    first.commit().await.unwrap();

    assert!(!second.await.unwrap().unwrap());
    assert_eq!(rows(&pool).await, 1);
}

#[tokio::test]
async fn expired_rows_are_deleted() {
    let pool = pool().await;
    for id in ["old", "new"] {
        record(&pool, "df", id, DeliveryOutcome::Applied)
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE webhook_deliveries SET recorded_at = now() - interval '8 days' WHERE event_id = 'old'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let before = Timestamp::now() - SignedDuration::from_hours(168);
    assert_eq!(delete_before(&pool, before).await.unwrap(), 1);

    assert_eq!(recorded(&pool, "df", "old").await.unwrap(), None);
    assert!(recorded(&pool, "df", "new").await.unwrap().is_some());
}

#[test]
fn only_the_two_stored_outcomes_are_read_back() {
    for outcome in [DeliveryOutcome::Applied, DeliveryOutcome::Rejected] {
        assert_eq!(
            outcome.as_str().parse::<DeliveryOutcome>().unwrap(),
            outcome
        );
    }
    assert!(matches!(
        "ignored".parse::<DeliveryOutcome>(),
        Err(DbError::InvalidData(_))
    ));
}
