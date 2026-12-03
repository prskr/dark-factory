use df_core::testing::FakeSecretStore;
use jiff::SignedDuration;
use secrecy::ExposeSecret;

use super::*;
use crate::oauth_clients::{self, Client};
use crate::oauth_testing::{keys, oauth_credential, public_client, tokens};

const HOUR: SignedDuration = SignedDuration::from_hours(1);
/// A lock wait long enough that no test hits it by accident.
const LOCK_TIMEOUT: Duration = Duration::from_secs(12);

struct Fixture {
    pool: PgPool,
    keys: DataKeys,
    client: Client,
}

impl Fixture {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let keys = keys(&pool, &FakeSecretStore::new());
        let credential = oauth_credential(&pool, "docs").await;
        let client = oauth_clients::create(&pool, &keys, &public_client(credential))
            .await
            .unwrap();
        Self { pool, keys, client }
    }

    async fn store(&self, subject: &str, set: &TokenSet) -> Uuid {
        let mut conn = self.pool.acquire().await.unwrap();
        store(&mut conn, &self.keys, self.client.id, subject, set)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_stored_grant_reads_back_with_both_tokens() {
    let f = Fixture::new().await;
    // Whole seconds: PostgreSQL keeps microseconds.
    let now = Timestamp::from_second(1_800_000_000).unwrap();
    let id = f
        .store("instance", &tokens("gho_abc", Some("ghr_def"), now, HOUR))
        .await;

    let grant = get(&f.pool, &f.keys, id).await.unwrap().unwrap();

    assert_eq!(grant.subject, "instance");
    assert_eq!(grant.tokens.access_token.expose_secret(), "gho_abc");
    assert_eq!(
        grant
            .tokens
            .refresh_token
            .as_ref()
            .map(ExposeSecret::expose_secret),
        Some("ghr_def")
    );
    assert_eq!(grant.tokens.expires_at, now + HOUR);
    assert_eq!(
        find(&f.pool, f.client.id, "instance").await.unwrap(),
        Some(id)
    );
    assert!(
        get(&f.pool, &f.keys, Uuid::now_v7())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn connecting_again_keeps_the_grant_id_and_replaces_the_tokens() {
    let f = Fixture::new().await;
    let now = Timestamp::now();
    let first = f
        .store("instance", &tokens("old", Some("old-refresh"), now, HOUR))
        .await;

    let second = f.store("instance", &tokens("new", None, now, HOUR)).await;

    assert_eq!(first, second);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_grants")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);
    let grant = get(&f.pool, &f.keys, first).await.unwrap().unwrap();
    assert_eq!(grant.tokens.access_token.expose_secret(), "new");
    assert!(grant.tokens.refresh_token.is_none());
}

#[tokio::test]
async fn swapped_tokens_are_unreadable() {
    let f = Fixture::new().await;
    let id = f
        .store("instance", &tokens("a", Some("r"), Timestamp::now(), HOUR))
        .await;
    sqlx::query(
        "UPDATE oauth_grants SET access_token = refresh_token, refresh_token = access_token",
    )
    .execute(&f.pool)
    .await
    .unwrap();

    let error = get(&f.pool, &f.keys, id).await.unwrap_err();

    assert!(
        matches!(error, OAuthStoreError::Unreadable { .. }),
        "{error}"
    );
}

#[tokio::test]
async fn a_token_copied_to_another_subject_is_unreadable() {
    let f = Fixture::new().await;
    let now = Timestamp::now();
    f.store("a", &tokens("token-a", None, now, HOUR)).await;
    let b = f.store("b", &tokens("token-b", None, now, HOUR)).await;
    sqlx::query(
        "UPDATE oauth_grants SET access_token = (SELECT access_token FROM oauth_grants WHERE subject = 'a')
         WHERE subject = 'b'",
    )
    .execute(&f.pool)
    .await
    .unwrap();

    let error = get(&f.pool, &f.keys, b).await.unwrap_err();

    assert!(
        matches!(error, OAuthStoreError::Unreadable { .. }),
        "{error}"
    );
}

#[tokio::test]
async fn no_expiry_round_trips_through_postgres_and_jiff() {
    let f = Fixture::new().await;
    let set = TokenSet {
        expires_at: NO_EXPIRY,
        ..tokens("t", Some("r"), Timestamp::now(), HOUR)
    };
    let id = f.store("instance", &set).await;

    let grant = get(&f.pool, &f.keys, id).await.unwrap().unwrap();

    assert_eq!(grant.tokens.expires_at, NO_EXPIRY);
    assert_eq!(NO_EXPIRY.to_string(), "9999-01-01T00:00:00Z");
    assert!(
        refresh_due(&f.pool, Timestamp::now(), 100)
            .await
            .unwrap()
            .is_empty()
    );
}

/// The sweep's SQL rule agrees with the margin rule of `is_fresh` at a 15-minute cap.
#[tokio::test]
async fn refresh_due_agrees_with_the_renewal_rule_at_the_boundary() {
    let f = Fixture::new().await;
    let obtained = Timestamp::from_second(1_800_000_000).unwrap();
    for lifetime in [SignedDuration::from_mins(10), HOUR] {
        let id = f
            .store("instance", &tokens("a", Some("r"), obtained, lifetime))
            .await;
        let expires = obtained + lifetime;
        let margin = SignedDuration::from_mins(15).min(lifetime / 2);
        for offset in [-1_i64, 0, 1] {
            let now = expires - margin + SignedDuration::from_secs(offset);
            let fresh = expires.duration_since(now) > margin;
            let due = refresh_due(&f.pool, now, 100).await.unwrap().contains(&id);
            assert_eq!(
                due, !fresh,
                "lifetime {lifetime}, {offset} s from the boundary"
            );
        }
    }
}

#[tokio::test]
async fn only_grants_with_a_refresh_token_are_due_and_the_limit_applies() {
    let f = Fixture::new().await;
    let obtained = Timestamp::from_second(1_800_000_000).unwrap();
    let late = obtained + HOUR;
    f.store("without", &tokens("a", None, obtained, HOUR)).await;
    f.store("one", &tokens("a", Some("r"), obtained, HOUR))
        .await;
    f.store("two", &tokens("a", Some("r"), obtained, HOUR))
        .await;

    assert_eq!(refresh_due(&f.pool, late, 100).await.unwrap().len(), 2);
    assert_eq!(refresh_due(&f.pool, late, 1).await.unwrap().len(), 1);
}

#[tokio::test]
async fn update_refreshed_replaces_the_tokens_and_delete_removes_the_grant() {
    let f = Fixture::new().await;
    let now = Timestamp::now();
    let id = f
        .store("instance", &tokens("old", Some("r1"), now, HOUR))
        .await;
    let grant = get(&f.pool, &f.keys, id).await.unwrap().unwrap();
    let mut tx = f.pool.begin().await.unwrap();
    let locked = lock_for_refresh(&mut tx, &f.keys, id, LOCK_TIMEOUT)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(locked.id, grant.id);
    update_refreshed(
        &mut tx,
        &f.keys,
        &locked,
        &tokens("new", Some("r2"), now, HOUR),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let updated = get(&f.pool, &f.keys, id).await.unwrap().unwrap();
    assert_eq!(updated.tokens.access_token.expose_secret(), "new");
    assert!(delete(&f.pool, id).await.unwrap());
    assert!(!delete(&f.pool, id).await.unwrap());
}

#[tokio::test]
async fn the_row_lock_wait_times_out_as_lock_timeout() {
    let f = Fixture::new().await;
    let id = f
        .store("instance", &tokens("a", Some("r"), Timestamp::now(), HOUR))
        .await;
    let mut holder = f.pool.begin().await.unwrap();
    lock_for_refresh(&mut holder, &f.keys, id, LOCK_TIMEOUT)
        .await
        .unwrap();

    let mut waiter = f.pool.begin().await.unwrap();
    let error = lock_for_refresh(&mut waiter, &f.keys, id, Duration::from_millis(200))
        .await
        .unwrap_err();

    assert!(
        matches!(error, OAuthStoreError::LockTimeout(locked) if locked == id),
        "{error}"
    );
}
